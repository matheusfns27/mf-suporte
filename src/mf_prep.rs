// MF Suporte (fork MFSolution): "Ligar a distância" (r17). Ver ferramentas/LEIA-ME-preparar.md.
//
// - Quem prepara o Windows (placa de rede, energia, hibernação) é o serviço, e só com uma opção marcada neste
//   computador. O que muda é uma lista fixa (`regras`), com o valor anterior guardado para devolver.
// - O painel não manda preparar: nenhuma resposta dele chega às opções. Ele só recebe a situação (`mf_prep`).
mod bios;
mod regras;
mod sistema;

use hbb_common::{
    config::{Config, LocalConfig},
    log,
};
use regras::{Estado, Insistencia, Marca, Opcoes, Pedido, Reenvio};
use serde_json::{json, Value};
use sistema::Windows;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Condvar, Mutex, Once,
    },
    time::{Duration, Instant},
};

/// Gravadas só pelo serviço (ipc::Data::MfPreparo).
pub const MF_OPTION_PREPARAR: &str = "mf-preparar";
pub const MF_OPTION_HIBERNAR: &str = "mf-hibernar";
/// A caixa da instalação, em `install_me`.
pub const MF_INSTALAR_PREPARADO: &str = "mfpreparar";
/// Na conta de quem instalou: a caixa foi marcada e o serviço novo ainda não sabe.
const MF_OPTION_PEDIDO: &str = "mf-preparar-pedido";
const PEDIDO_DA_INSTALACAO: &str = r#"{"modo":"ligar"}"#;

const INTERVALO: Duration = Duration::from_secs(5 * 60);
const INTERVALO_BIOS: Duration = Duration::from_secs(24 * 60 * 60);
const LIMITE_BIOS: Duration = Duration::from_secs(10);
/// Quanto o primeiro cadastro espera: o painel apaga a situação que tinha quando o cadastro chega sem ela.
const ESPERA_PRIMEIRA: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Controle {
    /// Quando a thread começou. `None`: este processo não prepara nada.
    inicio: Option<Instant>,
    estado: Option<Estado>,
    /// Cada pedido da tela soma um; `atendido` é o último que já valeu.
    pedido: u64,
    atendido: u64,
    fabricante: String,
    modelo: String,
    bios: &'static str,
    reenvio: Reenvio,
    insistencia: Insistencia,
}

impl Controle {
    fn cadastro(&self) -> Option<Value> {
        self.estado
            .as_ref()
            .map(|e| regras::cadastro(e, self.bios, &self.fabricante, &self.modelo))
    }

    /// Pedido igual ao que já vale. `true` = a thread tem de acordar: a última conferência não deu certo.
    fn insistir(&mut self, agora: Instant) -> bool {
        let estado = self
            .estado
            .as_ref()
            .filter(|_| self.atendido == self.pedido);
        let tentar = self.insistencia.tentar(estado, agora);
        if tentar {
            self.pedido += 1;
        }
        tentar
    }

    /// Muda e anota se o cadastro precisa ser reenviado.
    fn mudar(&mut self, f: impl FnOnce(&mut Self)) {
        let antes = self.cadastro();
        f(self);
        if self.cadastro() != antes {
            self.reenvio.anotar();
        }
    }
}

lazy_static::lazy_static! {
    static ref CONTROLE: Mutex<Controle> = Mutex::new(Controle {
        bios: regras::BIOS_DESCONHECIDA,
        ..Default::default()
    });
    static ref PEDIDO: Condvar = Condvar::new();
}

fn opcoes() -> Opcoes {
    Opcoes::ler(
        &Config::get_option(MF_OPTION_PREPARAR),
        &Config::get_option(MF_OPTION_HIBERNAR),
    )
}

fn guardar_opcoes(opcoes: Opcoes) {
    for (chave, valor) in [
        (MF_OPTION_PREPARAR, opcoes.modo.texto()),
        (MF_OPTION_HIBERNAR, opcoes.texto_hibernar()),
    ] {
        if Config::get_option(chave) != valor {
            Config::set_option(chave.to_owned(), valor.to_owned());
        }
    }
}

// ── Lado do serviço ─────────────────────────────────────────────────────────────────────────

/// Só o serviço instalado, como SYSTEM.
fn pode_agir() -> bool {
    crate::is_server() && crate::platform::is_root() && crate::platform::is_installed()
}

/// A configuração do serviço sobrevive à desinstalação. Numa instalação nova, a opção marcada antes não vale: a caixa
/// nasce desmarcada e quem instala pode ser outra pessoa.
fn esquecer_instalacao_anterior() {
    static UMA_VEZ: Once = Once::new();
    UMA_VEZ.call_once(|| {
        if regras::veio_de_desinstalacao(&mut Windows) {
            guardar_opcoes(Opcoes::default());
        }
    });
}

/// Chamado uma vez pelo `--server`. Não depende do contato com o painel: desmarcar devolve também com o acesso
/// desligado no "Fechar".
pub fn iniciar() {
    if !pode_agir() {
        return;
    }
    CONTROLE.lock().unwrap().inicio = Some(Instant::now());
    let thread = std::thread::Builder::new()
        .name("mf-prep".to_owned())
        .spawn(preparar_sempre);
    if let Err(err) = thread {
        CONTROLE.lock().unwrap().inicio = None;
        log::warn!("MF Suporte: a thread de preparar o Windows não iniciou: {err}");
    }
}

fn preparar_sempre() {
    esquecer_instalacao_anterior();
    let (computador, placa_mae) = sistema::identificacao();
    let (fabricante, modelo) = regras::fabricante_e_modelo(
        [computador[0].as_str(), computador[1].as_str()],
        [placa_mae[0].as_str(), placa_mae[1].as_str()],
    );
    let marca = Marca::do_fabricante(&fabricante);
    CONTROLE.lock().unwrap().mudar(|c| {
        c.fabricante = fabricante;
        c.modelo = modelo;
    });
    let mut proxima_bios = Instant::now();
    let mut avisos = Vec::new();
    loop {
        // Lido antes das opções: um pedido que chegue no meio é atendido na volta seguinte.
        let pedido = CONTROLE.lock().unwrap().pedido;
        let estado = regras::conferir(&mut Windows, opcoes());
        if estado.avisos != avisos {
            for aviso in &estado.avisos {
                log::warn!("MF Suporte: preparar o Windows: {aviso}");
            }
            avisos = estado.avisos.clone();
        }
        CONTROLE.lock().unwrap().mudar(|c| {
            if c.estado.as_ref().map(|e| (e.opcoes, e.situacao, e.motivo))
                != Some((estado.opcoes, estado.situacao, estado.motivo))
            {
                log::info!(
                    "MF Suporte: preparar o Windows: modo '{}', hibernar {}, {}{}",
                    estado.opcoes.modo.texto(),
                    estado.opcoes.hibernar,
                    estado.situacao,
                    estado.motivo.map(|m| format!(" ({m})")).unwrap_or_default()
                );
            }
            c.estado = Some(estado);
            c.atendido = pedido;
        });
        if let Some(marca) = marca {
            if Instant::now() >= proxima_bios {
                proxima_bios = Instant::now() + INTERVALO_BIOS;
                conferir_bios(marca);
            }
        }
        let controle = CONTROLE.lock().unwrap();
        let _ = PEDIDO.wait_timeout_while(controle, INTERVALO, |c| c.pedido == pedido);
    }
}

/// Em outra thread, para a BIOS que demora não segurar um pedido da tela.
fn conferir_bios(marca: Marca) {
    static OCUPADA: AtomicBool = AtomicBool::new(false);
    // A consulta anterior ainda está presa: não abre outra.
    if OCUPADA.swap(true, Ordering::SeqCst) {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let consulta = std::thread::Builder::new()
        .name("mf-bios".to_owned())
        .spawn(move || {
            let itens = bios::ler(marca);
            OCUPADA.store(false, Ordering::SeqCst);
            tx.send(itens).ok();
        });
    if let Err(err) = consulta {
        OCUPADA.store(false, Ordering::SeqCst);
        log::warn!("MF Suporte: a thread da BIOS não iniciou: {err}");
        return;
    }
    let espera = std::thread::Builder::new()
        .name("mf-bios-espera".to_owned())
        .spawn(move || {
            let bios = match rx.recv_timeout(LIMITE_BIOS) {
                Ok(Ok(itens)) => regras::interpretar_bios(marca, &itens),
                Ok(Err(err)) => {
                    log::info!("MF Suporte: Wake on LAN da BIOS não informado: {err}");
                    regras::BIOS_DESCONHECIDA
                }
                Err(_) => {
                    log::info!("MF Suporte: a BIOS não respondeu a tempo");
                    regras::BIOS_DESCONHECIDA
                }
            };
            CONTROLE.lock().unwrap().mudar(|c| c.bios = bios);
        });
    if let Err(err) = espera {
        log::warn!("MF Suporte: a thread da BIOS não iniciou: {err}");
    }
}

/// `mf_prep` do cadastro. `None` sem instalar.
pub fn prep() -> Option<Value> {
    CONTROLE.lock().unwrap().cadastro()
}

/// `true` quando o cadastro precisa ser reenviado, no máximo uma vez por minuto: quem ficar trocando a opção não
/// enche o painel de cadastros.
pub fn prep_mudou() -> bool {
    CONTROLE.lock().unwrap().reenvio.sair(Instant::now())
}

/// A primeira conferência já terminou, demorou demais ou não existe neste processo.
pub fn prep_pronto() -> bool {
    let controle = CONTROLE.lock().unwrap();
    controle.estado.is_some()
        || controle
            .inicio
            .map_or(true, |inicio| inicio.elapsed() >= ESPERA_PRIMEIRA)
}

/// ipc: consulta (`None`) ou pedido da tela (ver `Opcoes::com_pedido`). Responde com a situação, ou vazio se quem
/// recebeu não é o serviço instalado.
pub fn receber(pedido: Option<String>) -> String {
    if !pode_agir() {
        return String::new();
    }
    esquecer_instalacao_anterior();
    if let Some(pedido) = pedido {
        // Um pedido de cada vez: os dois campos são lidos e gravados juntos.
        let mut controle = CONTROLE.lock().unwrap();
        match Pedido::ler(opcoes(), &pedido) {
            Pedido::Mudar(novas) => {
                guardar_opcoes(novas);
                controle.pedido += 1;
                PEDIDO.notify_all();
            }
            // Não regrava, e só acorda a thread para tentar de novo o que falhou. Se ela ainda não atendeu o pedido
            // anterior, vai atender com estas.
            Pedido::Igual => {
                if controle.insistir(Instant::now()) {
                    PEDIDO.notify_all();
                }
            }
            Pedido::Invalido => {
                log::warn!("MF Suporte: pedido de preparar o Windows inválido, ignorado");
            }
        }
    }
    let controle = CONTROLE.lock().unwrap();
    resposta(
        opcoes(),
        controle
            .estado
            .as_ref()
            .filter(|_| controle.atendido == controle.pedido),
        sistema::tem_bateria(),
    )
    .to_string()
}

/// Sem `estado`, o serviço ainda está aplicando: a tela pergunta de novo.
fn resposta(opcoes: Opcoes, estado: Option<&Estado>, bateria: bool) -> Value {
    json!({
        "modo": opcoes.modo.texto(),
        "hibernar": opcoes.hibernar,
        "aplicando": estado.is_none(),
        "situacao": estado.map(|e| e.situacao),
        "motivo": estado.and_then(|e| e.motivo),
        "reiniciar": estado.map_or(false, |e| e.reiniciar),
        "modo_aplicado": estado.map_or(false, |e| e.modo_aplicado),
        "devolucao_pendente": estado.map_or(false, |e| e.devolucao_pendente),
        "bateria": bateria,
    })
}

/// `--import-config`: a conta de quem instala guarda uma cópia das opções do serviço, que pode ser antiga. Estas ficam
/// como estão no serviço.
pub fn manter_na_importacao(novas: &mut HashMap<String, String>, atuais: &HashMap<String, String>) {
    for chave in [MF_OPTION_PREPARAR, MF_OPTION_HIBERNAR] {
        match atuais.get(chave) {
            Some(valor) => novas.insert(chave.to_owned(), valor.clone()),
            None => novas.remove(chave),
        };
    }
}

/// `--mf-devolver-preparo`, no script de desinstalação (administrador, com o serviço já removido).
pub fn devolver_ao_desinstalar() {
    if !crate::platform::is_root() && !crate::platform::is_elevated(None).unwrap_or(false) {
        log::warn!("MF Suporte: devolver o preparo do Windows pede administrador");
        return;
    }
    for aviso in regras::devolver_ao_desinstalar(&mut Windows) {
        log::warn!("MF Suporte: devolver o preparo do Windows: {aviso}");
    }
}

// ── Lado da tela ────────────────────────────────────────────────────────────────────────────

/// Consulta (`None`) ou muda. Vazio se o serviço não respondeu. Bloqueia.
pub fn da_tela(pedido: Option<String>) -> String {
    if !crate::platform::is_self_service_running() {
        return String::new();
    }
    if pedido.is_some() {
        // A escolha feita agora vale mais que a caixa da instalação.
        esquecer_pedido_da_instalacao();
    }
    crate::ipc::mf_preparo(pedido).unwrap_or_else(|err| {
        log::warn!("MF Suporte: o serviço não respondeu sobre o preparo do Windows: {err}");
        String::new()
    })
}

fn esquecer_pedido_da_instalacao() {
    if !LocalConfig::get_option(MF_OPTION_PEDIDO).is_empty() {
        LocalConfig::set_option(MF_OPTION_PEDIDO.to_owned(), String::new());
    }
}

/// Instalação pela tela terminada (a silenciosa não mexe no preparo). Este processo encerra em seguida: quem entrega é
/// a janela que abre depois dela.
pub fn instalado(opcoes_da_instalacao: &str) {
    if marcado_na_instalacao(opcoes_da_instalacao) {
        LocalConfig::set_option(MF_OPTION_PEDIDO.to_owned(), "Y".to_owned());
    } else {
        esquecer_pedido_da_instalacao();
    }
}

fn marcado_na_instalacao(opcoes: &str) -> bool {
    opcoes
        .split_whitespace()
        .any(|opcao| opcao == MF_INSTALAR_PREPARADO)
}

/// Chamado ao abrir a janela principal. O serviço recém-instalado pode demorar a responder: insiste por 2 minutos e,
/// se não der, fica para a próxima abertura.
pub fn entregar_pedido_da_instalacao() {
    if LocalConfig::get_option(MF_OPTION_PEDIDO) != "Y" {
        return;
    }
    std::thread::spawn(|| {
        for vez in 0..12 {
            if vez > 0 {
                std::thread::sleep(Duration::from_secs(10));
            }
            // Mudado na tela enquanto esperava.
            if LocalConfig::get_option(MF_OPTION_PEDIDO) != "Y" {
                return;
            }
            let resposta = crate::ipc::mf_preparo(Some(PEDIDO_DA_INSTALACAO.to_owned()));
            if resposta.map_or(false, |r| !r.is_empty()) {
                esquecer_pedido_da_instalacao();
                return;
            }
        }
        log::warn!("MF Suporte: preparo pedido na instalação não entregue; fica para a próxima abertura");
    });
}

#[cfg(test)]
mod tests;
