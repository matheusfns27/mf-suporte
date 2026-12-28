// MF Suporte (fork MFSolution): dados que só o painel (suporte.mfsolution.tech) usa, acrescentados ao sysinfo.
use serde_json::{json, Value};

/// Acrescenta a release (todas as versões do fork se anunciam como "1.5.5") e a rede local.
///
/// Só o necessário (LGPD): a rede serve a "Ligar computador remotamente" (r16) e vai sem o endereço do roteador, só
/// com um resumo curto dele (ver mf_ligar). O aviso ao usuário sai na política de privacidade antes de publicar a r16.
pub fn completar_sysinfo(info: &mut Value) {
    info["mf_release"] = json!(crate::common::MF_RELEASE);
    if let Some(rede) = crate::mf_ligar::rede() {
        info["mf_rede"] = rede;
    }
}
