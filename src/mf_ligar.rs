// MF Suporte (fork MFSolution): "Ligar computador remotamente" (r16). Ver ferramentas/LEIA-ME-ligar.md.
//
// - Rede local (`mf_rede`, no sysinfo): o que o painel precisa para achar outro computador na mesma rede. O endereço
//   do roteador não sai daqui, só um resumo curto dele.
// - Pedido (`mf_ligar`, na resposta do heartbeat): este computador manda o sinal (Wake-on-LAN) para o MAC recebido e
//   confirma no próximo heartbeat (`mf_ligar_feito`). Nada do pedido vira comando, caminho, texto de tela ou de log.
use default_net::{
    interface::{get_local_ipaddr, InterfaceType},
    ip::Ipv4Net,
    Interface,
};
use hbb_common::log;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    net::{IpAddr, Ipv4Addr},
    sync::Mutex,
    time::{Duration, Instant},
};

type Mac = [u8; 6];

const MAC_ZERADO: Mac = [0; 6];
const MAC_BROADCAST: Mac = [0xff; 6];

/// De quanto em quanto tempo a rede é conferida.
const INTERVALO_REDE: Duration = Duration::from_secs(5 * 60);
/// Sem rede (o Windows acabou de ligar, por exemplo) ou sem resposta do roteador, confere antes.
const INTERVALO_SEM_REDE: Duration = Duration::from_secs(30);
/// Depois de tantas consultas seguidas assim, deixa de insistir: volta ao intervalo normal, com o que houver.
const MAX_INSISTENCIAS: u32 = 5;
/// Quanto o primeiro cadastro espera pela rede: o painel apaga a que tinha quando o cadastro chega sem ela.
const ESPERA_PRIMEIRA: Duration = Duration::from_secs(20);

const MAX_ITENS: usize = 2;
const MAX_GUARDADOS: usize = 20;
const MAX_VALIDADE_S: i64 = 120;
/// No máximo tantos pedidos atendidos em qualquer intervalo deste tamanho.
const MAX_ENVIOS: usize = 6;
const JANELA_ENVIOS: Duration = Duration::from_secs(60);
const REPETICOES: u32 = 3;
const PAUSA_REPETICAO: Duration = Duration::from_millis(300);

lazy_static::lazy_static! {
    static ref COLETA: Mutex<Coleta> = Default::default();
    static ref FILA: Mutex<Fila> = Default::default();
}

// ── Rede local ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
struct Rede {
    tipo: &'static str,
    ip: Ipv4Addr,
    prefixo: u8,
    mac: Option<Mac>,
    roteador: Option<Mac>,
}

impl Rede {
    fn json(&self) -> Value {
        let mut rede = json!({
            "tipo": self.tipo,
            "ip": self.ip.to_string(),
            "prefixo": self.prefixo,
        });
        if let Some(mac) = conhecido(self.mac) {
            rede["mac"] = json!(formatar_mac(&mac));
        }
        if let Some(mac) = conhecido(self.roteador) {
            rede["roteador"] = json!(resumo_roteador(&mac));
        }
        rede
    }
}

/// O MAC vem zerado quando a placa não tem um ou quando o roteador não respondeu.
fn conhecido(mac: Option<Mac>) -> Option<Mac> {
    mac.filter(|m| *m != MAC_ZERADO)
}

fn formatar_mac(mac: &Mac) -> String {
    mac.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Só 32 bits: serve para comparar dois computadores da mesma empresa, não para descobrir o endereço.
fn resumo_roteador(mac: &Mac) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"mfsuporte-roteador-v1:");
    hasher.update(formatar_mac(mac).as_bytes());
    let resumo = hasher.finalize();
    resumo[..4].iter().map(|b| format!("{b:02x}")).collect()
}

fn tipo_da_placa(tipo: InterfaceType) -> &'static str {
    match tipo {
        InterfaceType::Ethernet
        | InterfaceType::GigabitEthernet
        | InterfaceType::FastEthernetT
        | InterfaceType::FastEthernetFx => "cabo",
        InterfaceType::Wireless80211 => "wifi",
        _ => "outro",
    }
}

/// A primeira placa de cabo com IPv4 e roteador.
fn placa_reserva(placas: Vec<Interface>) -> Option<Interface> {
    placas.into_iter().find(|p| {
        tipo_da_placa(p.if_type) == "cabo" && !p.ipv4.is_empty() && p.gateway.is_some()
    })
}

/// O IPv4 que sai para a internet, se for desta placa; senão, o primeiro dela.
fn escolher_ipv4(enderecos: &[Ipv4Net], local: Option<IpAddr>) -> Option<Ipv4Net> {
    enderecos
        .iter()
        .find(|e| local == Some(IpAddr::V4(e.addr)))
        .or_else(|| enderecos.first())
        .copied()
}

/// Placa que sai para a internet. Quando ela não é reconhecida (VPN de tipo desconhecido), a de cabo que estiver
/// ligada. None sem rede ou só com IPv6. Bloqueia: no Windows consulta o roteador por ARP.
fn coletar() -> Option<Rede> {
    let placa = match default_net::get_default_interface() {
        Ok(placa) => placa,
        Err(_) => placa_reserva(
            default_net::get_interfaces()
                .into_iter()
                .filter(|p| p.is_up())
                .collect(),
        )?,
    };
    let endereco = escolher_ipv4(&placa.ipv4, get_local_ipaddr())?;
    Some(Rede {
        tipo: tipo_da_placa(placa.if_type),
        ip: endereco.addr,
        prefixo: endereco.prefix_len,
        mac: placa.mac_addr.as_ref().map(|m| m.octets()),
        roteador: placa.gateway.as_ref().map(|g| g.mac_addr.octets()),
    })
}

/// A única diferença é o roteador, que não respondeu desta vez?
fn so_perdeu_roteador(antes: &Value, agora: &Value) -> bool {
    if antes.get("roteador").is_none() {
        return false;
    }
    let mut sem_roteador = antes.clone();
    if let Some(campos) = sem_roteador.as_object_mut() {
        campos.remove("roteador");
    }
    sem_roteador == *agora
}

#[derive(Default)]
struct Coleta {
    rede: Option<Value>,
    /// Consultas seguidas sem rede nenhuma.
    falhas: u32,
    /// Consultas seguidas, na mesma rede, sem resposta do roteador.
    sem_roteador: u32,
    /// Início da primeira consulta.
    inicio: Option<Instant>,
    proxima: Option<Instant>,
    ocupada: bool,
    terminou: bool,
    mudou: bool,
}

impl Coleta {
    fn guardar(&mut self, rede: Option<Value>, agora: Instant) {
        self.ocupada = false;
        self.terminou = true;
        self.falhas = if rede.is_none() {
            self.falhas.saturating_add(1)
        } else {
            0
        };
        let perdeu = match (&self.rede, &rede) {
            (Some(antes), Some(nova)) => so_perdeu_roteador(antes, nova),
            _ => false,
        };
        self.sem_roteador = match &rede {
            Some(nova) if nova.get("roteador").is_none() => {
                if perdeu || self.rede == rede {
                    self.sem_roteador.saturating_add(1)
                } else {
                    1
                }
            }
            _ => 0,
        };
        // Um ARP sem resposta não apaga o roteador do painel: fica o valor anterior.
        let manter = perdeu && self.sem_roteador < MAX_INSISTENCIAS;
        let insistir = (1..MAX_INSISTENCIAS).contains(&self.sem_roteador)
            || (1..MAX_INSISTENCIAS).contains(&self.falhas);
        self.proxima = Some(
            agora
                + if insistir {
                    INTERVALO_SEM_REDE
                } else {
                    INTERVALO_REDE
                },
        );
        if !manter && self.rede != rede {
            self.rede = rede;
            self.mudou = true;
        }
    }

    fn pronta(&self, agora: Instant) -> bool {
        self.terminou
            || self.inicio.map_or(false, |inicio| {
                agora.saturating_duration_since(inicio) >= ESPERA_PRIMEIRA
            })
    }
}

/// Chamado a cada volta do contato com o painel. Consulta a rede em outra thread quando chega a hora e devolve `true`
/// uma vez a cada mudança: o cadastro precisa ser reenviado.
pub fn rede_mudou() -> bool {
    let mut coleta = COLETA.lock().unwrap();
    let agora = Instant::now();
    if !coleta.ocupada && coleta.proxima.map_or(true, |p| agora >= p) {
        coleta.ocupada = true;
        if coleta.inicio.is_none() {
            coleta.inicio = Some(agora);
        }
        let thread = std::thread::Builder::new()
            .name("mf-rede".to_owned())
            .spawn(|| {
                let rede = coletar().map(|r| r.json());
                COLETA.lock().unwrap().guardar(rede, Instant::now());
            });
        if let Err(err) = thread {
            coleta.ocupada = false;
            coleta.proxima = Some(agora + INTERVALO_SEM_REDE);
            log::warn!("MF Suporte: a thread da rede local não iniciou: {err}");
        }
    }
    std::mem::take(&mut coleta.mudou)
}

/// A primeira consulta já terminou, ou demorou demais e o cadastro segue sem ela.
pub fn rede_pronta() -> bool {
    COLETA.lock().unwrap().pronta(Instant::now())
}

pub fn rede() -> Option<Value> {
    COLETA.lock().unwrap().rede.clone()
}

// ── Pedidos de ligar ────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pedido {
    pid: i64,
    mac: Mac,
}

/// Só o formato exato do contrato: minúsculas, dois-pontos, nem zerado nem broadcast.
fn ler_mac(texto: &str) -> Option<Mac> {
    if texto.len() != 17 {
        return None;
    }
    let mut mac = MAC_ZERADO;
    let mut partes = 0;
    for (i, parte) in texto.split(':').enumerate() {
        if i >= mac.len()
            || parte.len() != 2
            || !parte.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        mac[i] = u8::from_str_radix(parte, 16).ok()?;
        partes += 1;
    }
    (partes == mac.len() && mac != MAC_ZERADO && mac != MAC_BROADCAST).then_some(mac)
}

fn ler_pedido(item: &Value) -> Option<Pedido> {
    let pid = item["pid"].as_i64().filter(|pid| *pid > 0)?;
    item["validade_s"]
        .as_i64()
        .filter(|s| (1..=MAX_VALIDADE_S).contains(s))?;
    let mac = ler_mac(item["mac"].as_str()?)?;
    Some(Pedido { pid, mac })
}

/// Itens válidos entre os dois primeiros; o resto é ignorado.
fn ler_pedidos(resposta: &Value) -> Vec<Pedido> {
    resposta
        .as_array()
        .map(|itens| itens.iter().take(MAX_ITENS).filter_map(ler_pedido).collect())
        .unwrap_or_default()
}

#[derive(Default)]
struct Fila {
    atendidos: VecDeque<i64>,
    /// Enviados e ainda não confirmados ao painel.
    feitos: VecDeque<i64>,
    /// Quando foi cada envio da janela atual.
    envios: VecDeque<Instant>,
}

fn guardar_pid(lista: &mut VecDeque<i64>, pid: i64) {
    lista.push_back(pid);
    while lista.len() > MAX_GUARDADOS {
        lista.pop_front();
    }
}

impl Fila {
    /// Os pedidos a atender agora. O que passa do limite volta no próximo heartbeat, se ainda valer.
    fn decidir(&mut self, pedidos: &[Pedido], agora: Instant) -> Vec<Pedido> {
        self.envios
            .retain(|e| agora.saturating_duration_since(*e) < JANELA_ENVIOS);
        let mut atender = Vec::new();
        for pedido in pedidos {
            if self.envios.len() >= MAX_ENVIOS {
                break;
            }
            if self.atendidos.contains(&pedido.pid) {
                continue;
            }
            guardar_pid(&mut self.atendidos, pedido.pid);
            self.envios.push_back(agora);
            atender.push(*pedido);
        }
        atender
    }

    /// O que não saiu por nenhuma placa não é confirmado e pode ser tentado de novo.
    fn terminou(&mut self, pid: i64, saiu: bool) {
        if saiu {
            guardar_pid(&mut self.feitos, pid);
        } else {
            self.atendidos.retain(|p| *p != pid);
        }
    }

    fn confirmar(&mut self, entregues: &[i64]) {
        self.feitos.retain(|pid| !entregues.contains(pid));
    }
}

/// Pedidos atendidos que ainda não foram confirmados ao painel (até 20).
pub fn feitos() -> Vec<i64> {
    FILA.lock().unwrap().feitos.iter().copied().collect()
}

/// O painel recebeu o heartbeat com estes números.
pub fn confirmar(entregues: &[i64]) {
    if !entregues.is_empty() {
        FILA.lock().unwrap().confirmar(entregues);
    }
}

/// `mf_ligar` da resposta do heartbeat.
pub fn receber(resposta: &Value) {
    if crate::common::mf_access_off() {
        return;
    }
    let pedidos = ler_pedidos(resposta);
    let atender = FILA.lock().unwrap().decidir(&pedidos, Instant::now());
    if atender.is_empty() {
        return;
    }
    let da_thread = atender.clone();
    let thread = std::thread::Builder::new()
        .name("mf-ligar".to_owned())
        .spawn(move || {
            let placas = default_net::get_interfaces();
            for pedido in da_thread {
                let saiu = enviar(pedido.mac, &placas);
                if saiu {
                    log::info!("MF Suporte: sinal de ligar enviado (pedido {})", pedido.pid);
                } else {
                    log::warn!("MF Suporte: sinal de ligar não enviado (pedido {})", pedido.pid);
                }
                FILA.lock().unwrap().terminou(pedido.pid, saiu);
            }
        });
    if let Err(err) = thread {
        let mut fila = FILA.lock().unwrap();
        for pedido in &atender {
            fila.terminou(pedido.pid, false);
        }
        log::warn!("MF Suporte: a thread do sinal de ligar não iniciou: {err}");
    }
}

/// O mesmo caminho do `lan::send_wol`: por todas as placas com IPv4. `true` se saiu por pelo menos uma. A interna
/// (127.0.0.1) fica de fora: aceitaria o envio sem o sinal chegar à rede.
fn enviar(mac: Mac, placas: &[Interface]) -> bool {
    let mut saiu = false;
    for vez in 0..REPETICOES {
        if vez > 0 {
            std::thread::sleep(PAUSA_REPETICAO);
        }
        if crate::common::mf_access_off() {
            break;
        }
        for placa in placas {
            for ipv4 in &placa.ipv4 {
                if ipv4.addr.is_loopback() {
                    continue;
                }
                match wol::send_wol(wol::MacAddr(mac), None, Some(IpAddr::V4(ipv4.addr))) {
                    Ok(()) => saiu = true,
                    Err(err) => log::debug!("MF Suporte: sinal de ligar por uma placa: {err}"),
                }
            }
        }
    }
    saiu
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: Mac = [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff];

    fn rede_exemplo() -> Rede {
        Rede {
            tipo: "cabo",
            ip: Ipv4Addr::new(192, 168, 1, 23),
            prefixo: 24,
            mac: Some(MAC),
            roteador: Some(MAC),
        }
    }

    fn pedido(pid: i64) -> Pedido {
        Pedido { pid, mac: MAC }
    }

    #[test]
    fn rede_identica_ao_contrato() {
        // Resumo calculado fora daqui: SHA-256 de "mfsuporte-roteador-v1:aa:bb:cc:dd:ee:ff".
        assert_eq!(
            rede_exemplo().json(),
            json!({
                "tipo": "cabo", "ip": "192.168.1.23", "prefixo": 24,
                "mac": "aa:bb:cc:dd:ee:ff", "roteador": "a50d4b2d",
            })
        );
    }

    #[test]
    fn sem_mac_ou_sem_roteador_o_campo_nao_vai() {
        for nada in [None, Some(MAC_ZERADO)] {
            let rede = Rede {
                mac: nada,
                roteador: nada,
                ..rede_exemplo()
            };
            assert_eq!(
                rede.json(),
                json!({ "tipo": "cabo", "ip": "192.168.1.23", "prefixo": 24 })
            );
        }
    }

    #[test]
    fn tipo_da_placa_cabo_wifi_ou_outro() {
        assert_eq!(tipo_da_placa(InterfaceType::Ethernet), "cabo");
        assert_eq!(tipo_da_placa(InterfaceType::GigabitEthernet), "cabo");
        assert_eq!(tipo_da_placa(InterfaceType::Wireless80211), "wifi");
        assert_eq!(tipo_da_placa(InterfaceType::Tunnel), "outro");
        assert_eq!(tipo_da_placa(InterfaceType::Unknown), "outro");
    }

    #[test]
    fn rede_so_avisa_quando_muda() {
        let agora = Instant::now();
        let mut c = Coleta {
            inicio: Some(agora),
            ..Default::default()
        };
        assert!(!c.pronta(agora));
        assert!(c.pronta(agora + ESPERA_PRIMEIRA));
        c.guardar(Some(rede_exemplo().json()), agora);
        assert!(c.pronta(agora));
        assert!(std::mem::take(&mut c.mudou));
        assert_eq!(c.proxima, Some(agora + INTERVALO_REDE));
        c.guardar(Some(rede_exemplo().json()), agora);
        assert!(!c.mudou);
        c.guardar(None, agora);
        assert!(c.mudou);
        assert_eq!(c.proxima, Some(agora + INTERVALO_SEM_REDE));
    }

    #[test]
    fn placa_reserva_e_a_primeira_de_cabo_com_ipv4_e_roteador() {
        let placa = |index: u32, tipo: InterfaceType, com_ip: bool, com_roteador: bool| {
            let mut p = Interface::dummy();
            p.index = index;
            p.if_type = tipo;
            if com_ip {
                p.ipv4 = vec![Ipv4Net::new(Ipv4Addr::new(192, 168, 1, 23), 24)];
            }
            if com_roteador {
                p.gateway = Some(default_net::Gateway::new());
            }
            p
        };
        let placas = vec![
            placa(1, InterfaceType::Wireless80211, true, true),
            placa(2, InterfaceType::Tunnel, true, true),
            placa(3, InterfaceType::Ethernet, false, true),
            placa(4, InterfaceType::Ethernet, true, false),
            placa(5, InterfaceType::GigabitEthernet, true, true),
            placa(6, InterfaceType::Ethernet, true, true),
        ];
        assert_eq!(placa_reserva(placas).map(|p| p.index), Some(5));
        assert!(placa_reserva(vec![]).is_none());
    }

    #[test]
    fn ipv4_que_sai_para_a_internet_ou_o_primeiro() {
        let a = Ipv4Addr::new(10, 0, 0, 5);
        let b = Ipv4Addr::new(192, 168, 1, 23);
        let enderecos = [Ipv4Net::new(a, 8), Ipv4Net::new(b, 24)];
        let escolhido = |local| escolher_ipv4(&enderecos, local).map(|e| (e.addr, e.prefix_len));
        assert_eq!(escolhido(Some(IpAddr::V4(b))), Some((b, 24)));
        assert_eq!(
            escolhido(Some(IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)))),
            Some((a, 8))
        );
        assert_eq!(escolhido(None), Some((a, 8)));
        assert!(escolher_ipv4(&[], None).is_none());
    }

    #[test]
    fn roteador_sem_resposta_so_vale_na_quinta_vez() {
        let agora = Instant::now();
        let com = rede_exemplo().json();
        let sem = Rede {
            roteador: None,
            ..rede_exemplo()
        }
        .json();
        let mut c = Coleta::default();
        c.guardar(Some(com.clone()), agora);
        c.mudou = false;
        // O roteador respondeu no meio: a conta recomeça.
        for vezes in [2, MAX_INSISTENCIAS - 1] {
            for _ in 0..vezes {
                c.guardar(Some(sem.clone()), agora);
                assert_eq!(c.rede, Some(com.clone()));
                assert!(!c.mudou);
                assert_eq!(c.proxima, Some(agora + INTERVALO_SEM_REDE));
            }
            c.guardar(Some(com.clone()), agora);
            assert!(!c.mudou);
            assert_eq!(c.proxima, Some(agora + INTERVALO_REDE));
        }
        for _ in 0..MAX_INSISTENCIAS {
            assert!(!c.mudou);
            c.guardar(Some(sem.clone()), agora);
        }
        assert!(c.mudou);
        assert_eq!(c.rede, Some(sem));
        assert_eq!(c.proxima, Some(agora + INTERVALO_REDE));
        // Outro IP também sem roteador é outra rede: vale na hora.
        c.guardar(Some(com), agora);
        c.mudou = false;
        let outra = Rede {
            ip: Ipv4Addr::new(192, 168, 2, 7),
            roteador: None,
            ..rede_exemplo()
        }
        .json();
        c.guardar(Some(outra.clone()), agora);
        assert!(c.mudou);
        assert_eq!(c.rede, Some(outra));
        assert_eq!(c.proxima, Some(agora + INTERVALO_SEM_REDE));
    }

    #[test]
    fn roteador_sem_resposta_na_primeira_consulta_insiste_ate_a_quinta() {
        let agora = Instant::now();
        let com = rede_exemplo().json();
        let sem = Rede {
            roteador: None,
            ..rede_exemplo()
        }
        .json();
        let mut c = Coleta::default();
        // Ao iniciar e quando a rede volta (`None` no meio): o valor sem roteador vale, mas confere logo.
        for _ in 0..2 {
            for vez in 1..=MAX_INSISTENCIAS + 1 {
                c.guardar(Some(sem.clone()), agora);
                assert_eq!(c.rede, Some(sem.clone()));
                assert_eq!(std::mem::take(&mut c.mudou), vez == 1);
                let intervalo = if vez < MAX_INSISTENCIAS {
                    INTERVALO_SEM_REDE
                } else {
                    INTERVALO_REDE
                };
                assert_eq!(c.proxima, Some(agora + intervalo), "{vez}");
            }
            c.guardar(None, agora);
            c.mudou = false;
        }
        c.guardar(Some(sem), agora);
        c.mudou = false;
        // O roteador respondeu: o cadastro é reenviado com ele.
        c.guardar(Some(com.clone()), agora);
        assert!(c.mudou);
        assert_eq!(c.rede, Some(com));
        assert_eq!(c.proxima, Some(agora + INTERVALO_REDE));
    }

    #[test]
    fn sem_rede_insiste_a_cada_30_s_e_depois_a_cada_5_min() {
        let agora = Instant::now();
        let mut c = Coleta::default();
        for _ in 1..MAX_INSISTENCIAS {
            c.guardar(None, agora);
            assert_eq!(c.proxima, Some(agora + INTERVALO_SEM_REDE));
        }
        for _ in 0..2 {
            c.guardar(None, agora);
            assert_eq!(c.proxima, Some(agora + INTERVALO_REDE));
        }
        // Coletou: uma falha nova volta a insistir.
        c.guardar(Some(rede_exemplo().json()), agora);
        c.guardar(None, agora);
        assert_eq!(c.proxima, Some(agora + INTERVALO_SEM_REDE));
    }

    #[test]
    fn mac_so_no_formato_do_contrato() {
        assert_eq!(ler_mac("aa:bb:cc:dd:ee:ff"), Some(MAC));
        assert_eq!(formatar_mac(&MAC), "aa:bb:cc:dd:ee:ff");
        for ruim in [
            "",
            "AA:BB:CC:DD:EE:FF",
            "aa-bb-cc-dd-ee-ff",
            "aa:bb:cc:dd:ee",
            "aa:bb:cc:dd:ee:ff:00",
            "aa:bb:cc:dd:ee:fg",
            "aa:bb:cc:dd:ee:+f",
            "aa:bb:cc:dd:eeeff",
            "a:abb:cc:dd:ee:ff",
            "aa:bb:cc:dd:ee:f ",
            "aa:bb:cc:dd:ee:é",
            "00:00:00:00:00:00",
            "ff:ff:ff:ff:ff:ff",
        ] {
            assert_eq!(ler_mac(ruim), None, "{ruim}");
        }
    }

    #[test]
    fn pedido_fora_do_contrato_e_ignorado() {
        let mac = "aa:bb:cc:dd:ee:ff";
        for validade in [1, 45, 120] {
            assert_eq!(
                ler_pedidos(&json!([{ "pid": 12, "mac": mac, "validade_s": validade }])),
                vec![pedido(12)]
            );
        }
        for ruim in [
            json!({ "pid": 0, "mac": mac, "validade_s": 45 }),
            json!({ "pid": -1, "mac": mac, "validade_s": 45 }),
            json!({ "pid": 1.5, "mac": mac, "validade_s": 45 }),
            json!({ "pid": "12", "mac": mac, "validade_s": 45 }),
            json!({ "pid": 12, "mac": mac, "validade_s": 0 }),
            json!({ "pid": 12, "mac": mac, "validade_s": 121 }),
            json!({ "pid": 12, "mac": mac }),
            json!({ "pid": 12, "mac": 5, "validade_s": 45 }),
            json!({ "pid": 12, "validade_s": 45 }),
            json!("texto"),
            json!(null),
        ] {
            assert!(ler_pedidos(&json!([ruim.clone()])).is_empty(), "{ruim}");
        }
        for ruim in [json!(null), json!("x"), json!({ "pid": 12 }), json!([])] {
            assert!(ler_pedidos(&ruim).is_empty(), "{ruim}");
        }
    }

    #[test]
    fn so_os_dois_primeiros_itens_da_resposta() {
        let itens: Vec<Value> = (1..=5)
            .map(|pid| json!({ "pid": pid, "mac": "aa:bb:cc:dd:ee:ff", "validade_s": 60 }))
            .collect();
        assert_eq!(ler_pedidos(&json!(itens)), vec![pedido(1), pedido(2)]);
    }

    #[test]
    fn no_maximo_6_envios_a_cada_60_s_e_sem_repetir() {
        let inicio = Instant::now();
        let s = |segundos: u64| inicio + Duration::from_secs(segundos);
        let mut fila = Fila::default();
        for (pid, segundos) in (1i64..=6).zip([0u64, 10, 20, 30, 40, 50]) {
            assert_eq!(
                fila.decidir(&[pedido(pid)], s(segundos)),
                vec![pedido(pid)]
            );
            fila.terminou(pid, true);
        }
        // A janela desliza: só o primeiro envio saiu dela aos 60 s, e cabe um.
        assert!(fila.decidir(&[pedido(7), pedido(8)], s(59)).is_empty());
        assert_eq!(
            fila.decidir(&[pedido(7), pedido(8)], s(60)),
            vec![pedido(7)]
        );
        fila.terminou(7, true);
        // Já atendido não repete nem com a janela livre.
        assert_eq!(
            fila.decidir(&[pedido(7), pedido(8)], s(300)),
            vec![pedido(8)]
        );
    }

    #[test]
    fn dois_itens_da_mesma_resposta_saem_na_mesma_rodada() {
        let agora = Instant::now();
        let mut fila = Fila::default();
        let pedidos = [pedido(1), pedido(2)];
        assert_eq!(fila.decidir(&pedidos, agora), pedidos.to_vec());
        // Ainda saindo: a repetição do painel não manda de novo.
        assert!(fila.decidir(&pedidos, agora).is_empty());
        fila.terminou(1, true);
        fila.terminou(2, true);
        assert_eq!(fila.feitos, [1i64, 2]);
        // O mesmo número duas vezes na resposta sai uma vez só.
        assert_eq!(
            fila.decidir(&[pedido(3), pedido(3)], agora),
            vec![pedido(3)]
        );
    }

    #[test]
    fn o_setimo_no_mesmo_minuto_fica_para_depois() {
        let agora = Instant::now();
        let mut fila = Fila::default();
        for pid in [1, 3, 5] {
            let pedidos = [pedido(pid), pedido(pid + 1)];
            assert_eq!(fila.decidir(&pedidos, agora), pedidos.to_vec());
        }
        assert!(fila.decidir(&[pedido(7)], agora).is_empty());
        // Não conta como atendido: sai quando o painel repetir com a janela livre.
        assert_eq!(
            fila.decidir(&[pedido(7)], agora + JANELA_ENVIOS),
            vec![pedido(7)]
        );
    }

    #[test]
    fn so_confirma_o_que_saiu_e_tenta_de_novo_o_que_falhou() {
        let agora = Instant::now();
        let mut fila = Fila::default();
        assert_eq!(fila.decidir(&[pedido(7)], agora), vec![pedido(7)]);
        assert!(fila.feitos.is_empty());
        fila.terminou(7, false);
        assert!(fila.feitos.is_empty());
        assert_eq!(fila.decidir(&[pedido(7)], agora), vec![pedido(7)]);
        fila.terminou(7, true);
        assert_eq!(fila.feitos, [7i64]);
        fila.confirmar(&[8]);
        assert_eq!(fila.feitos, [7i64]);
        fila.confirmar(&[7]);
        assert!(fila.feitos.is_empty());
    }

    #[test]
    fn guarda_so_os_ultimos_20() {
        let mut fila = Fila::default();
        let mut agora = Instant::now();
        for pid in 1..=25 {
            assert_eq!(fila.decidir(&[pedido(pid)], agora), vec![pedido(pid)]);
            fila.terminou(pid, true);
            agora += JANELA_ENVIOS;
        }
        assert_eq!(fila.atendidos.len(), MAX_GUARDADOS);
        assert_eq!(fila.feitos.len(), MAX_GUARDADOS);
        assert_eq!(fila.feitos.front(), Some(&6));
    }
}
