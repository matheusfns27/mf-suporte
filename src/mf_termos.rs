// MF Suporte (fork MFSolution): aceite dos Termos de Uso (r15). Contrato: POST /api/termos no painel.
//
// - Aberto sem instalar: nada sai deste computador antes do aceite (`trava`): nem registro, nem painel, nem conexões.
// - Instalado: o serviço nunca espera o aceite, para um computador sem ninguém na frente não ficar inacessível ao
//   atualizar. A tela pede quando alguém abrir a janela; até lá o painel mostra "Pendente".
use crate::common::{MF_API_SERVER, MF_RELEASE};
use hbb_common::{
    bail,
    config::{Config, LocalConfig},
    log, ResultType,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Versão dos termos publicados no site. Só mudança importante sobe este número (e pede o aceite de novo). O painel
/// recusa versão maior que a dele: subir o painel antes do programa.
pub const MF_TERMOS_VERSAO: u32 = 1;
/// Onde o aceite fica: nas opções do serviço (é o que vai ao painel) e, na conta do usuário, também no LocalConfig,
/// que a cópia das opções do serviço não sobrescreve.
pub const MF_OPTION_TERMOS: &str = "mf-termos";
const MAX_IDENTIFICACAO: usize = 120;
const MAX_TEXTO: usize = 2_048;
const ESPERA_INICIAL: Duration = Duration::from_secs(5 * 60);
const ESPERA_MAXIMA: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Aceite {
    versao: u32,
    forma: String,
    #[serde(default)]
    identificacao: String,
    aceito_em: i64,
}

impl Aceite {
    fn ler(texto: &str) -> Option<Self> {
        if texto.len() > MAX_TEXTO {
            return None;
        }
        let mut aceite: Self = serde_json::from_str(texto).ok()?;
        if aceite.versao == 0
            || aceite.aceito_em <= 0
            || !matches!(aceite.forma.as_str(), "instalacao" | "abertura" | "existente")
        {
            return None;
        }
        aceite.identificacao = limpar(&aceite.identificacao);
        Some(aceite)
    }

    fn vale(&self) -> bool {
        self.versao >= MF_TERMOS_VERSAO
    }

    fn texto(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// Uma linha, sem caracteres de controle e com até 120 caracteres.
fn limpar(texto: &str) -> String {
    let texto: String = texto
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let texto = texto.split_whitespace().collect::<Vec<_>>().join(" ");
    texto.chars().take(MAX_IDENTIFICACAO).collect::<String>().trim_end().to_owned()
}

fn agora() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

fn valido(texto: &str) -> bool {
    Aceite::ler(texto).map_or(false, |a| a.vale())
}

fn local() -> Option<String> {
    let texto = LocalConfig::get_option(MF_OPTION_TERMOS);
    valido(&texto).then_some(texto)
}

/// Na conta do usuário. A cópia nas opções é a que o instalador leva para o serviço novo, e só existe sem o programa
/// instalado: gravar as opções deixa o arquivo do usuário mais novo que o do serviço, e reinstalar por cima trocaria
/// as opções do serviço (proxy, lista de IPs) pelas dessa conta. Já instalado, `pendente` entrega ao serviço.
fn guardar_local(texto: &str) {
    LocalConfig::set_option(MF_OPTION_TERMOS.to_owned(), texto.to_owned());
    if !crate::platform::is_installed() {
        Config::set_option(MF_OPTION_TERMOS.to_owned(), texto.to_owned());
    }
}

/// O aceite deste processo: no serviço, só nas opções; na janela sem instalar, também na conta do usuário.
fn para_enviar() -> Option<(String, Aceite)> {
    [
        Config::get_option(MF_OPTION_TERMOS),
        LocalConfig::get_option(MF_OPTION_TERMOS),
    ]
    .into_iter()
    .filter_map(|texto| Aceite::ler(&texto).map(|aceite| (texto, aceite)))
    .max_by_key(|(_, aceite)| aceite.versao)
}

/// Lido do disco: na memória o aceite existiria mesmo sem ter sido gravado.
fn gravado() -> bool {
    valido(&LocalConfig::get_option_from_file(MF_OPTION_TERMOS))
}

/// O aceite basta para a janela principal abrir? Sem instalar, só gravado: é o que `trava` confere. Instalado, uma
/// conta do Windows que não consegue gravar a configuração não pode ficar sem a janela.
fn basta(sem_instalar: bool, gravado: bool) -> bool {
    !sem_instalar || gravado
}

/// Logo depois de instalar, o serviço já consta como rodando mas ainda não responde: insiste por 2 minutos.
fn entregar_depois(texto: String) {
    std::thread::spawn(move || {
        for _ in 0..12 {
            std::thread::sleep(Duration::from_secs(10));
            if crate::ipc::mf_termos(Some(texto.clone())).is_ok() {
                return;
            }
        }
        log::warn!("MF Suporte: aceite não entregue ao serviço; fica para a próxima abertura");
    });
}

lazy_static::lazy_static! {
    static ref SEM_INSTALAR: bool =
        !crate::is_server() && !crate::platform::is_cur_exe_the_installed();
    static ref ENVIO: Mutex<Envio> = Default::default();
}

/// Aberto sem instalar e ainda sem aceite: não registrar, não enviar e não aceitar conexões.
pub fn trava() -> bool {
    static LIBERADO: AtomicBool = AtomicBool::new(false);
    if LIBERADO.load(Ordering::Relaxed) {
        return false;
    }
    if *SEM_INSTALAR && !gravado() {
        return true;
    }
    LIBERADO.store(true, Ordering::Relaxed);
    false
}

/// Segura a thread que ligaria o servidor desta janela até a pessoa aceitar. "Não aceito" encerra o processo.
pub fn esperar_aceite() {
    while trava() {
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// A tela precisa pedir o aceite? Devolve a forma ("abertura" ou "existente") ou vazio. Pergunta ao serviço: bloqueia.
pub fn pendente() -> String {
    let local = local();
    if crate::platform::is_self_service_running() {
        match crate::ipc::mf_termos(None) {
            Ok(do_servico) if valido(&do_servico) => {
                // Outra pessoa já aceitou neste computador.
                if local.is_none() {
                    guardar_local(&do_servico);
                }
                let gravado = gravado();
                if !gravado {
                    log::error!("MF Suporte: não foi possível guardar nesta conta o aceite dos termos");
                }
                if basta(*SEM_INSTALAR, gravado) {
                    return String::new();
                }
                return forma_ao_abrir().to_owned();
            }
            Ok(_) => {
                // Aceito com o serviço parado, ou na instalação: entrega agora.
                if let Some(texto) = &local {
                    if let Err(err) = crate::ipc::mf_termos(Some(texto.clone())) {
                        log::warn!("MF Suporte: aceite não entregue ao serviço: {err}");
                        entregar_depois(texto.clone());
                    }
                }
            }
            Err(err) => {
                log::warn!("MF Suporte: o serviço não informou o aceite: {err}");
                if let Some(texto) = local.clone().filter(|_| !*SEM_INSTALAR) {
                    entregar_depois(texto);
                }
            }
        }
    }
    if local.is_some() && basta(*SEM_INSTALAR, gravado()) {
        String::new()
    } else {
        forma_ao_abrir().to_owned()
    }
}

fn forma_ao_abrir() -> &'static str {
    if *SEM_INSTALAR {
        "abertura"
    } else {
        "existente"
    }
}

/// Aceite dado na tela: `{"instalacao": bool, "identificacao": "..."}`. Sem instalar, `true` só se ficou guardado.
/// Já instalado, a falha ao gravar vai para o log e a janela abre: o aceite segue para o serviço e, se ele também
/// não guardar, é pedido de novo na próxima abertura.
pub fn aceitar(pedido: &str) -> bool {
    let pedido: Value = serde_json::from_str(pedido).unwrap_or_default();
    let aceite = Aceite {
        versao: MF_TERMOS_VERSAO,
        forma: if pedido["instalacao"].as_bool() == Some(true) {
            "instalacao"
        } else {
            forma_ao_abrir()
        }
        .to_owned(),
        identificacao: limpar(pedido["identificacao"].as_str().unwrap_or_default()),
        aceito_em: agora(),
    };
    let texto = aceite.texto();
    guardar_local(&texto);
    let gravado = gravado();
    if !gravado {
        log::error!("MF Suporte: não foi possível guardar nesta conta o aceite dos termos");
    }
    if !basta(*SEM_INSTALAR, gravado) {
        guardar_local("");
        return false;
    }
    if crate::platform::is_self_service_running() {
        // Se falhar também depois, `pendente` entrega na próxima abertura.
        if let Err(err) = crate::ipc::mf_termos(Some(texto.clone())) {
            log::warn!("MF Suporte: aceite não entregue ao serviço: {err}");
            entregar_depois(texto);
        }
    }
    true
}

/// Lado do serviço: guarda o aceite recebido da tela, sem trocar um que já vale, e devolve o que ficou.
pub fn receber(texto: Option<String>) -> String {
    let atual = Config::get_option(MF_OPTION_TERMOS);
    let Some(novo) = texto.as_deref().and_then(Aceite::ler) else {
        return atual;
    };
    if !substitui(&atual, &novo) {
        return atual;
    }
    Config::set_option(MF_OPTION_TERMOS.to_owned(), novo.texto());
    log::info!("MF Suporte: termos versão {} aceitos ({})", novo.versao, novo.forma);
    Config::get_option(MF_OPTION_TERMOS)
}

fn substitui(atual: &str, novo: &Aceite) -> bool {
    Aceite::ler(atual).map_or(true, |a| novo.versao > a.versao)
}

#[derive(Default)]
struct Envio {
    /// ID e aceite a que o resto se refere: se mudarem, começa de novo.
    chave: String,
    ocupado: bool,
    terminado: bool,
    falhas: u32,
    proxima: Option<Instant>,
}

fn espera(falhas: u32) -> Duration {
    ESPERA_INICIAL
        .saturating_mul(1u32 << falhas.saturating_sub(1).min(10))
        .min(ESPERA_MAXIMA)
}

fn corpo(id: &str, uuid: &str, aceite: &Aceite, enviado_em: i64) -> Value {
    json!({
        "id": id,
        "uuid": uuid,
        "mf_release": MF_RELEASE,
        "versao": aceite.versao,
        "forma": aceite.forma,
        "identificacao": aceite.identificacao,
        "aceito_em": aceite.aceito_em,
        "enviado_em": enviado_em,
    })
}

/// Chamado a cada volta do contato com o painel, depois de o cadastro (`sysinfo`) ter sido aceito. Envia uma vez por
/// início do programa: o painel ignora repetição e repõe o aceite se o `uuid` do computador tiver mudado.
pub fn enviar_se_preciso(id: &str) {
    let Some((texto, aceite)) = para_enviar() else {
        return;
    };
    {
        let mut envio = ENVIO.lock().unwrap();
        if envio.ocupado {
            return;
        }
        let chave = format!("{id} {texto}");
        if envio.chave != chave {
            *envio = Envio {
                chave,
                ..Default::default()
            };
        }
        if envio.terminado || envio.proxima.map_or(false, |p| Instant::now() < p) {
            return;
        }
        envio.ocupado = true;
    }
    let id = id.to_owned();
    // Em outra thread: o cliente HTTP daqui é bloqueante e o laço do painel é assíncrono.
    let thread = std::thread::Builder::new()
        .name("mf-termos".to_owned())
        .spawn(move || {
            let resultado = postar(&id, &aceite);
            let mut envio = ENVIO.lock().unwrap();
            envio.ocupado = false;
            match resultado {
                // 400: o painel não entende este aceite; insistir não adianta.
                Ok(status) if status == 200 || status == 400 => {
                    envio.terminado = true;
                    log::info!("MF Suporte: aceite dos termos enviado, resposta {status}");
                }
                outro => {
                    envio.falhas += 1;
                    envio.proxima = Some(Instant::now() + espera(envio.falhas));
                    log::debug!("MF Suporte: aceite dos termos não enviado: {outro:?}");
                }
            }
        });
    if let Err(err) = thread {
        let mut envio = ENVIO.lock().unwrap();
        envio.ocupado = false;
        envio.proxima = Some(Instant::now() + ESPERA_INICIAL);
        log::warn!("MF Suporte: a thread do aceite não iniciou: {err}");
    }
}

/// Só HTTPS com certificado válido, como o diagnóstico.
fn postar(id: &str, aceite: &Aceite) -> ResultType<u16> {
    let client = crate::hbbs_http::create_http_client_with_url_strict(MF_API_SERVER)?;
    if crate::common::mf_access_off() {
        bail!("acesso desligado");
    }
    let uuid = crate::encode64(hbb_common::get_uuid());
    let resposta = client
        .post(format!("{MF_API_SERVER}/api/termos"))
        .header("Content-Type", "application/json")
        .timeout(Duration::from_secs(20))
        .body(corpo(id, &uuid, aceite, agora()).to_string())
        .send()?;
    Ok(resposta.status().as_u16())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aceite(versao: u32) -> Aceite {
        Aceite {
            versao,
            forma: "instalacao".to_owned(),
            identificacao: "Maria, Padaria X".to_owned(),
            aceito_em: 1_798_059_446,
        }
    }

    #[test]
    fn pedido_dos_termos_identico_ao_contrato() {
        assert_eq!(
            corpo("123456789", "dXVpZA==", &aceite(1), 1_798_059_500),
            json!({
                "id": "123456789", "uuid": "dXVpZA==", "mf_release": MF_RELEASE, "versao": 1,
                "forma": "instalacao", "identificacao": "Maria, Padaria X",
                "aceito_em": 1_798_059_446, "enviado_em": 1_798_059_500,
            })
        );
    }

    #[test]
    fn aceite_vai_e_volta_e_recusa_lixo() {
        let a = aceite(MF_TERMOS_VERSAO);
        assert_eq!(Aceite::ler(&a.texto()), Some(a.clone()));
        assert!(valido(&a.texto()));
        for ruim in [
            "",
            "Y",
            "{}",
            r#"{"versao":0,"forma":"instalacao","aceito_em":1}"#,
            r#"{"versao":1,"forma":"outra","aceito_em":1}"#,
            r#"{"versao":1,"forma":"abertura","aceito_em":0}"#,
        ] {
            assert!(Aceite::ler(ruim).is_none(), "{ruim}");
        }
        assert!(Aceite::ler(&" ".repeat(MAX_TEXTO + 1)).is_none());
    }

    #[test]
    fn versao_antiga_nao_vale_e_so_a_mais_nova_substitui() {
        assert!(!Aceite { versao: MF_TERMOS_VERSAO - 1, ..aceite(1) }.vale());
        assert!(substitui("", &aceite(1)));
        assert!(substitui("lixo", &aceite(1)));
        assert!(!substitui(&aceite(1).texto(), &aceite(1)));
        assert!(!substitui(&aceite(2).texto(), &aceite(1)));
        assert!(substitui(&aceite(1).texto(), &aceite(2)));
    }

    #[test]
    fn sem_instalar_so_segue_com_o_aceite_gravado() {
        assert!(!basta(true, false));
        assert!(basta(true, true));
        // Instalado, a falha ao gravar não segura a janela.
        assert!(basta(false, false));
        assert!(basta(false, true));
    }

    #[test]
    fn identificacao_em_uma_linha_e_curta() {
        assert_eq!(limpar("  Maria\r\n\tPadaria\u{0} X  "), "Maria Padaria X");
        assert_eq!(limpar(&"ã".repeat(300)).chars().count(), MAX_IDENTIFICACAO);
        assert_eq!(limpar(" \n "), "");
    }

    #[test]
    fn espera_cresce_e_tem_teto() {
        assert_eq!(espera(1), ESPERA_INICIAL);
        assert_eq!(espera(2), ESPERA_INICIAL * 2);
        assert_eq!(espera(50), ESPERA_MAXIMA);
    }
}
