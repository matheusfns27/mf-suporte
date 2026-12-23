mod artifact;
mod download;
#[cfg(target_os = "windows")]
mod manual;
mod schedule;

#[cfg(target_os = "windows")]
pub use manual::{
    gui_active_conns_json, gui_check_available_json, gui_update_ipc_json, mf_update_state,
    request_auto_update, request_manual_update, MfUpdateState,
};

use crate::common::do_check_software_update;
use artifact::verified_update_artifact_from_release_page_url;
pub(crate) use artifact::latest_verified_mf_release;
pub(crate) use artifact::{current_update_arch, current_update_format, current_update_platform};
pub use artifact::{
    current_update_artifact_query, get_update_download_file_from_url,
    verified_update_artifact_for_download_url, verified_update_artifact_for_release_page_url,
};
use base::config::keys;
use download::ensure_verified_update_artifact;
pub(crate) use download::remove_update_file;
use hbb_common::{bail, config, log, ResultType};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Mutex,
    },
    time::{Duration, Instant},
};

#[cfg(target_os = "windows")]
use std::path::PathBuf;

#[cfg(target_os = "macos")]
use std::os::{
    fd::AsRawFd,
    unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
};

#[cfg(target_os = "macos")]
struct MacUpdateLock {
    _file: std::fs::File,
}

#[cfg(target_os = "macos")]
fn acquire_mac_update_lock() -> ResultType<MacUpdateLock> {
    let path = std::path::PathBuf::from("/var/run/rustdesk-update.lock");
    let handle = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .custom_flags(hbb_common::libc::O_NOFOLLOW | hbb_common::libc::O_CLOEXEC)
        .open(&path)?;
    let metadata = handle.metadata()?;
    if !metadata.file_type().is_file() || metadata.uid() != 0 {
        bail!("[root-update] update lock is not a root-owned regular file");
    }
    handle.set_permissions(std::fs::Permissions::from_mode(0o600))?;

    // Keep the descriptor open through update preparation and detached-script
    // launch. O_CLOEXEC means this lock does not cover the detached bundle
    // swap; flock is released when this guard is dropped or the process exits.
    let lock_result = unsafe {
        hbb_common::libc::flock(
            handle.as_raw_fd(),
            hbb_common::libc::LOCK_EX | hbb_common::libc::LOCK_NB,
        )
    };
    if lock_result != 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::WouldBlock {
            bail!("[root-update] another update is already running");
        }
        return Err(err.into());
    }
    Ok(MacUpdateLock { _file: handle })
}

enum UpdateMsg {
    CheckUpdate,
    Exit,
}

lazy_static::lazy_static! {
    static ref TX_MSG : Mutex<Sender<UpdateMsg>> = Mutex::new(start_auto_update_check());
}

static CONTROLLING_SESSION_COUNT: AtomicUsize = AtomicUsize::new(0);

/// MF Suporte: uma checagem/instalação por vez (a automática e a pedida pela tela baixam para o
/// mesmo arquivo).
static UPDATE_RUN_LOCK: Mutex<()> = Mutex::new(());

/// Resultado de uma execução de `check_update`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateOutcome {
    /// Atualização automática desligada.
    Disabled,
    /// Nenhuma versão assinada mais nova.
    NoUpdate,
    /// Havia conexão ativa: a automática fica para depois.
    SkippedActiveConns,
    /// Instalador lançado (este processo deve ser encerrado por ele).
    Launched,
    /// Modo "mostrar aviso": há versão nova assinada, só avisada (`mf-update-available`); quem
    /// instala é o usuário, pelo diálogo da tela. Nunca acontece no pedido manual.
    NotifiedAvailable,
}

/// MF Suporte: em que etapa a atualização falhou, para o diagnóstico (mf_diagnostico) contar sem ler o texto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) enum TipoFalha {
    /// Metadados sem assinatura válida.
    Assinatura,
    /// Arquivo baixado com tamanho ou sha256 diferente do assinado.
    Hash,
    /// O instalador não iniciou.
    Instalador,
    /// O GitHub respondeu com este código HTTP.
    Http(u16),
}

/// O erro original com a etapa. Mostra o mesmo texto de antes.
#[derive(Debug)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) struct FalhaAtualizacao {
    pub(crate) tipo: TipoFalha,
    pub(crate) erro: hbb_common::anyhow::Error,
}

impl FalhaAtualizacao {
    pub(crate) fn nova(
        tipo: TipoFalha,
        erro: hbb_common::anyhow::Error,
    ) -> hbb_common::anyhow::Error {
        hbb_common::anyhow::Error::new(Self { tipo, erro })
    }
}

impl std::fmt::Display for FalhaAtualizacao {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.erro, f)
    }
}

impl std::error::Error for FalhaAtualizacao {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.erro.source()
    }
}

/// MF Suporte: tempo que o instalador lançado tem para encerrar este processo. Dentro dele, um
/// novo lançamento (ex.: a automática que esperava no UPDATE_RUN_LOCK enquanto a manual
/// lançava) não acontece: dois `--update` quase juntos brigariam pelos mesmos arquivos.
pub(crate) const INSTALLER_GRACE: Duration = Duration::from_secs(5 * 60);

/// Instante do último lançamento do instalador por este processo.
static LAST_LAUNCH: Mutex<Option<Instant>> = Mutex::new(None);

/// Lançamentos feitos por este processo. O instalador que dá certo encerra o processo (o
/// contador zera ao reiniciar); se ele continua subindo, o instalador está falhando.
static LAUNCH_COUNT: AtomicUsize = AtomicUsize::new(0);

/// A partir deste número de lançamentos sem o processo reiniciar, a automática volta a 24 h.
pub(crate) const MAX_QUICK_RELAUNCHES: usize = 2;

/// Quanto falta da janela INSTALLER_GRACE desde o último lançamento (zero se não houve).
pub(crate) fn installer_grace_remaining() -> Duration {
    let last = *LAST_LAUNCH.lock().unwrap_or_else(|e| e.into_inner());
    last.map(|t| INSTALLER_GRACE.saturating_sub(Instant::now().saturating_duration_since(t)))
        .unwrap_or_default()
}

/// `true` se houve lançamento há menos de INSTALLER_GRACE.
pub(crate) fn launched_recently(last_launch: Option<Instant>, now: Instant) -> bool {
    last_launch.is_some_and(|t| now.saturating_duration_since(t) < INSTALLER_GRACE)
}

#[cfg_attr(
    not(any(target_os = "windows", target_os = "macos")),
    allow(dead_code)
)]
/// Registra um lançamento do instalador. Do MAX_QUICK_RELAUNCHES em diante, apaga o arquivo
/// baixado (a próxima tentativa baixa e confere de novo).
fn record_launch(file_path: &Path) {
    *LAST_LAUNCH.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    let launches = LAUNCH_COUNT.fetch_add(1, Ordering::SeqCst) + 1;
    if launches >= MAX_QUICK_RELAUNCHES {
        log::warn!(
            "MF Suporte: instalador lançado {} vezes sem o serviço reiniciar; apagando o arquivo baixado e voltando a checar 1 vez por dia",
            launches
        );
        remove_update_file(file_path);
    }
}

/// Espera até uma nova tentativa fora da agenda, depois de uma checagem automática. `None` =
/// nada pendente: a próxima checagem é a que a agenda marcar (`schedule`).
/// Falha (rede ainda fora logo depois do boot, GitHub fora do ar) e conexão ativa tentam de novo
/// em RETRY_INTERVAL, não só no próximo horário marcado.
/// `launches`: lançamentos do instalador feitos por este processo (ver LAUNCH_COUNT).
pub(crate) fn retry_delay_after(
    result: &ResultType<UpdateOutcome>,
    launches: usize,
) -> Option<Duration> {
    match result {
        Ok(UpdateOutcome::NoUpdate)
        | Ok(UpdateOutcome::Disabled)
        | Ok(UpdateOutcome::NotifiedAvailable) => None,
        // Lançado e ainda vivo = o instalador falhou. Tenta de novo mais cedo, mas não para
        // sempre: depois de MAX_QUICK_RELAUNCHES lançamentos, só 1 vez por dia.
        Ok(UpdateOutcome::Launched) if launches >= MAX_QUICK_RELAUNCHES => Some(DUR_ONE_DAY),
        Ok(UpdateOutcome::Launched) | Ok(UpdateOutcome::SkippedActiveConns) | Err(_) => {
            Some(RETRY_INTERVAL)
        }
    }
}

/// A checagem chegou ao fim (achou ou não versão, instalou ou avisou)? Só então vale como
/// "última verificação" para o catch-up; falha e conexão ativa não valem.
pub(crate) fn counts_as_completed_check(result: &ResultType<UpdateOutcome>) -> bool {
    matches!(
        result,
        Ok(UpdateOutcome::NoUpdate)
            | Ok(UpdateOutcome::Disabled)
            | Ok(UpdateOutcome::NotifiedAvailable)
            | Ok(UpdateOutcome::Launched)
    )
}

/// Grava o instante da última verificação concluída (lido de novo pelo catch-up).
fn record_last_check() {
    let now = chrono::Utc::now().timestamp();
    config::Config::set_option(schedule::OPT_LAST_CHECK.to_owned(), now.to_string());
}

fn last_check_epoch() -> Option<i64> {
    schedule::parse_epoch(&config::Config::get_option(schedule::OPT_LAST_CHECK))
}

fn last_check_local() -> Option<chrono::NaiveDateTime> {
    last_check_epoch().and_then(schedule::local_from_epoch)
}

/// Proteção dos 7 dias: aviso de versão nova pendente há 7 dias ou mais (modo aviso).
fn available_notice_overdue() -> bool {
    schedule::notice_overdue(
        &config::Config::get_option(schedule::OPT_AVAILABLE),
        &config::Config::get_option(schedule::OPT_AVAILABLE_SINCE),
        crate::common::MF_RELEASE,
        chrono::Utc::now().timestamp(),
    )
}

/// Apaga o aviso `mf-update-available` quando não vale mais (nada novo ou já atualizado).
fn clear_available_notice() {
    if !config::Config::get_option(schedule::OPT_AVAILABLE).is_empty() {
        config::Config::set_option(schedule::OPT_AVAILABLE.to_owned(), String::new());
    }
    if !config::Config::get_option(schedule::OPT_AVAILABLE_SINCE).is_empty() {
        config::Config::set_option(schedule::OPT_AVAILABLE_SINCE.to_owned(), String::new());
    }
}

/// Uma versão assinada mais nova foi achada no modo "mostrar aviso": grava o número da release
/// para a tela perguntar ao usuário.
fn publish_available_notice(update_url: &str) {
    let release = crate::common::release_id_from_update_url(update_url)
        .and_then(|id| crate::common::mf_release_from_release_id(&id))
        .map(|(_, n)| n);
    match release {
        Ok(n) => {
            let since = schedule::notice_since_to_keep(
                &config::Config::get_option(schedule::OPT_AVAILABLE),
                &config::Config::get_option(schedule::OPT_AVAILABLE_SINCE),
                crate::common::MF_RELEASE,
                chrono::Utc::now().timestamp(),
            );
            config::Config::set_option(schedule::OPT_AVAILABLE_SINCE.to_owned(), since.to_string());
            config::Config::set_option(schedule::OPT_AVAILABLE.to_owned(), n.to_string());
            log::info!(
                "MF Suporte: modo aviso: versão r{} disponível, aguardando o usuário na tela",
                n
            );
        }
        Err(e) => log::warn!(
            "MF Suporte: não foi possível anotar o aviso de versão nova: {}",
            e
        ),
    }
}

/// Nova tentativa pedida de fora do laço (ex.: a checagem pedida pela tela ao abrir achou
/// conexão ativa): o laço do serviço adota o instante na próxima volta.
static EXTERNAL_RETRY_AT: Mutex<Option<Instant>> = Mutex::new(None);

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn request_retry_in(delay: Duration) {
    *EXTERNAL_RETRY_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + delay);
}

/// Roda uma checagem automática e devolve a espera até a nova tentativa, se houver.
fn run_auto_check(manually: bool) -> Option<Duration> {
    run_check_and_record(manually).1
}

/// Uma checagem como a automática (mesmas travas), com log e registro da última verificação.
/// Devolve o resultado e a espera até a nova tentativa, se houver.
pub(crate) fn run_check_and_record(
    manually: bool,
) -> (ResultType<UpdateOutcome>, Option<Duration>) {
    let result = check_update(manually);
    match &result {
        Ok(outcome) => log::info!(
            "MF Suporte: checagem de atualização terminou: {:?}",
            outcome
        ),
        Err(e) => log::error!(
            target: crate::common::MF_LOG_JA_CONTADO,
            "MF Suporte: erro ao verificar/instalar atualização: {}",
            e
        ),
    }
    if counts_as_completed_check(&result) {
        record_last_check();
    }
    let retry = retry_delay_after(&result, LAUNCH_COUNT.load(Ordering::SeqCst));
    match retry {
        Some(d) => log::info!(
            "MF Suporte: nova tentativa da checagem automática em {} min",
            d.as_secs() / 60
        ),
        None => log_next_scheduled_check(),
    }
    (result, retry)
}

fn log_next_scheduled_check() {
    let sched = schedule::Schedule::current();
    match schedule::next_scheduled_occurrence(&sched, schedule::local_now()) {
        Some(next) => log::info!(
            "MF Suporte: próxima checagem agendada: {} (hora local)",
            next.format("%d/%m/%Y %H:%M")
        ),
        None => log::info!("MF Suporte: sem checagem agendada por horário"),
    }
}

/// Initial wait after startup before the first update check (30 seconds).
pub const INITIAL_CHECK_DELAY: Duration = Duration::from_secs(30);

/// One full day — default interval between update checks.
pub const DUR_ONE_DAY: Duration = Duration::from_secs(60 * 60 * 24);

/// Minimum interval between consecutive update checks (10 minutes).
pub const MIN_INTERVAL: Duration = Duration::from_secs(60 * 10);

/// Retry interval when an update check fails or a session is active (30 minutes).
pub const RETRY_INTERVAL: Duration = Duration::from_secs(60 * 30);

/// MF Suporte: de quanto em quanto o serviço acorda para ver se um horário marcado venceu.
pub const SCHEDULE_TICK: Duration = Duration::from_secs(60);

pub fn update_controlling_session_count(count: usize) {
    CONTROLLING_SESSION_COUNT.store(count, Ordering::SeqCst);
}

#[allow(dead_code)]
pub fn start_auto_update() {
    let _sender = TX_MSG.lock().unwrap();
}

#[allow(dead_code)]
pub fn manually_check_update() -> ResultType<()> {
    let sender = TX_MSG.lock().unwrap();
    sender.send(UpdateMsg::CheckUpdate)?;
    Ok(())
}

#[allow(dead_code)]
pub fn stop_auto_update() {
    let sender = TX_MSG.lock().unwrap();
    sender.send(UpdateMsg::Exit).unwrap_or_default();
}

#[inline]
/// Returns true when there are no active incoming or outgoing connections.
/// Used to avoid updating while a remote session is in progress.
pub fn has_no_active_conns() -> bool {
    let conns = crate::Connection::alive_conns();
    conns.is_empty() && has_no_controlling_conns()
}

#[cfg(any(not(target_os = "windows"), feature = "flutter"))]
fn has_no_controlling_conns() -> bool {
    CONTROLLING_SESSION_COUNT.load(Ordering::SeqCst) == 0
}

#[cfg(not(any(not(target_os = "windows"), feature = "flutter")))]
fn has_no_controlling_conns() -> bool {
    let app_exe = format!("{}.exe", crate::get_app_name().to_lowercase());
    for arg in [
        "--connect",
        "--play",
        "--file-transfer",
        "--view-camera",
        "--port-forward",
        "--rdp",
    ] {
        if !crate::platform::get_pids_of_process_with_first_arg(&app_exe, arg).is_empty() {
            return false;
        }
    }
    true
}

fn start_auto_update_check() -> Sender<UpdateMsg> {
    let (tx, rx) = channel();
    std::thread::spawn(move || start_auto_update_check_(rx));
    return tx;
}

fn start_auto_update_check_(rx_msg: Receiver<UpdateMsg>) {
    log::info!(
        "MF Suporte: atualização automática agendada (instalada {}, primeira checagem em {} s)",
        crate::common::mf_display_version(),
        INITIAL_CHECK_DELAY.as_secs()
    );
    std::thread::sleep(INITIAL_CHECK_DELAY);
    forget_stale_available_notice();
    // MF Suporte: um instante (Instant) marca a nova tentativa depois de falha, conexão ativa ou
    // instalador que falhou; sem ele, quem manda é a agenda (mf-update-*, ver schedule.rs).
    let mut retry_at: Option<Instant> = None;
    let mut last_check_time = Instant::now();
    // "Ao iniciar o Windows": a checagem de 30 s depois do início do serviço só acontece se essa
    // opção estiver ligada. Falha nela segue retry_delay_after (30 min), não o próximo horário.
    let boot_schedule = schedule::Schedule::current();
    if boot_schedule.on_boot {
        log::info!("MF Suporte: checagem ao iniciar o Windows");
        retry_at = run_auto_check(false).map(|d| Instant::now() + d);
        last_check_time = Instant::now();
    } else {
        log::info!("MF Suporte: checagem ao iniciar o Windows desligada nas configurações");
        log_next_scheduled_check();
    }
    loop {
        let (forced, msg_exit) = match rx_msg.recv_timeout(SCHEDULE_TICK) {
            Ok(UpdateMsg::CheckUpdate) => (true, false),
            Ok(UpdateMsg::Exit) | Err(RecvTimeoutError::Disconnected) => (false, true),
            Err(RecvTimeoutError::Timeout) => (false, false),
        };
        if msg_exit {
            break;
        }
        // Nova tentativa pedida de fora (checagem da tela que achou conexão ativa).
        if let Some(at) = EXTERNAL_RETRY_AT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            retry_at = Some(retry_at.map_or(at, |r| r.min(at)));
        }
        // As opções são lidas de novo a cada volta: o que o usuário muda na tela vale em até 1 min.
        let sched = schedule::Schedule::current();
        let notice_overdue = available_notice_overdue();
        // Proteções dos 7 dias: sem checagem concluída há 7 dias, ou aviso ignorado há 7 dias.
        let protection_due = notice_overdue
            || schedule::check_overdue(last_check_epoch(), chrono::Utc::now().timestamp());
        let due = forced
            || schedule::should_run_auto_check(
                retry_at,
                Instant::now(),
                protection_due
                    || schedule::scheduled_check_due(
                        &sched,
                        last_check_local(),
                        schedule::local_now(),
                    ),
            );
        if !due {
            continue;
        }
        if last_check_time.elapsed() < MIN_INTERVAL {
            // log::debug!("Update check skipped due to minimum interval.");
            continue;
        }
        // Don't check update if there are alive connections. (No modo aviso nada é instalado,
        // então a conexão ativa não atrapalha.)
        // `forced` também: a checagem forçada instala (check_update(true)) e não pode derrubar sessão.
        if (sched.mode == schedule::UpdateMode::Silent || notice_overdue || forced)
            && !has_no_active_conns()
        {
            log::info!(
                "MF Suporte: checagem automática adiada: há conexão ativa (nova tentativa em {} min)",
                RETRY_INTERVAL.as_secs() / 60
            );
            #[cfg(target_os = "windows")]
            crate::mf_diagnostico::atualizacao_adiada();
            retry_at = Some(Instant::now() + RETRY_INTERVAL);
            continue;
        }
        if protection_due && retry_at.is_none() && !forced {
            log::info!("MF Suporte: proteção dos 7 dias: checagem forçada");
        }
        log::info!("MF Suporte: checagem automática por agenda/nova tentativa");
        retry_at = run_auto_check(forced).map(|d| Instant::now() + d);
        last_check_time = Instant::now();
    }
}

/// Ao subir o serviço: um aviso `mf-update-available` de uma release que já está instalada (ou
/// inválido) é apagado, para a tela não perguntar de novo depois de atualizar.
fn forget_stale_available_notice() {
    let value = config::Config::get_option(schedule::OPT_AVAILABLE);
    if !value.is_empty() && !schedule::available_is_pending(&value, crate::common::MF_RELEASE) {
        clear_available_notice();
    }
}

/// `manually = true`: pedido do usuário (MF Suporte: pela tela, via IPC ao serviço). Ignora a
/// trava de conexões ativas e o MIN_INTERVAL; a verificação de assinatura, hash e tamanho é a
/// mesma da automática.
fn check_update(manually: bool) -> ResultType<UpdateOutcome> {
    let result = check_update_(manually);
    #[cfg(target_os = "windows")]
    crate::mf_diagnostico::atualizacao_terminou(&result);
    result
}

fn check_update_(manually: bool) -> ResultType<UpdateOutcome> {
    let _run_guard = UPDATE_RUN_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    log::info!(
        "MF Suporte: início da checagem de atualização ({}), instalada {}",
        if manually { "manual" } else { "automática" },
        crate::common::mf_display_version()
    );
    // MF Suporte: com o lock já pego, nunca lança um segundo instalador enquanto o primeiro
    // ainda deveria estar encerrando este processo.
    let last_launch = *LAST_LAUNCH.lock().unwrap_or_else(|e| e.into_inner());
    if launched_recently(last_launch, Instant::now()) {
        log::info!(
            "MF Suporte: instalador já lançado há menos de {} min; nada a fazer",
            INSTALLER_GRACE.as_secs() / 60
        );
        return Ok(UpdateOutcome::Launched);
    }
    // MF Suporte: a verificação (do_check_software_update) consulta só as releases do GitHub do
    // fork e só aceita metadados assinados pela chave da MFSolution com release maior que
    // MF_RELEASE; o download usa a URL do executável que esses metadados assinam. Nunca baixa
    // do RustDesk. OPTION_ALLOW_AUTO_UPDATE vem forçado em "Y" (common::apply_mf_suporte).
    // On macOS, auto-update is handled by check_update_as_root() in the service process.
    // The shared check_update() path is only used for manual update checks from the GUI.
    #[cfg(target_os = "macos")]
    if !manually {
        return Ok(UpdateOutcome::Disabled);
    }
    // MF Suporte: cliente personalizado nunca usa MSI; testa isso antes para uma falha ao ler o
    // registro do MSI não impedir a checagem.
    #[cfg(target_os = "windows")]
    let update_msi = !crate::is_custom_client() && crate::platform::is_msi_installed()?;
    #[cfg(not(target_os = "windows"))]
    let update_msi = false;
    if !(manually || config::Config::get_bool_option(keys::OPTION_ALLOW_AUTO_UPDATE)) {
        log::info!("MF Suporte: atualização automática desligada; checagem ignorada");
        return Ok(UpdateOutcome::Disabled);
    }
    // MF Suporte: modo "mostrar aviso" (só a checagem automática): nada é baixado nem instalado
    // pelo serviço; só se anota a versão nova para a tela perguntar ao usuário.
    // Proteção dos 7 dias: aviso ignorado há 7 dias é instalado em silêncio.
    let notify_mode =
        !manually && schedule::Schedule::current().mode == schedule::UpdateMode::Notify;
    let notice_overdue = notify_mode && available_notice_overdue();
    if notice_overdue {
        log::info!("MF Suporte: aviso de versão nova sem resposta há 7 dias: instalando em silêncio");
    }
    let notify_only = notify_mode && !notice_overdue;
    if !notify_only && !manually && !has_no_active_conns() {
        log::info!("MF Suporte: checagem automática adiada: há conexão ativa");
        return Ok(UpdateOutcome::SkippedActiveConns);
    }
    do_check_software_update()?;

    let update_url = crate::common::SOFTWARE_UPDATE_URL.lock().unwrap().clone();
    if update_url.is_empty() {
        log::info!(
            "MF Suporte: sem atualização (nenhuma release assinada maior que r{})",
            crate::common::MF_RELEASE
        );
        clear_available_notice();
        return Ok(UpdateOutcome::NoUpdate);
    }
    let update_format = current_update_format(update_msi);
    if update_format == "unknown" {
        log::info!("Automatic update is not supported on this platform.");
        return Ok(UpdateOutcome::NoUpdate);
    }
    let query = crate::update_metadata::UpdateArtifactQuery {
        platform: current_update_platform(),
        arch: current_update_arch(),
        format: update_format,
    };
    let artifact = verified_update_artifact_from_release_page_url(&update_url, &query)?;
    let download_url = artifact.url.as_str();
    #[cfg(target_os = "windows")]
    let version = artifact.version.as_str();
    log::info!(
        "MF Suporte: versão nova assinada {} ({} bytes), metadados conferidos em {}",
        artifact.version,
        artifact.size,
        update_url
    );
    if notify_only {
        publish_available_notice(&update_url);
        return Ok(UpdateOutcome::NotifiedAvailable);
    }
    let Some(file_path) = get_update_download_file_from_url(download_url) else {
        bail!("Failed to get the file path from the URL: {}", download_url);
    };
    #[cfg(target_os = "windows")]
    if manually {
        // Zera o contador antes: a tela não pode ver bytes de um download anterior.
        download::reset_downloaded_bytes();
        manual::set_state(manual::MfUpdateState::Downloading {
            downloaded: 0,
            total: artifact.size,
        });
    }
    log::info!(
        "MF Suporte: início do download de {} ({} bytes) para {}",
        download_url,
        artifact.size,
        file_path.display()
    );
    ensure_verified_update_artifact(download_url, &file_path, artifact.size, &artifact.sha256)?;
    log::info!(
        "MF Suporte: download concluído: {} bytes, sha256 conferido ({})",
        artifact.size,
        artifact.sha256
    );
    // We have checked if the `conns` is empty before, but we need to check again.
    // No need to care about the downloaded file here, because it's rare case that the `conns` are empty
    // before the download, but not empty after the download.
    // MF Suporte: o pedido manual (o usuário clicou) não espera as conexões terminarem.
    if !manually && !has_no_active_conns() {
        log::info!("MF Suporte: conexão ativa começou durante o download; instalação adiada");
        return Ok(UpdateOutcome::SkippedActiveConns);
    }
    #[cfg(target_os = "windows")]
    {
        // "Instalando" antes da cópia/conferência na pasta protegida: dali em diante o
        // instalador pode derrubar o serviço a qualquer momento.
        if manually {
            manual::set_state(manual::MfUpdateState::Installing);
        }
        // Anotado antes: o instalador encerra este processo, e quem confere se deu certo é o próximo.
        if let Ok((_, alvo)) = crate::common::release_id_from_update_url(&update_url)
            .and_then(|id| crate::common::mf_release_from_release_id(&id))
        {
            crate::mf_diagnostico::instalador_vai_iniciar(alvo);
        }
        if let Err(e) = update_new_version(
            update_msi,
            version,
            &file_path,
            &artifact.sha256,
            artifact.size,
        ) {
            crate::mf_diagnostico::instalador_nao_iniciou();
            // Arquivo trocado entre o download e a instalação já vem marcado como Hash.
            return Err(if e.is::<FalhaAtualizacao>() {
                e
            } else {
                FalhaAtualizacao::nova(TipoFalha::Instalador, e)
            });
        }
        record_launch(&file_path);
    }
    #[cfg(target_os = "macos")]
    {
        let Some(file_path) = file_path.to_str() else {
            bail!("Invalid UTF-8 path: {}", file_path.display());
        };
        crate::platform::macos::update_to_verified_dmg(
            file_path,
            &artifact.sha256,
            Some(artifact.size),
        )?;
        record_launch(Path::new(file_path));
    }
    Ok(UpdateOutcome::Launched)
}

#[cfg(target_os = "windows")]
fn verified_update_path(
    p: &str,
    expected_sha256: &str,
    kind: &str,
    file_path: &Path,
) -> ResultType<(crate::platform::VerifiedUpdateFile, String)> {
    let update_file = match crate::platform::copy_and_verify_update_file_sha256(p, expected_sha256)
    {
        Ok(update_file) => update_file,
        Err(e) => {
            remove_update_file(file_path);
            bail!("Refusing to update from invalid {}: {}", kind, e);
        }
    };
    let update_path = match update_file.path_str() {
        Ok(path) => path.to_owned(),
        Err(e) => {
            update_file.cleanup();
            remove_update_file(file_path);
            bail!("Failed to get verified {} path: {}", kind, e);
        }
    };
    Ok((update_file, update_path))
}

#[cfg(target_os = "windows")]
fn update_new_version(
    update_msi: bool,
    version: &str,
    file_path: &PathBuf,
    expected_sha256: &str,
    expected_size: u64,
) -> ResultType<()> {
    log::info!(
        "New version is downloaded, update begin, update msi: {update_msi}, version: {version}, file: {:?}",
        file_path.to_str()
    );
    let Some(p) = file_path.to_str() else {
        // unreachable!()
        bail!(
            "Failed to convert the file path to string: {}",
            file_path.display()
        );
    };
    let Some(session_id) = crate::platform::get_current_process_session_id() else {
        let err = std::io::Error::last_os_error();
        remove_update_file(file_path);
        bail!(
            "Failed to get the current process session id, Error {}",
            err
        );
    };
    if update_msi {
        let (update_file, update_path) =
            verified_update_path(p, expected_sha256, "msi", file_path)?;
        let result = crate::platform::update_me_msi(&update_path, expected_sha256, true);
        update_file.cleanup();
        match result {
            Ok(_) => {
                log::info!("New version \"{}\" updated.", version);
                Ok(())
            }
            Err(e) => {
                remove_update_file(file_path);
                bail!(
                    "Failed to install the new msi version  \"{}\": {}",
                    version,
                    e
                );
            }
        }
    } else {
        // MF Suporte: o exe não é mais copiado para %TEMP% (C:\Windows\Temp, onde usuário
        // comum cria arquivos e poderia plantar DLL). A cópia, a conferência do sha256 e a
        // execução acontecem numa pasta protegida (só SYSTEM/Administradores): ver
        // platform::windows::verified_update::launch_verified_exe_update_as_system.
        let custom_client_staging_dir = if crate::is_custom_client() {
            let custom_client_staging_dir = crate::platform::get_custom_client_staging_dir();
            if let Err(e) = crate::platform::handle_custom_client_staging_dir_before_update(
                &custom_client_staging_dir,
            ) {
                remove_update_file(file_path);
                bail!(
                    "Failed to handle custom client staging dir before update: {}",
                    e
                );
            }
            Some(custom_client_staging_dir)
        } else {
            // Clean up any residual staging directory from previous custom client
            let staging_dir = crate::platform::get_custom_client_staging_dir();
            hbb_common::allow_err!(crate::platform::remove_custom_client_staging_dir(
                &staging_dir
            ));
            None
        };
        log::info!(
            "MF Suporte: lançando o instalador \"{}\" --update na sessão {}",
            version,
            session_id
        );
        match crate::platform::launch_verified_exe_update_as_system(
            p,
            expected_sha256,
            expected_size,
            session_id,
        ) {
            Ok(()) => {
                log::info!("New version \"{}\" is launched.", version);
                Ok(())
            }
            Err(e) => {
                if let Some(dir) = custom_client_staging_dir {
                    hbb_common::allow_err!(crate::platform::remove_custom_client_staging_dir(
                        &dir
                    ));
                }
                remove_update_file(file_path);
                // MF Suporte: o mesmo texto, com o erro original guardado (número do Windows, etapa).
                let text = format!("Failed to run the new version \"{}\": {}", version, e);
                return Err(e.context(text));
            }
        }
    }
}

/// Queries all active connections (remote, file-transfer, port-forward, camera, terminal)
/// from every logged-in user's --server process via IPC.
/// The root service cannot read connection state directly since connections
/// live in user --server processes. Handles fast user switching by querying
/// all GUI users, including the login-window server at UID 0. Falls back to
/// false (assumes sessions active) on any IPC error to avoid updating during
/// an unknown session state.
#[cfg(target_os = "macos")]
pub fn has_no_active_conns_ipc() -> bool {
    let result = match hbb_common::tokio::runtime::Runtime::new() {
        Ok(rt) => rt.block_on(query_no_active_conns_ipc()),
        Err(err) => Err(hbb_common::anyhow::anyhow!(
            "failed to create IPC runtime: {err}"
        )),
    };
    match result {
        Ok(no_active_conns) => no_active_conns,
        Err(err) => {
            log::warn!(
                "[root-update] Unable to determine active connection state; deferring update: {}",
                err
            );
            false
        }
    }
}

#[cfg(target_os = "macos")]
async fn query_no_active_conns_ipc() -> ResultType<bool> {
    const IPC_TIMEOUT_MS: u64 = 1_000;
    // An empty GUI user set maps to UID 0 so LoginWindow must also confirm it is idle.
    let uids = crate::platform::get_logged_in_uids();
    for uid in uids {
        let mut conn = crate::ipc::connect_for_uid(IPC_TIMEOUT_MS, uid, "")
            .await
            .map_err(|err| {
                hbb_common::anyhow::anyhow!("IPC connection failed for uid {uid}: {err}")
            })?;
        conn.send(&crate::ipc::Data::HasNoActiveConns(None))
            .await
            .map_err(|err| hbb_common::anyhow::anyhow!("IPC send failed for uid {uid}: {err}"))?;
        match conn.next_timeout(IPC_TIMEOUT_MS).await {
            Ok(Some(crate::ipc::Data::HasNoActiveConns(Some(true)))) => {}
            Ok(Some(crate::ipc::Data::HasNoActiveConns(Some(false)))) => return Ok(false),
            Ok(Some(_)) => bail!("unexpected active-connection IPC response for uid {uid}"),
            Ok(None) => bail!("active-connection IPC closed for uid {uid}"),
            Err(err) => bail!("active-connection IPC failed for uid {uid}: {err}"),
        }
    }
    Ok(true)
}

#[cfg(target_os = "macos")]
fn wait_for_failed_update_retry() {
    const FAILURE_MARKER: &str = "/var/root/.rustdeskupdate_failed";
    let marker = std::path::Path::new(FAILURE_MARKER);
    if !marker.exists() {
        return;
    }

    // The updater script records failure immediately before launchd restarts
    // the old daemon. Preserve the retry deadline across that restart instead
    // of consuming the marker and retrying the same broken release in 30 sec.
    let remaining = std::fs::metadata(marker)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| {
            std::time::SystemTime::now()
                .duration_since(modified)
                .ok()
        })
        .map(|elapsed| RETRY_INTERVAL.saturating_sub(elapsed))
        .unwrap_or(RETRY_INTERVAL);
    if !remaining.is_zero() {
        log::info!(
            "[root-update] Previous update failed; retrying in {} seconds.",
            remaining.as_secs()
        );
        std::thread::sleep(remaining);
    }
    match std::fs::remove_file(marker) {
        Ok(()) => log::info!("[root-update] Previous update retry interval elapsed."),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => log::warn!("[root-update] Failed to clear failure marker: {}", err),
    }
}

/// Starts the background silent auto-update scheduler for macOS.
/// Called from `start_os_service()` which runs as root via LaunchDaemon.
#[cfg(target_os = "macos")]
pub fn start_auto_update_macos() {
    let spawn_result = std::thread::Builder::new()
        .name("rustdesk-auto-update".to_owned())
        .spawn(|| {
            log::info!("[root-update] Auto-update scheduler thread started.");
            std::thread::sleep(INITIAL_CHECK_DELAY);
            wait_for_failed_update_retry();
            let mut interval = DUR_ONE_DAY;
            loop {
                log::info!("[root-update] Running scheduled update check...");
                let no_active_conns = has_no_active_conns_ipc();
                if !no_active_conns {
                    log::info!("[root-update] Active session in progress, retrying in 10 min.");
                    interval = MIN_INTERVAL;
                } else {
                    match check_update_as_root() {
                        Ok(update_started) => {
                            if update_started {
                                // The replacement script is detached and may fail
                                // after this process returns. Always retry at the
                                // failure interval until the new daemon replaces us.
                                interval = RETRY_INTERVAL;
                            } else {
                                interval = DUR_ONE_DAY;
                            }
                        }
                        Err(e) => {
                            log::error!("[root-update] Update check failed: {}", e);
                            interval = RETRY_INTERVAL;
                        }
                    }
                }
                std::thread::sleep(interval);
            }
        });
    if let Err(err) = spawn_result {
        log::error!("[root-update] Failed to start scheduler thread: {}", err);
    }
}

#[cfg(target_os = "macos")]
pub fn check_update_as_root() -> ResultType<bool> {
    let _update_lock = acquire_mac_update_lock()?;
    // Allow-auto-update setting
    if !config::Config::get_bool_option(keys::OPTION_ALLOW_AUTO_UPDATE) {
        log::info!("[root-update] Auto update is disabled, skipping.");
        return Ok(false);
    }
    if crate::is_custom_client() {
        log::info!("[root-update] Custom client detected, skipping stock update.");
        return Ok(false);
    }
    // Clean up only old temp dirs from previous failed updates. The detached
    // installer keeps using its update directory after this process exits and
    // releases the advisory lock, so a newly-started daemon must not remove a
    // directory that still belongs to the active transaction.
    if let Ok(entries) = std::fs::read_dir("/tmp") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with(".rustdeskupdate-root-")
                || name_str.starts_with(".rustdeskdownload-")
            {
                let path = entry.path();
                let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                let mode = metadata.mode() & 0o7777;
                let is_stale = metadata
                    .modified()
                    .ok()
                    .and_then(|modified| std::time::SystemTime::now().duration_since(modified).ok())
                    .is_some_and(|age| age >= RETRY_INTERVAL);
                if metadata.file_type().is_dir() && metadata.uid() == 0 && mode == 0o700 && is_stale
                {
                    if let Err(err) = std::fs::remove_dir_all(&path) {
                        log::warn!(
                            "[root-update] Failed to remove stale temp dir {}: {}",
                            path.display(),
                            err
                        );
                    }
                }
            }
        }
    }
    if let Err(e) = do_check_software_update() {
        bail!("[root-update] Failed to check for software update: {}", e);
    }
    let update_url = crate::common::SOFTWARE_UPDATE_URL.lock().unwrap().clone();
    if update_url.is_empty() {
        log::info!("[root-update] No update available.");
        return Ok(false);
    }
    let query = current_update_artifact_query(false);
    let artifact = verified_update_artifact_from_release_page_url(&update_url, &query)?;
    let dmg_url = artifact.url.as_str();
    log::info!(
        "[root-update] New version: {}, downloading from {}",
        artifact.version,
        dmg_url
    );
    // Validate URL against GitHub release allowlist before downloading as root
    let Some(file_path_validated) = get_update_download_file_from_url(dmg_url) else {
        bail!("[root-update] URL failed allowlist check: {}", dmg_url);
    };
    drop(file_path_validated);
    // Use mktemp so a local user cannot pre-create a predictable path and
    // permanently deny updates for a reused service PID.
    let private_tmp_output = std::process::Command::new("/usr/bin/mktemp")
        .args(["-d", "/tmp/.rustdeskdownload-XXXXXX"])
        .output()?;
    if !private_tmp_output.status.success() {
        bail!(
            "[root-update] Failed to create private download directory: {}",
            String::from_utf8_lossy(&private_tmp_output.stderr).trim()
        );
    }
    let private_tmp = String::from_utf8(private_tmp_output.stdout)
        .map_err(|err| hbb_common::anyhow::anyhow!("[root-update] mktemp output error: {}", err))?
        .trim()
        .to_owned();
    if private_tmp.is_empty() {
        bail!("[root-update] mktemp returned an empty download directory");
    }
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&private_tmp, std::fs::Permissions::from_mode(0o700))?;
    }
    let file_path = Path::new(&private_tmp).join(&artifact.file_name);
    let tmp_path = file_path.to_string_lossy().to_string();
    if let Err(err) =
        ensure_verified_update_artifact(dmg_url, &file_path, artifact.size, &artifact.sha256)
    {
        if let Err(cleanup_err) = std::fs::remove_dir_all(&private_tmp) {
            log::warn!(
                "[root-update] Failed to remove temp dir {}: {}",
                private_tmp,
                cleanup_err
            );
        }
        return Err(err);
    }
    log::info!("[root-update] Downloaded and verified at {}", tmp_path);
    // Recheck active sessions before installing — download can take minutes
    if !has_no_active_conns_ipc() {
        if let Err(e) = std::fs::remove_dir_all(&private_tmp) {
            log::warn!("[root-update] Failed to remove temp dir {}: {}", private_tmp, e);
        }
        bail!("[root-update] Active session started during download, deferring update.");
    }
    // Install silently as root
    let result = crate::platform::update_from_dmg_as_root(&tmp_path, &artifact.version);
    // Clean up download directory
    if let Err(e) = std::fs::remove_dir_all(&private_tmp) {
        log::warn!(
            "[root-update] Failed to remove temp dir {}: {}",
            private_tmp,
            e
        );
    }
    result.map(|_| true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_check_retries_soon_after_failure_or_active_connection() {
        // Antes, falhar na primeira checagem (ex.: rede fora logo depois do boot) empurrava a
        // próxima para 24 h.
        assert_eq!(
            retry_delay_after(&Err(hbb_common::anyhow::anyhow!("rede")), 0),
            Some(RETRY_INTERVAL)
        );
        assert_eq!(
            retry_delay_after(&Ok(UpdateOutcome::SkippedActiveConns), 0),
            Some(RETRY_INTERVAL)
        );
        // Checagem concluída: nada pendente, a próxima é a da agenda (não mais "24 h fixas").
        assert_eq!(retry_delay_after(&Ok(UpdateOutcome::NoUpdate), 0), None);
        assert_eq!(retry_delay_after(&Ok(UpdateOutcome::Disabled), 0), None);
        assert_eq!(
            retry_delay_after(&Ok(UpdateOutcome::NotifiedAvailable), 0),
            None
        );
        assert!(RETRY_INTERVAL >= MIN_INTERVAL);
        assert!(RETRY_INTERVAL > INSTALLER_GRACE);
        assert!(SCHEDULE_TICK <= Duration::from_secs(60));
    }

    #[test]
    fn failing_installer_is_not_relaunched_every_30_minutes_forever() {
        // 1º lançamento e o serviço continua vivo: tenta de novo cedo.
        assert_eq!(
            retry_delay_after(&Ok(UpdateOutcome::Launched), 1),
            Some(RETRY_INTERVAL)
        );
        // A partir do 2º sem reiniciar: só 1 vez por dia.
        assert_eq!(
            retry_delay_after(&Ok(UpdateOutcome::Launched), MAX_QUICK_RELAUNCHES),
            Some(DUR_ONE_DAY)
        );
        assert_eq!(
            retry_delay_after(&Ok(UpdateOutcome::Launched), 7),
            Some(DUR_ONE_DAY)
        );
        // O contador não afeta falha de rede nem conexão ativa.
        assert_eq!(
            retry_delay_after(&Err(hbb_common::anyhow::anyhow!("rede")), 7),
            Some(RETRY_INTERVAL)
        );
    }

    #[test]
    fn only_finished_checks_count_as_last_check() {
        // Falha de rede e conexão ativa não "gastam" o horário marcado: a nova tentativa vem
        // da espera de 30 min.
        assert!(!counts_as_completed_check(&Err(
            hbb_common::anyhow::anyhow!("rede")
        )));
        assert!(!counts_as_completed_check(&Ok(
            UpdateOutcome::SkippedActiveConns
        )));
        assert!(counts_as_completed_check(&Ok(UpdateOutcome::NoUpdate)));
        assert!(counts_as_completed_check(&Ok(UpdateOutcome::Disabled)));
        assert!(counts_as_completed_check(&Ok(
            UpdateOutcome::NotifiedAvailable
        )));
        assert!(counts_as_completed_check(&Ok(UpdateOutcome::Launched)));
    }

    #[test]
    fn no_second_installer_within_grace_period() {
        let now = Instant::now();
        assert!(!launched_recently(None, now));
        assert!(launched_recently(Some(now), now));
        assert!(launched_recently(
            Some(now),
            now + INSTALLER_GRACE - Duration::from_secs(1)
        ));
        assert!(!launched_recently(Some(now), now + INSTALLER_GRACE));
        assert!(!launched_recently(
            Some(now),
            now + INSTALLER_GRACE + Duration::from_secs(60)
        ));
        // Instante do lançamento no futuro (não deveria acontecer): conta como recente.
        assert!(launched_recently(Some(now + Duration::from_secs(10)), now));
    }
}
