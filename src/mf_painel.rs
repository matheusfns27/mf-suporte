// MF Suporte (fork MFSolution): dados que só o painel (suporte.mfsolution.tech) usa, acrescentados ao sysinfo.
use serde_json::{json, Value};

/// Acrescenta a release: todas as versões do fork se anunciam como "1.5.5".
///
/// Só o necessário (LGPD): a rede local e os endereços MAC, que servem ao futuro "Ligar computador", só passam a
/// ser enviados na versão que usar esses dados, com o aviso ao usuário já publicado.
pub fn completar_sysinfo(info: &mut Value) {
    info["mf_release"] = json!(crate::common::MF_RELEASE);
}
