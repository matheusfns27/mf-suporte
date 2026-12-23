// MF Suporte (fork MFSolution): dados que só o painel (suporte.mfsolution.tech) usa, acrescentados ao sysinfo.
use serde_json::{json, Value};

use default_net::interface::InterfaceType;

/// Rede local da placa que sai para a internet. Serve para o painel saber quais computadores estão
/// na mesma rede (futuro "Ligar computador"). None quando não há rede ou só há IPv6.
///
/// Bloqueia: no Windows consulta o roteador por ARP. Chamar fora da thread do contato de rotina.
fn rede_local() -> Option<Value> {
    let placa = default_net::get_default_interface().ok()?;
    let endereco = placa.ipv4.first()?;
    let tipo = match placa.if_type {
        InterfaceType::Ethernet
        | InterfaceType::GigabitEthernet
        | InterfaceType::FastEthernetT
        | InterfaceType::FastEthernetFx => "cabo",
        InterfaceType::Wireless80211 => "wifi",
        _ => "outro",
    };
    let mut rede = json!({
        "tipo": tipo,
        "ip": endereco.addr.to_string(),
        "prefixo": endereco.prefix_len,
    });
    if let Some(mac) = placa.mac_addr.as_ref() {
        rede["mac"] = json!(mac.address());
    }
    if let Some(roteador) = placa.gateway.as_ref() {
        rede["gateway_ip"] = json!(roteador.ip_addr.to_string());
        rede["gateway_mac"] = json!(roteador.mac_addr.address());
    }
    Some(rede)
}

/// Acrescenta a release (todas as versões do fork se anunciam como "1.5.5") e a rede local.
pub async fn completar_sysinfo(info: &mut Value) {
    info["mf_release"] = json!(crate::common::MF_RELEASE);
    match hbb_common::tokio::task::spawn_blocking(rede_local).await {
        Ok(Some(rede)) => info["mf_rede"] = rede,
        Ok(None) => {}
        Err(err) => hbb_common::log::warn!("MF Suporte: dados da rede local: {err}"),
    }
}
