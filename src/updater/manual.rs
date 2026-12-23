// MF Suporte: atualização pedida pelo usuário (botão "Buscar atualizações" no Sobre ou a
// pergunta ao abrir a janela principal).
//
// - A tela (usuário comum) só VERIFICA se há versão nova, pelo mesmo caminho verificado do
//   serviço (latest_verified_mf_release: só o GitHub do fork, metadados assinados com a chave da
//   MFSolution, release maior que MF_RELEASE). Ver `gui_check_available_json`.
// - Para instalar, a tela manda ao serviço (processo `--server`, SYSTEM) a mensagem IPC
//   `Data::MfUpdateNow`, que NÃO tem parâmetros: nenhuma URL, caminho, hash ou versão sai da
//   tela. O serviço refaz a verificação sozinho (check_update com manually = true) e instala pelo
//   caminho de sempre (launch_verified_exe_update_as_system). Quem conseguir falar com o IPC só
//   consegue instalar uma versão mais nova legitimamente assinada.
// - A tela acompanha pelo estado (`Data::MfUpdateStatus(None)` -> `Some(estado)`).
use super::{check_update, installer_grace_remaining, UpdateOutcome, INSTALLER_GRACE};
use hbb_common::log;
use serde_derive::{Deserialize, Serialize};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

/// Intervalo mínimo entre pedidos manuais ACEITOS. Pedido mais rápido devolve o estado atual
/// sem nova busca (quem fala com o IPC não consegue fazer o serviço consultar o GitHub em loop).
pub(crate) const MIN_MANUAL_REQUEST_INTERVAL: Duration = Duration::from_secs(10);

/// Intervalo das linhas de log de pedido recusado/ignorado (o IPC decide quantos chegam).
const REJECTED_LOG_INTERVAL: Duration = Duration::from_secs(60);

/// Instante do último pedido manual aceito.
static LAST_ACCEPTED_REQUEST: Mutex<Option<Instant>> = Mutex::new(None);

/// `true` se o último pedido aceito foi há menos de MIN_MANUAL_REQUEST_INTERVAL.
pub(crate) fn manual_request_too_soon(last_accepted: Option<Instant>, now: Instant) -> bool {
    last_accepted.is_some_and(|t| now.saturating_duration_since(t) < MIN_MANUAL_REQUEST_INTERVAL)
}

/// Estado da atualização manual, consultado pela tela por IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "detail", rename_all = "kebab-case")]
pub enum MfUpdateState {
    Idle,
    Checking,
    Downloading {
        downloaded: u64,
        total: u64,
    },
    Installing,
    UpToDate,
    /// Mensagem curta (o detalhe vai só para o log).
    Failed(String),
}

/// Trava de "um pedido manual por vez": pedidos repetidos enquanto um está rodando são ignorados.
pub(crate) struct ManualUpdateGate(AtomicBool);

impl ManualUpdateGate {
    pub(crate) const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    /// `true` se este pedido pode rodar; `false` se já há um em andamento.
    pub(crate) fn try_begin(&self) -> bool {
        self.0
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub(crate) fn finish(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

static MANUAL_UPDATE_GATE: ManualUpdateGate = ManualUpdateGate::new();

lazy_static::lazy_static! {
    static ref MF_UPDATE_STATE: Mutex<MfUpdateState> = Mutex::new(MfUpdateState::Idle);
}

pub(super) fn set_state(state: MfUpdateState) {
    *MF_UPDATE_STATE.lock().unwrap_or_else(|e| e.into_inner()) = state;
}

/// Estado atual; em "Baixando" preenche os bytes já recebidos.
pub fn mf_update_state() -> MfUpdateState {
    let state = MF_UPDATE_STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    match state {
        MfUpdateState::Downloading { total, .. } => MfUpdateState::Downloading {
            downloaded: super::download::downloaded_bytes().min(total),
            total,
        },
        other => other,
    }
}

/// Estado final de uma execução manual (o que a tela mostra ao terminar).
pub(crate) fn state_after_manual_run(
    result: &hbb_common::ResultType<UpdateOutcome>,
) -> MfUpdateState {
    match result {
        Ok(UpdateOutcome::Launched) => MfUpdateState::Installing,
        Ok(UpdateOutcome::NoUpdate) => MfUpdateState::UpToDate,
        Ok(UpdateOutcome::Disabled) => MfUpdateState::Failed("desativada".to_owned()),
        // Não acontece no manual (ignora conexões ativas), mas fica coberto.
        Ok(UpdateOutcome::SkippedActiveConns) => MfUpdateState::Failed("conexão ativa".to_owned()),
        // Só a checagem automática no modo "mostrar aviso" devolve isto; o manual nunca.
        Ok(UpdateOutcome::NotifiedAvailable) => MfUpdateState::Failed("aviso".to_owned()),
        Err(_) => MfUpdateState::Failed("erro".to_owned()),
    }
}

fn manual_update_allowed() -> Result<(), &'static str> {
    if !crate::is_server() {
        // A tela (flutter/lib/desktop/widgets/mf_update.dart) compara este texto para avisar
        // que o serviço não está rodando: mudar lá também.
        return Err("este processo não é o serviço");
    }
    if !crate::platform::is_installed() {
        return Err("o MF Suporte não está instalado");
    }
    if !crate::platform::is_root() {
        return Err("o serviço não está rodando como SYSTEM");
    }
    Ok(())
}

/// Estado depois de uma execução que terminou sem chegar ao fim normal (pânico) ou que parou
/// no meio: "Verificando"/"Baixando" (e qualquer estado, em pânico) viram erro.
pub(crate) fn state_after_abandoned_run(
    state: &MfUpdateState,
    panicking: bool,
) -> Option<MfUpdateState> {
    if panicking
        || matches!(
            state,
            MfUpdateState::Checking | MfUpdateState::Downloading { .. }
        )
    {
        Some(MfUpdateState::Failed("erro".to_owned()))
    } else {
        None
    }
}

/// Libera a trava ao sair da thread da atualização manual, inclusive em pânico.
struct ManualRunGuard;

impl Drop for ManualRunGuard {
    fn drop(&mut self) {
        let panicking = std::thread::panicking();
        {
            let mut state = MF_UPDATE_STATE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(next) = state_after_abandoned_run(&state, panicking) {
                if panicking {
                    log::error!("MF Suporte: a atualização manual terminou com pânico");
                }
                *state = next;
            }
        }
        MANUAL_UPDATE_GATE.finish();
    }
}

/// Chamado pelo IPC (`Data::MfUpdateNow`) no processo `--server`. Não recebe nada da tela.
/// Devolve o estado logo depois de aceitar (ou ignorar) o pedido.
pub fn request_manual_update() -> MfUpdateState {
    request_update(true)
}

/// Chamado pelo IPC (`Data::MfUpdateAutoNow`): a tela (modo "atualizar em silêncio", ao abrir)
/// pede uma checagem como a automática: respeita conexão ativa (antes e depois do download) e,
/// se houver, só marca a nova tentativa normal de 30 min no laço do serviço. Sem parâmetros.
pub fn request_auto_update() -> MfUpdateState {
    request_update(false)
}

fn request_update(manually: bool) -> MfUpdateState {
    if let Err(reason) = manual_update_allowed() {
        hbb_common::throttled_log!(
            REJECTED_LOG_INTERVAL,
            warn,
            "MF Suporte: pedido de atualização manual recusado: {}",
            reason
        );
        if !MANUAL_UPDATE_GATE.is_busy() {
            set_state(MfUpdateState::Failed(reason.to_owned()));
        }
        return mf_update_state();
    }
    if !MANUAL_UPDATE_GATE.try_begin() {
        hbb_common::throttled_log!(
            REJECTED_LOG_INTERVAL,
            info,
            "MF Suporte: pedido de atualização manual ignorado: já há um em andamento"
        );
        return mf_update_state();
    }
    {
        let mut last = LAST_ACCEPTED_REQUEST
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if manual_request_too_soon(*last, now) {
            MANUAL_UPDATE_GATE.finish();
            hbb_common::throttled_log!(
                REJECTED_LOG_INTERVAL,
                info,
                "MF Suporte: pedido de atualização manual ignorado: menos de {} s desde o último",
                MIN_MANUAL_REQUEST_INTERVAL.as_secs()
            );
            return mf_update_state();
        }
        *last = Some(now);
    }
    log::info!(
        "MF Suporte: atualização {} pedida pela tela (instalada {})",
        if manually {
            "manual"
        } else {
            "automática (ao abrir)"
        },
        crate::common::mf_display_version()
    );
    set_state(MfUpdateState::Checking);
    let spawned = std::thread::Builder::new()
        .name("mf-manual-update".to_owned())
        .spawn(move || run_manual_update(manually));
    if let Err(err) = spawned {
        log::error!(
            "MF Suporte: não foi possível iniciar a atualização manual: {}",
            err
        );
        set_state(MfUpdateState::Failed("erro".to_owned()));
        MANUAL_UPDATE_GATE.finish();
    }
    mf_update_state()
}

fn run_manual_update(manually: bool) {
    // Libera a trava (e marca erro se parou no meio) mesmo se algo abaixo entrar em pânico.
    let _guard = ManualRunGuard;
    let result = if manually {
        check_update(true)
    } else {
        // Como a automática: respeita conexão ativa, grava a última verificação e deixa a nova
        // tentativa (30 min) para o laço do serviço.
        let (result, retry) = super::run_check_and_record(false);
        if let Some(delay) = retry {
            super::request_retry_in(delay);
        }
        result
    };
    match &result {
        Ok(outcome) => log::info!(
            "MF Suporte: atualização pedida pela tela terminou: {:?}",
            outcome
        ),
        Err(err) => log::error!(
            target: crate::common::MF_LOG_JA_CONTADO,
            "MF Suporte: atualização pedida pela tela falhou: {}",
            err
        ),
    }
    let state = state_after_manual_run(&result);
    let launched = state == MfUpdateState::Installing;
    set_state(state);
    if launched {
        // O instalador encerra este processo. Se não encerrar, ele falhou: avisa a tela e libera.
        // Espera só o que falta desde o lançamento (que pode ter sido da checagem automática).
        std::thread::sleep(installer_grace_remaining());
        log::error!(
            target: crate::common::MF_LOG_JA_CONTADO,
            "MF Suporte: o instalador foi lançado há {} s e o serviço continua no ar; atualização considerada falha",
            INSTALLER_GRACE.as_secs()
        );
        set_state(MfUpdateState::Failed("instalador".to_owned()));
    }
}

/// Tela (usuário comum): só consulta se há versão nova. Resposta em JSON para o Flutter:
/// `{"status": "available" | "latest" | "error", "version": "...", "current": "..."}`.
pub fn gui_check_available_json() -> String {
    let current = crate::common::mf_display_version();
    log::info!(
        "MF Suporte: tela verificando atualizações (instalada {})",
        current
    );
    let value = match super::latest_verified_mf_release() {
        Ok(Some(release)) => match crate::common::mf_release_from_release_id(&release.release_id) {
            Ok((version, _)) => {
                log::info!("MF Suporte: tela encontrou a versão {}", version);
                serde_json::json!({"status": "available", "version": version, "current": current})
            }
            Err(err) => {
                log::warn!("MF Suporte: tag assinada inválida: {}", err);
                serde_json::json!({"status": "error", "current": current})
            }
        },
        Ok(None) => {
            log::info!("MF Suporte: tela: sem atualização (instalada {})", current);
            serde_json::json!({"status": "latest", "version": current, "current": current})
        }
        Err(err) => {
            log::warn!(
                "MF Suporte: tela não conseguiu verificar atualizações: {}",
                err
            );
            serde_json::json!({"status": "error", "current": current})
        }
    };
    value.to_string()
}

/// "true" se o serviço disser que há sessão remota ativa, "false" se não houver, "unreachable"
/// se o serviço não responder (a tela então segue como antes: sem serviço não há instalação).
pub fn gui_active_conns_json() -> String {
    let result = std::thread::spawn(crate::ipc::mf_active_conns_ipc).join();
    match result {
        Ok(Ok(active)) => active.to_string(),
        Ok(Err(err)) => {
            log::trace!("MF Suporte: serviço não respondeu se há sessão ativa: {}", err);
            "unreachable".to_owned()
        }
        Err(_) => "unreachable".to_owned(),
    }
}

/// Tela: pede a atualização (`start = true`) ou consulta o estado, por IPC ao serviço.
/// Se o serviço não responder, devolve `{"state": "unreachable"}` (esperado durante a
/// instalação, quando o serviço é encerrado).
pub fn gui_update_ipc_json(start: bool, auto: bool) -> String {
    // Thread própria: as funções de IPC criam um runtime tokio e não podem rodar dentro de outro.
    let result = std::thread::spawn(move || crate::ipc::mf_update_ipc(start, auto)).join();
    match result {
        Ok(Ok(state)) => serde_json::to_string(&state)
            .unwrap_or_else(|_| r#"{"state":"unreachable"}"#.to_owned()),
        Ok(Err(err)) => {
            if start {
                log::warn!(
                    "MF Suporte: serviço não recebeu o pedido de atualização: {}",
                    err
                );
            } else {
                // Consultado a cada segundo pela tela: trace para não encher o log.
                log::trace!(
                    "MF Suporte: serviço não respondeu o estado da atualização: {}",
                    err
                );
            }
            r#"{"state":"unreachable"}"#.to_owned()
        }
        Err(_) => r#"{"state":"unreachable"}"#.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::Data;

    #[test]
    fn update_now_ipc_message_carries_no_parameters() {
        let value = serde_json::to_value(&Data::MfUpdateNow).unwrap();
        assert_eq!(value, serde_json::json!({"t": "MfUpdateNow"}));
        // A variante é unitária: não existe campo onde a tela poderia mandar URL, caminho,
        // hash ou versão.
        let parsed: Data = serde_json::from_str(r#"{"t":"MfUpdateNow"}"#).unwrap();
        assert!(matches!(parsed, Data::MfUpdateNow));
        // Conteúdo extra mandado no IPC é recusado na desserialização (nunca vira parâmetro).
        assert!(serde_json::from_str::<Data>(
            r#"{"t":"MfUpdateNow","c":"https://example.com/MFSuporte-x86_64.exe"}"#
        )
        .is_err());
    }

    #[test]
    fn auto_update_ipc_message_carries_no_parameters() {
        let value = serde_json::to_value(&Data::MfUpdateAutoNow).unwrap();
        assert_eq!(value, serde_json::json!({"t": "MfUpdateAutoNow"}));
        let parsed: Data = serde_json::from_str(r#"{"t":"MfUpdateAutoNow"}"#).unwrap();
        assert!(matches!(parsed, Data::MfUpdateAutoNow));
        assert!(serde_json::from_str::<Data>(
            r#"{"t":"MfUpdateAutoNow","c":"https://example.com/MFSuporte-x86_64.exe"}"#
        )
        .is_err());
    }

    #[test]
    fn update_status_ipc_roundtrip() {
        for state in [
            MfUpdateState::Idle,
            MfUpdateState::Checking,
            MfUpdateState::Downloading {
                downloaded: 10,
                total: 20,
            },
            MfUpdateState::Installing,
            MfUpdateState::UpToDate,
            MfUpdateState::Failed("erro".to_owned()),
        ] {
            let data = Data::MfUpdateStatus(Some(state.clone()));
            let text = serde_json::to_string(&data).unwrap();
            match serde_json::from_str::<Data>(&text).unwrap() {
                Data::MfUpdateStatus(Some(parsed)) => assert_eq!(parsed, state),
                other => panic!("unexpected {:?}", other),
            }
        }
        // A tela lê o JSON do estado: formato estável.
        assert_eq!(
            serde_json::to_value(&MfUpdateState::Downloading {
                downloaded: 1,
                total: 2
            })
            .unwrap(),
            serde_json::json!({"state": "downloading", "detail": {"downloaded": 1, "total": 2}})
        );
        assert_eq!(
            serde_json::to_value(&MfUpdateState::UpToDate).unwrap(),
            serde_json::json!({"state": "up-to-date"})
        );
    }

    #[test]
    fn repeated_manual_request_is_ignored_while_running() {
        let gate = ManualUpdateGate::new();
        assert!(gate.try_begin());
        assert!(gate.is_busy());
        assert!(!gate.try_begin());
        assert!(!gate.try_begin());
        gate.finish();
        assert!(!gate.is_busy());
        assert!(gate.try_begin());
    }

    #[test]
    fn manual_requests_closer_than_30_seconds_are_ignored() {
        let now = Instant::now();
        assert!(!manual_request_too_soon(None, now));
        assert!(manual_request_too_soon(Some(now), now));
        assert!(manual_request_too_soon(
            Some(now),
            now + MIN_MANUAL_REQUEST_INTERVAL - Duration::from_secs(1)
        ));
        assert!(!manual_request_too_soon(
            Some(now),
            now + MIN_MANUAL_REQUEST_INTERVAL
        ));
        assert_eq!(MIN_MANUAL_REQUEST_INTERVAL, Duration::from_secs(10));
    }

    #[test]
    fn abandoned_or_panicked_run_does_not_leave_screen_waiting() {
        let failed = Some(MfUpdateState::Failed("erro".to_owned()));
        assert_eq!(
            state_after_abandoned_run(&MfUpdateState::Checking, false),
            failed
        );
        assert_eq!(
            state_after_abandoned_run(
                &MfUpdateState::Downloading {
                    downloaded: 1,
                    total: 2
                },
                false
            ),
            failed
        );
        // Fim normal: o estado final fica como está.
        assert_eq!(
            state_after_abandoned_run(&MfUpdateState::UpToDate, false),
            None
        );
        assert_eq!(
            state_after_abandoned_run(&MfUpdateState::Installing, false),
            None
        );
        // Pânico: sempre erro, mesmo em "Instalando".
        assert_eq!(
            state_after_abandoned_run(&MfUpdateState::Installing, true),
            failed
        );
    }

    #[test]
    fn manual_run_outcome_maps_to_screen_state() {
        assert_eq!(
            state_after_manual_run(&Ok(UpdateOutcome::Launched)),
            MfUpdateState::Installing
        );
        assert_eq!(
            state_after_manual_run(&Ok(UpdateOutcome::NoUpdate)),
            MfUpdateState::UpToDate
        );
        assert!(matches!(
            state_after_manual_run(&Err(hbb_common::anyhow::anyhow!("rede"))),
            MfUpdateState::Failed(_)
        ));
        assert!(matches!(
            state_after_manual_run(&Ok(UpdateOutcome::Disabled)),
            MfUpdateState::Failed(_)
        ));
    }
}
