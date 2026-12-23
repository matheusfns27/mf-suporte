// MF Suporte (r14): conta os erros do programa e manda a contagem ao painel (suporte.mfsolution.tech).
//
// Privacidade (LGPD): daqui só saem um código de uma lista fechada, um "detalhe" que é ponto do código
// (`src/server.rs:10`) ou número de erro (`os:5`), contagem e horas. Nunca o texto do erro, nome de arquivo do
// usuário, usuário do Windows, nome do PC ou endereço. Com o acesso desligado nada é enviado, e a versão portátil
// não coleta nem envia.
//
// Quem faz o quê (cada processo tem a sua memória; só o dono grava o arquivo de estado):
// - `--server` (SYSTEM): dono de `estado.json` e do envio.
// - `--service` (SYSTEM, mesma pasta): deixa arquivos `entrega-*.json`, que o `--server` recolhe.
// - janela, bandeja e `--cm` (conta do usuário, outra pasta): entregam ao `--server` por IPC
//   (`Data::MfDiagnostico`); sem serviço, guardam em `entrega-*.json` na própria pasta e tentam depois.
// - janela, com o serviço parado ou removido: envia sozinha só esse aviso (`janela.json`), 1 vez por dia no máximo.
//
// Regras deste módulo: nunca entrar em pânico (no build publicado, pânico encerra o processo), nunca segurar uma
// trava durante rede ou IPC, nunca contar os erros da própria thread de envio.
use crate::{
    common::{MF_API_SERVER, MF_LOG_JA_CONTADO, MF_RELEASE},
    updater::{FalhaAtualizacao, TipoFalha, UpdateOutcome},
};
use hbb_common::{
    anyhow, bail,
    config::{self, Config},
    log, ResultType,
};
use serde_derive::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    fs::File,
    io::{Read, Write},
    panic::Location,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard, Once, OnceLock,
    },
    time::{Duration, Instant},
};

pub const SERVICO_PARADO: &str = "servico_parado";
pub const SERVICO_REMOVIDO: &str = "servico_removido";
pub const SERVICO_CAIU: &str = "servico_caiu";
pub const ATUALIZACAO_BAIXAR: &str = "atualizacao_baixar";
pub const ATUALIZACAO_ASSINATURA: &str = "atualizacao_assinatura";
pub const ATUALIZACAO_HASH: &str = "atualizacao_hash";
pub const ATUALIZACAO_INSTALADOR: &str = "atualizacao_instalador";
pub const ATUALIZACAO_ADIADA: &str = "atualizacao_adiada";
pub const CONEXAO_SERVIDOR: &str = "conexao_servidor";
pub const SESSAO_CAPTURA: &str = "sessao_captura";
pub const SESSAO_VIDEO: &str = "sessao_video";
pub const SESSAO_JANELA_CONEXOES: &str = "sessao_janela_conexoes";
pub const TRAVAMENTO: &str = "travamento";
pub const ERRO_CODIGO: &str = "erro_codigo";

/// Só decide o que sai primeiro e o que é descartado quando enche; quem classifica de verdade é o painel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Gravidade {
    Info,
    Aviso,
    Grave,
}

const CODIGOS: [(&str, Gravidade); 14] = [
    (SERVICO_PARADO, Gravidade::Grave),
    (SERVICO_REMOVIDO, Gravidade::Grave),
    (SERVICO_CAIU, Gravidade::Aviso),
    (ATUALIZACAO_BAIXAR, Gravidade::Aviso),
    (ATUALIZACAO_ASSINATURA, Gravidade::Grave),
    (ATUALIZACAO_HASH, Gravidade::Grave),
    (ATUALIZACAO_INSTALADOR, Gravidade::Grave),
    (ATUALIZACAO_ADIADA, Gravidade::Aviso),
    (CONEXAO_SERVIDOR, Gravidade::Aviso),
    (SESSAO_CAPTURA, Gravidade::Aviso),
    (SESSAO_VIDEO, Gravidade::Aviso),
    (SESSAO_JANELA_CONEXOES, Gravidade::Aviso),
    (TRAVAMENTO, Gravidade::Grave),
    (ERRO_CODIGO, Gravidade::Info),
];

const MAX_REGISTROS: usize = 200;
const MAX_IDADE: i64 = 14 * 24 * 3600;
const MAX_LOTE: usize = 50;
const MAX_QUANTIDADE: u32 = 1_000_000;
const MAX_DETALHE: usize = 120;
/// Pontos do código distintos que um processo conta em `erro_codigo`.
const MAX_PONTOS: usize = 100;
/// Maior arquivo deste módulo que vale a pena ler (200 registros ocupam bem menos).
const MAX_ARQUIVO: u64 = 1024 * 1024;
const MAX_RESPOSTA: u64 = 64 * 1024;

const PASSO: Duration = Duration::from_secs(30);
const INTERVALO_NORMAL: i64 = 6 * 3600;
/// Atraso aleatório do envio normal, para os computadores não chegarem todos juntos.
const MAX_SORTEIO: i64 = 600;
/// Intervalo mínimo entre envios por causa de código grave (um laço de falhas não vira laço de envios).
const INTERVALO_GRAVE: i64 = 300;
const PRIMEIRA_ESPERA: i64 = 600;
const LIMITE_FORA_DO_AR: i64 = 600;
const LIMITE_SERVICO: i64 = 180;
/// Um passo mais longo que isto é computador suspenso, não falha.
const PASSO_SUSPENSO: i64 = 300;
const UM_DIA: i64 = 24 * 3600;
/// Tempo que o instalador tem para trocar a versão antes de contar como falha.
const ESPERA_INSTALADOR: i64 = 600;
const FALHAS_BAIXAR: u32 = 3;
const TEMPO_LIMITE_HTTP: Duration = Duration::from_secs(30);

/// Um erro, já somado aos iguais. `congelado` = já foi enviado e a resposta não chegou: não muda mais, e uma
/// ocorrência nova abre outro registro.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Evento {
    eid: String,
    codigo: String,
    detalhe: String,
    release: u32,
    quantidade: u32,
    primeira: i64,
    ultima: i64,
    #[serde(default)]
    congelado: bool,
}

impl Evento {
    fn novo(codigo: &str, detalhe: &str, quantidade: u32, primeira: i64, ultima: i64) -> Self {
        Self {
            eid: uuid::Uuid::new_v4().to_string(),
            codigo: codigo.to_owned(),
            detalhe: detalhe.to_owned(),
            release: MF_RELEASE,
            quantidade: quantidade.clamp(1, MAX_QUANTIDADE),
            primeira: primeira.min(ultima),
            ultima,
            congelado: false,
        }
    }

    /// Conferido em tudo que vem de arquivo ou de outro processo.
    fn valido(&self) -> bool {
        // Só o formato com hífens: o painel não confirma os outros, e o lote ficaria preso até vencer.
        uuid::Uuid::parse_str(&self.eid).map_or(false, |u| u.to_string() == self.eid.to_lowercase())
            && CODIGOS.iter().any(|(c, _)| *c == self.codigo)
            && detalhe_valido(&self.detalhe)
            // Sem o ponto do código, um erro_codigo não diz nada.
            && !(self.codigo == ERRO_CODIGO && self.detalhe.is_empty())
            && self.release > 0
            && (1..=MAX_QUANTIDADE).contains(&self.quantidade)
            && self.primeira > 0
            && self.ultima >= self.primeira
    }

    fn gravidade(&self) -> Gravidade {
        CODIGOS
            .iter()
            .find(|(c, _)| *c == self.codigo)
            .map_or(Gravidade::Info, |(_, g)| *g)
    }
}

/// Soma ao registro igual que ainda pode mudar, ou guarda como novo.
fn juntar(lista: &mut Vec<Evento>, novo: Evento) {
    let igual = lista.iter_mut().find(|e| {
        !e.congelado
            && e.codigo == novo.codigo
            && e.detalhe == novo.detalhe
            && e.release == novo.release
    });
    match igual {
        Some(e) => {
            e.quantidade = e
                .quantidade
                .saturating_add(novo.quantidade)
                .min(MAX_QUANTIDADE);
            e.primeira = e.primeira.min(novo.primeira);
            e.ultima = e.ultima.max(novo.ultima);
        }
        None => lista.push(novo),
    }
}

/// Aplica os limites: 14 dias e 200 registros (sai o menos grave e, entre iguais, o mais antigo).
fn aparar(lista: &mut Vec<Evento>, agora: i64) {
    lista.retain(|e| agora.saturating_sub(e.ultima) <= MAX_IDADE);
    while lista.len() > MAX_REGISTROS {
        let sai = lista
            .iter()
            .enumerate()
            .min_by_key(|(_, e)| (e.gravidade(), e.ultima))
            .map(|(i, _)| i);
        match sai {
            Some(i) => {
                lista.remove(i);
            }
            None => break,
        }
    }
}

// ── Detalhe: ponto do código ou número de erro ──────────────────────────────────────────────

/// A mesma regra do painel, que descarta em silêncio o que fugir dela: vazio, número de erro
/// (`^(os|http|exit):-?\d{1,10}$`) ou ponto do código deste repositório
/// (`^(src|libs)/([A-Za-z0-9_-]+/)*[A-Za-z0-9_-]+\.rs:\d{1,6}$`), com até 120 caracteres.
fn detalhe_valido(detalhe: &str) -> bool {
    if detalhe.is_empty() {
        return true;
    }
    if detalhe.len() > MAX_DETALHE {
        return false;
    }
    let digitos = |n: &str, maximo: usize| {
        !n.is_empty() && n.len() <= maximo && n.bytes().all(|b| b.is_ascii_digit())
    };
    let Some((antes, numero)) = detalhe.rsplit_once(':') else {
        return false;
    };
    if matches!(antes, "os" | "http" | "exit") {
        return digitos(numero.strip_prefix('-').unwrap_or(numero), 10);
    }
    let Some(caminho) = antes.strip_suffix(".rs") else {
        return false;
    };
    let Some((raiz, resto)) = caminho.split_once('/') else {
        return false;
    };
    digitos(numero, 6)
        && matches!(raiz, "src" | "libs")
        && resto.split('/').all(|parte| {
            !parte.is_empty()
                && parte
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
}

/// Ponto do código a partir do caminho que o compilador grava. Neste repositório ele é relativo (`src\...`,
/// `libs\...`); caminho absoluto ou de biblioteca externa não passa na regra e é descartado.
fn ponto(arquivo: &str, linha: u32) -> Option<String> {
    let detalhe = format!("{}:{}", arquivo.replace('\\', "/"), linha);
    (!arquivo.is_empty() && detalhe_valido(&detalhe)).then_some(detalhe)
}

/// Número do erro do Windows, se houver um na cadeia (nunca o texto).
fn numero_do_erro(erro: &anyhow::Error) -> Option<String> {
    erro.chain().find_map(|causa| {
        causa
            .downcast_ref::<std::io::Error>()
            .and_then(|e| e.raw_os_error())
            .map(|n| format!("os:{n}"))
    })
}

// ── Coleta (chamada de qualquer thread) ─────────────────────────────────────────────────────

/// Papel deste processo; sem papel (linha de comando, instalador, portátil) não há coleta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Papel {
    Servidor,
    Servico,
    Janela,
    /// Bandeja, janela de conexões e janelas abertas já conectando.
    Auxiliar,
}

#[derive(Debug, Default, Clone, Copy)]
struct Contagem {
    quantidade: u32,
    primeira: i64,
    ultima: i64,
}

static ATIVO: AtomicBool = AtomicBool::new(false);
static PAPEL: OnceLock<Papel> = OnceLock::new();
/// Eventos ainda só na memória. A trava dura uma busca numa lista curta.
static PENDENTES: Mutex<Vec<Evento>> = Mutex::new(Vec::new());
static ESTADO: Mutex<Option<Estado>> = Mutex::new(None);

lazy_static::lazy_static! {
    static ref PONTOS: Mutex<HashMap<(&'static str, u32), Contagem>> = Default::default();
}

thread_local! {
    /// Ligado na thread deste módulo: um erro do próprio envio não vira erro para enviar.
    static CALADO: Cell<bool> = Cell::new(false);
}

fn travar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn agora() -> i64 {
    hbb_common::get_time() / 1000
}

/// Conta uma ocorrência. Barato e sem disco: pode ser chamado de dentro de uma sessão.
pub fn registrar(codigo: &'static str, detalhe: &str) {
    registrar_desde(codigo, detalhe, agora());
}

fn registrar_desde(codigo: &'static str, detalhe: &str, primeira: i64) {
    if !ATIVO.load(Ordering::Relaxed) {
        return;
    }
    let detalhe = if detalhe_valido(detalhe) { detalhe } else { "" };
    let agora = agora();
    let mut pendentes = travar(&PENDENTES);
    juntar(
        &mut pendentes,
        Evento::novo(codigo, detalhe, 1, primeira, agora),
    );
    aparar(&mut pendentes, agora);
}

/// Como `registrar`, com o número do erro do Windows ou, sem ele, o ponto do código que chamou.
#[track_caller]
pub fn registrar_erro(codigo: &'static str, erro: &anyhow::Error) {
    registrar_no_ponto(codigo, numero_do_erro(erro), Location::caller());
}

/// O mesmo para erro de entrada e saída.
#[track_caller]
pub fn registrar_erro_io(codigo: &'static str, erro: &std::io::Error) {
    let numero = erro.raw_os_error().map(|n| format!("os:{n}"));
    registrar_no_ponto(codigo, numero, Location::caller());
}

fn registrar_no_ponto(codigo: &'static str, numero: Option<String>, local: &Location) {
    let detalhe = numero
        .or_else(|| ponto(local.file(), local.line()))
        .unwrap_or_default();
    registrar(codigo, &detalhe);
}

/// Uma linha ERROR do log. Só o ponto do código é guardado; o texto nem é lido.
fn contar_linha(record: &log::Record) {
    if !ATIVO.load(Ordering::Relaxed)
        || record.target() == MF_LOG_JA_CONTADO
        || CALADO.try_with(|c| c.get()).unwrap_or(false)
    {
        return;
    }
    let (Some(arquivo), Some(linha)) = (record.file_static(), record.line()) else {
        return;
    };
    let agora = agora();
    let mut pontos = travar(&PONTOS);
    // Fora do repositório (biblioteca externa) não é contado, nem ocupa lugar no teto.
    if !pontos.contains_key(&(arquivo, linha))
        && (pontos.len() >= MAX_PONTOS || ponto(arquivo, linha).is_none())
    {
        return;
    }
    let c = pontos.entry((arquivo, linha)).or_default();
    if c.quantidade == 0 {
        c.primeira = agora;
    }
    c.quantidade = c.quantidade.saturating_add(1).min(MAX_QUANTIDADE);
    c.ultima = agora;
}

/// Esvazia a memória. As chaves dos pontos ficam: o teto de pontos distintos vale para a vida do processo.
fn tirar_pendentes() -> Vec<Evento> {
    let mut lista = std::mem::take(&mut *travar(&PENDENTES));
    let contagens: Vec<_> = travar(&PONTOS)
        .iter_mut()
        .filter(|(_, c)| c.quantidade > 0)
        .map(|(k, c)| (*k, std::mem::take(c)))
        .collect();
    for ((arquivo, linha), c) in contagens {
        if let Some(detalhe) = ponto(arquivo, linha) {
            juntar(
                &mut lista,
                Evento::novo(ERRO_CODIGO, &detalhe, c.quantidade, c.primeira, c.ultima),
            );
        }
    }
    lista
}

/// O `--service` viu o processo `--server` terminar sem ter pedido, e vai iniciar outro.
pub fn servico_terminou(codigo_de_saida: u32) {
    if saida_inesperada(codigo_de_saida) {
        registrar(SERVICO_CAIU, &format!("exit:{codigo_de_saida}"));
    }
}

fn saida_inesperada(codigo: u32) -> bool {
    !matches!(
        codigo,
        // 0 = normal; 0xFFFFFFFF = exit(-1), a resposta ao pedido de fechar (ipc::Data::Close).
        0 | u32::MAX
        // Fim de sessão ou desligamento do Windows: DBG_TERMINATE_PROCESS, STATUS_CONTROL_C_EXIT e
        // STATUS_DLL_INIT_FAILED_LOGOFF.
        | 0x4001_0004 | 0xC000_013A | 0xC000_026B
    )
}

/// A ponte com a janela de conexões terminou com erro. O fim normal de uma conexão também passa por aqui.
#[track_caller]
pub fn janela_de_conexoes_falhou(erro: &anyhow::Error) {
    // "expected" = a conexão acabou; "channel closed" = acabou enquanto a janela ainda mandava algo.
    if !matches!(erro.to_string().as_str(), "expected" | "channel closed") {
        registrar_erro(SESSAO_JANELA_CONEXOES, erro);
    }
}

// ── Atualização (só no `--server`) ──────────────────────────────────────────────────────────

/// Fim de uma checagem de atualização, automática ou pedida pela tela.
pub(crate) fn atualizacao_terminou(resultado: &ResultType<UpdateOutcome>) {
    if PAPEL.get() != Some(&Papel::Servidor) {
        return;
    }
    let erro = match resultado {
        Ok(UpdateOutcome::SkippedActiveConns) => return atualizacao_adiada(),
        Ok(_) => {
            com_estado(|e| {
                let mudou = e.falhas_baixar != 0 || e.adiada_desde != 0;
                e.falhas_baixar = 0;
                e.adiada_desde = 0;
                ((), mudou)
            });
            return;
        }
        Err(erro) => erro,
    };
    // A checagem foi feita (e falhou): não está mais adiada.
    com_estado(|e| ((), std::mem::take(&mut e.adiada_desde) != 0));
    let falha = erro.downcast_ref::<FalhaAtualizacao>();
    let numero = numero_do_erro(falha.map_or(erro, |f| &f.erro)).unwrap_or_default();
    match falha.map(|f| f.tipo) {
        Some(TipoFalha::Assinatura) => registrar(ATUALIZACAO_ASSINATURA, ""),
        Some(TipoFalha::Hash) => registrar(ATUALIZACAO_HASH, ""),
        Some(TipoFalha::Instalador) => registrar(ATUALIZACAO_INSTALADOR, &numero),
        Some(TipoFalha::Http(status)) => falhou_baixar(&format!("http:{status}")),
        None => falhou_baixar(&numero),
    }
}

/// Uma falha isolada é comum (rede ainda fora depois de ligar): só conta da terceira seguida em diante.
fn falhou_baixar(detalhe: &str) {
    let seguidas = com_estado(|e| {
        e.falhas_baixar = e.falhas_baixar.saturating_add(1);
        (e.falhas_baixar, true)
    });
    if seguidas.unwrap_or(0) >= FALHAS_BAIXAR {
        registrar(ATUALIZACAO_BAIXAR, detalhe);
    }
}

/// A checagem ficou para depois porque há sessão remota aberta.
pub(crate) fn atualizacao_adiada() {
    if PAPEL.get() != Some(&Papel::Servidor) {
        return;
    }
    let passou = com_estado(|e| {
        let antes = e.adiada_desde;
        let passou = e.marcar_adiada(agora());
        (passou, e.adiada_desde != antes)
    });
    if passou == Some(true) {
        registrar(ATUALIZACAO_ADIADA, "");
    }
}

/// Gravado ANTES de lançar: o instalador encerra este processo. Quem confere é o próximo `--server`.
pub(crate) fn instalador_vai_iniciar(alvo: u32) {
    if PAPEL.get() == Some(&Papel::Servidor) {
        com_estado(|e| {
            e.instalador = Some(Lancamento {
                alvo,
                quando: agora(),
            });
            ((), true)
        });
    }
}

/// O instalador nem chegou a iniciar: a falha já é contada por `atualizacao_terminou`.
pub(crate) fn instalador_nao_iniciou() {
    if PAPEL.get() == Some(&Papel::Servidor) {
        com_estado(|e| {
            e.instalador = None;
            ((), true)
        });
    }
}

// ── Estado em arquivo ───────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Lancamento {
    alvo: u32,
    quando: i64,
}

/// Horas em segundos Unix; 0 = não há.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Estado {
    eventos: Vec<Evento>,
    proximo_normal: i64,
    ultimo_envio: i64,
    nao_antes_de: i64,
    falhas: u32,
    falhas_baixar: u32,
    adiada_desde: i64,
    instalador: Option<Lancamento>,
    ultimo_aviso_servico: i64,
}

impl Estado {
    /// Nunca falha: o que não der para aproveitar é ignorado.
    fn de_texto(texto: &[u8]) -> Self {
        let Ok(mut valor) = serde_json::from_slice::<Value>(texto) else {
            return Self::default();
        };
        let eventos = valor
            .as_object_mut()
            .and_then(|o| o.remove("eventos"))
            .map(eventos_validos)
            .unwrap_or_default();
        let mut estado: Self = serde_json::from_value(valor).unwrap_or_default();
        estado.eventos = eventos;
        estado
    }

    fn receber(&mut self, novos: Vec<Evento>, agora: i64) {
        for novo in novos {
            juntar(&mut self.eventos, novo);
        }
        aparar(&mut self.eventos, agora);
    }

    /// Está na hora de enviar? `sorteio` (0 a MAX_SORTEIO) é o atraso do envio normal.
    fn deve_enviar(&mut self, agora: i64, sorteio: i64) -> bool {
        if self.eventos.is_empty() {
            return false;
        }
        // Espera maior que a máxima = o relógio do PC voltou: não vale.
        if self.nao_antes_de > agora + INTERVALO_NORMAL + MAX_SORTEIO {
            self.nao_antes_de = 0;
        }
        if agora < self.nao_antes_de {
            return false;
        }
        let ha_grave = self
            .eventos
            .iter()
            .any(|e| e.gravidade() == Gravidade::Grave);
        if ha_grave && (agora - self.ultimo_envio).abs() >= INTERVALO_GRAVE {
            return true;
        }
        if self.proximo_normal == 0
            || self.proximo_normal > agora + INTERVALO_NORMAL + MAX_SORTEIO
        {
            let base = if self.ultimo_envio > agora {
                agora
            } else {
                agora.max(self.ultimo_envio + INTERVALO_NORMAL)
            };
            self.proximo_normal = base + sorteio;
        }
        agora >= self.proximo_normal
    }

    /// Escolhe até 50 (graves primeiro, depois os que já foram e não tiveram resposta, depois os mais antigos) e
    /// congela. Devolve o lote e os `eid` congelados só agora.
    fn preparar_lote(&mut self) -> (Vec<Evento>, HashSet<String>) {
        self.eventos
            .sort_by_key(|e| (std::cmp::Reverse(e.gravidade()), !e.congelado, e.primeira));
        let mut novos = HashSet::new();
        let mut lote = Vec::new();
        for e in self.eventos.iter_mut().take(MAX_LOTE) {
            if !e.congelado {
                e.congelado = true;
                novos.insert(e.eid.clone());
            }
            lote.push(e.clone());
        }
        (lote, novos)
    }

    /// Apaga só o que o painel confirmou. Lote incompleto espera como numa falha.
    fn confirmar(
        &mut self,
        lote: &[Evento],
        recebidos: &HashSet<String>,
        agora: i64,
        sorteio: i64,
    ) {
        self.eventos
            .retain(|e| !(e.congelado && recebidos.contains(&e.eid)));
        if lote.iter().all(|e| recebidos.contains(&e.eid)) {
            self.falhas = 0;
            self.nao_antes_de = 0;
            self.ultimo_envio = agora;
            // Sobrou do lote de 50: o resto vai em seguida, não em 6 h.
            self.proximo_normal = if self.eventos.is_empty() { 0 } else { agora + 60 };
        } else {
            self.falhou(agora, sorteio);
        }
    }

    /// O painel respondeu que não gravou: os que foram pela primeira vez podem voltar a somar. Os que já tinham ido
    /// antes continuam congelados, porque aquele envio pode ter sido gravado sem a resposta chegar.
    fn descongelar(&mut self, novos: &HashSet<String>) {
        for e in self.eventos.iter_mut().filter(|e| novos.contains(&e.eid)) {
            e.congelado = false;
        }
    }

    /// Espera 10, 20, 40... minutos, até 6 h.
    fn falhou(&mut self, agora: i64, sorteio: i64) {
        let espera = (PRIMEIRA_ESPERA << self.falhas.min(10)).min(INTERVALO_NORMAL);
        self.falhas = self.falhas.saturating_add(1);
        self.nao_antes_de = agora + espera + sorteio / 10;
    }

    /// `true` se a atualização está adiada há mais de 24 h; a contagem recomeça, para avisar 1 vez por dia.
    fn marcar_adiada(&mut self, agora: i64) -> bool {
        if self.adiada_desde == 0 || self.adiada_desde > agora {
            self.adiada_desde = agora;
            return false;
        }
        let passou = agora - self.adiada_desde > UM_DIA;
        if passou {
            self.adiada_desde = agora;
        }
        passou
    }

    /// `Some(true)` = o instalador falhou; `Some(false)` = a versão nova está no ar; `None` = nada a concluir.
    fn conferir_instalador(&mut self, agora: i64, release: u32) -> Option<bool> {
        let lancado = self.instalador?;
        if release >= lancado.alvo {
            self.instalador = None;
            return Some(false);
        }
        if (0..ESPERA_INSTALADOR).contains(&(agora - lancado.quando)) {
            return None;
        }
        self.instalador = None;
        Some(true)
    }

    /// Um aviso de serviço por dia, qualquer que seja o código.
    fn pode_avisar_servico(&mut self, agora: i64) -> bool {
        if (agora - self.ultimo_aviso_servico).abs() < UM_DIA {
            return false;
        }
        self.ultimo_aviso_servico = agora;
        true
    }
}

fn eventos_validos(valor: Value) -> Vec<Evento> {
    let Value::Array(itens) = valor else {
        return Vec::new();
    };
    itens
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Evento>(v).ok())
        .filter(|e| e.valido())
        .take(MAX_REGISTROS)
        .collect()
}

fn pasta() -> PathBuf {
    Config::path("mf-diagnostico")
}

fn ler(arquivo: &Path) -> Vec<u8> {
    let mut texto = Vec::new();
    if let Ok(f) = File::open(arquivo) {
        f.take(MAX_ARQUIVO).read_to_end(&mut texto).ok();
    }
    texto
}

/// Grava ao lado e troca de uma vez: uma queda de energia deixa o arquivo antigo ou o novo, nunca metade.
fn gravar(arquivo: &Path, texto: &[u8]) -> std::io::Result<()> {
    if let Some(pasta) = arquivo.parent() {
        std::fs::create_dir_all(pasta)?;
    }
    let provisorio = arquivo.with_extension(format!("{}.tmp", std::process::id()));
    let gravado = File::create(&provisorio)
        .and_then(|mut f| f.write_all(texto).and_then(|_| f.sync_all()))
        .and_then(|_| std::fs::rename(&provisorio, arquivo));
    if gravado.is_err() {
        std::fs::remove_file(&provisorio).ok();
    }
    gravado
}

/// Usa o estado deste processo (lido do arquivo na primeira vez). `f` devolve o resultado e se algo mudou.
fn com_estado<R>(f: impl FnOnce(&mut Estado) -> (R, bool)) -> Option<R> {
    let nome = match PAPEL.get()? {
        Papel::Servidor => "estado.json",
        Papel::Janela => "janela.json",
        Papel::Servico | Papel::Auxiliar => return None,
    };
    let arquivo = pasta().join(nome);
    let mut guarda = travar(&ESTADO);
    let estado = guarda.get_or_insert_with(|| Estado::de_texto(&ler(&arquivo)));
    let (resultado, mudou) = f(estado);
    if mudou {
        // Sem gravar, o estado continua valendo na memória.
        let gravado = serde_json::to_vec(estado)
            .map_err(std::io::Error::from)
            .and_then(|texto| gravar(&arquivo, &texto));
        if let Err(err) = gravado {
            log::debug!("MF Suporte: diagnóstico não gravado: {err}");
        }
    }
    Some(resultado)
}

// ── Entregas entre processos e travamentos ──────────────────────────────────────────────────

fn gravar_entrega(pasta: &Path, eventos: &[Evento]) -> bool {
    let nome = format!("entrega-{}.json", uuid::Uuid::new_v4());
    serde_json::to_vec(eventos)
        .ok()
        .map_or(false, |texto| gravar(&pasta.join(nome), &texto).is_ok())
}

/// Recolhe as entregas e os travamentos da pasta. As entregas são tomadas por troca de nome (dois processos nunca
/// contam a mesma) e devolvidas na lista para apagar depois de guardadas.
fn recolher(pasta: &Path, agora: i64) -> (Vec<Evento>, Vec<PathBuf>) {
    const VALIDADE: i64 = 3600;
    let mut eventos = Vec::new();
    let mut tomadas = Vec::new();
    let Ok(itens) = std::fs::read_dir(pasta) else {
        return (eventos, tomadas);
    };
    // Lista fechada antes de mexer: as trocas de nome abaixo não podem aparecer nesta mesma volta.
    let itens: Vec<_> = itens.flatten().take(500).collect();
    for item in itens {
        let nome = item.file_name().to_string_lossy().into_owned();
        let arquivo = item.path();
        if nome.starts_with("entrega-") && nome.ends_with(".json") {
            let tomada = pasta.join(format!("pego-{agora}-{nome}"));
            if std::fs::rename(&arquivo, &tomada).is_ok() {
                let lidos = serde_json::from_slice::<Value>(&ler(&tomada))
                    .map(eventos_validos)
                    .unwrap_or_default();
                eventos.extend(lidos.into_iter().map(|e| Evento {
                    congelado: false,
                    ..e
                }));
                tomadas.push(tomada);
            }
        } else if let Some(resto) = nome.strip_prefix("pego-") {
            // Quem tomou caiu antes de guardar: volta para a fila.
            if let Some((quando, original)) = resto.split_once('-') {
                let idade = agora - quando.parse::<i64>().unwrap_or(0);
                if idade.abs() > VALIDADE {
                    std::fs::rename(&arquivo, pasta.join(original)).ok();
                }
            }
        } else if nome.starts_with("panico-") {
            // Enquanto o processo dono vive, o Windows recusa apagar (ver abrir_arquivo_de_panico).
            let texto = ler(&arquivo);
            if std::fs::remove_file(&arquivo).is_ok() {
                eventos.extend(ler_panicos(&String::from_utf8_lossy(&texto)));
            }
        } else if nome.ends_with(".tmp") {
            let velho = item
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map_or(false, |idade| idade.as_secs() > VALIDADE as u64);
            if velho {
                std::fs::remove_file(&arquivo).ok();
            }
        }
    }
    (eventos, tomadas)
}

fn apagar(arquivos: &[PathBuf]) {
    for arquivo in arquivos {
        std::fs::remove_file(arquivo).ok();
    }
}

/// Linhas "hora release linha arquivo" gravadas pelo gancho de pânico.
fn ler_panicos(texto: &str) -> Vec<Evento> {
    texto
        .lines()
        .take(10)
        .filter_map(|l| {
            let mut partes = l.splitn(4, ' ');
            let quando = partes.next()?.parse::<i64>().ok()?;
            let release = partes.next()?.parse::<u32>().ok()?;
            let linha = partes.next()?.parse::<u32>().ok()?;
            let detalhe = ponto(partes.next()?, linha).unwrap_or_default();
            let mut e = Evento::novo(TRAVAMENTO, &detalhe, 1, quando, quando);
            e.release = release;
            e.valido().then_some(e)
        })
        .collect()
}

/// Aberto ao iniciar, para o gancho só precisar escrever. Sem FILE_SHARE_DELETE, ninguém apaga o arquivo enquanto
/// este processo vive; quando ele termina, o recolhimento apaga (vazio = terminou sem travar).
fn abrir_arquivo_de_panico() -> Option<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let pasta = pasta();
    std::fs::create_dir_all(&pasta).ok()?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ)
        .open(pasta.join(format!("panico-{}.txt", uuid::Uuid::new_v4())))
        .ok()
}

/// Sem trava e sem alocação: qualquer uma pode estar presa na thread que entrou em pânico.
fn escrever_panico(saida: &mut impl Write, local: &Location, quando: i64) {
    let mut memoria = [0u8; 512];
    let total = memoria.len();
    let sobra = {
        let mut cursor = &mut memoria[..];
        writeln!(
            cursor,
            "{} {} {} {}",
            quando,
            MF_RELEASE,
            local.line(),
            local.file()
        )
        .ok();
        cursor.len()
    };
    saida.write_all(&memoria[..total - sobra]).ok();
}

fn instalar_gancho_de_panico(arquivo: File) {
    let anterior = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(local) = info.location() {
            escrever_panico(&mut &arquivo, local, agora());
        }
        anterior(info);
    }));
}

// ── Log ─────────────────────────────────────────────────────────────────────────────────────

/// Passa tudo adiante como veio; só conta as linhas ERROR.
struct LogComContagem {
    interno: Box<dyn log::Log>,
}

impl log::Log for LogComContagem {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        self.interno.enabled(metadata)
    }

    fn log(&self, record: &log::Record) {
        if record.level() == log::Level::Error {
            contar_linha(record);
        }
        self.interno.log(record);
    }

    fn flush(&self) {
        self.interno.flush();
    }
}

/// O mesmo log do `hbb_common::init_log`, com a contagem por cima. O logger só pode ser definido uma vez e o
/// hbb_common é o original do RustDesk (submódulo): por isso a configuração está repetida aqui. Ao juntar uma versão
/// nova do RustDesk, conferir se `init_log` mudou.
pub fn iniciar_log(nome: &str) {
    #[cfg(debug_assertions)]
    hbb_common::init_log(false, nome);
    #[cfg(not(debug_assertions))]
    {
        use hbb_common::flexi_logger::{
            opt_format, Age, Cleanup, Criterion, FileSpec, Logger, Naming, WriteMode,
        };
        static INICIO: Once = Once::new();
        INICIO.call_once(|| {
            let mut path = Config::log_path();
            if !nome.is_empty() {
                path.push(nome);
            }
            let Ok(logger) = Logger::try_with_env_or_str("debug,reqwest=warn,hyper_util=warn,rustls=warn,webrtc-sctp=warn,webrtc=warn,webrtc_ice::agent::agent_internal=error,webrtc::peer_connection=error,smithay_client_toolkit=warn") else {
                return;
            };
            let pronto = logger
                .log_to_file(FileSpec::default().directory(path))
                .write_mode(WriteMode::Direct)
                .format(opt_format)
                .rotate(
                    Criterion::AgeOrSize(Age::Day, 16 * 1024 * 1024),
                    Naming::Timestamps,
                    Cleanup::KeepLogFiles(90),
                )
                .build();
            if let Ok((interno, _controle)) = pronto {
                let com_contagem: &'static LogComContagem =
                    Box::leak(Box::new(LogComContagem { interno }));
                log::set_logger(com_contagem).ok();
            }
        });
    }
}

// ── Vigias e envio ──────────────────────────────────────────────────────────────────────────

/// Tempo seguido sem registro no servidor. Conta só com o computador ligado e o acesso permitido.
#[derive(Default)]
struct VigiaConexao {
    fora: i64,
}

impl VigiaConexao {
    /// Devolve por quanto tempo ficou fora, quando volta depois de mais de 10 min.
    fn passo(&mut self, registrado: bool, permitido: bool, passou: i64) -> Option<i64> {
        if !permitido || passou > PASSO_SUSPENSO {
            self.fora = 0;
            return None;
        }
        if !registrado {
            self.fora += passou;
            return None;
        }
        let fora = std::mem::take(&mut self.fora);
        (fora > LIMITE_FORA_DO_AR).then_some(fora)
    }
}

/// Serviço parado ou removido por 3 min seguidos: menos que isso é o serviço iniciando ou sendo atualizado.
#[derive(Default)]
struct VigiaServico {
    tempo: i64,
}

impl VigiaServico {
    fn passo(&mut self, falha: Option<&'static str>, passou: i64) -> Option<&'static str> {
        if falha.is_none() || passou > PASSO_SUSPENSO {
            self.tempo = 0;
            return None;
        }
        self.tempo += passou;
        falha.filter(|_| self.tempo >= LIMITE_SERVICO)
    }
}

/// `mf_access_closed()` só vale no `--server`; aqui a cópia da opção na conta do usuário também conta, porque na
/// dúvida não se envia nada.
fn acesso_desligado() -> bool {
    crate::common::mf_access_off()
        || Config::get_option(crate::common::MF_OPTION_ACCESS_CLOSED) == "Y"
}

fn falha_do_servico() -> Option<&'static str> {
    if acesso_desligado()
        || crate::platform::installing_service()
        || crate::platform::is_self_service_running()
    {
        None
    } else if crate::platform::is_installed_daemon() {
        Some(SERVICO_PARADO)
    } else {
        Some(SERVICO_REMOVIDO)
    }
}

fn sorteio() -> i64 {
    (hbb_common::rand::random::<u32>() % MAX_SORTEIO as u32) as i64
}

fn montar_pedido(id: &str, uuid: &str, enviado_em: i64, lote: &[Evento]) -> Value {
    let eventos: Vec<Value> = lote
        .iter()
        .map(|e| {
            json!({
                "eid": e.eid,
                "codigo": e.codigo,
                "detalhe": e.detalhe,
                "release": e.release,
                "quantidade": e.quantidade,
                "primeira": e.primeira,
                "ultima": e.ultima,
            })
        })
        .collect();
    json!({
        "id": id,
        "uuid": uuid,
        "mf_release": MF_RELEASE,
        "enviado_em": enviado_em,
        "eventos": eventos,
    })
}

fn ler_recebidos(resposta: &[u8]) -> HashSet<String> {
    serde_json::from_slice::<Value>(resposta)
        .ok()
        .and_then(|v| {
            v.get("recebidos")?.as_array().map(|itens| {
                itens
                    .iter()
                    .filter_map(|i| i.as_str().map(str::to_owned))
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// Só HTTPS com certificado válido, sem o atalho por TCP que as outras chamadas ao painel podem usar.
fn postar(corpo: String) -> ResultType<(u16, Vec<u8>)> {
    // Cliente pelo endereço base: a sondagem de TLS (um HEAD) não bate na rota do diagnóstico.
    let client = crate::hbbs_http::create_http_client_with_url_strict(MF_API_SERVER)?;
    if acesso_desligado() {
        bail!("acesso desligado");
    }
    let resposta = client
        .post(format!("{MF_API_SERVER}/api/diagnostico"))
        .header("Content-Type", "application/json")
        .timeout(TEMPO_LIMITE_HTTP)
        .body(corpo)
        .send()?;
    let status = resposta.status().as_u16();
    let mut texto = Vec::new();
    resposta.take(MAX_RESPOSTA).read_to_end(&mut texto)?;
    Ok((status, texto))
}

/// Envia o que estiver na hora. Só na thread deste módulo, sem trava durante a rede.
fn enviar_se_preciso() {
    if acesso_desligado() {
        return;
    }
    let id = Config::get_id();
    if id.is_empty() {
        return;
    }
    let preparado = com_estado(|e| {
        let agenda = e.proximo_normal;
        if e.deve_enviar(agora(), sorteio()) {
            // Congelado no arquivo antes de sair: se o programa cair no meio, o reenvio usa os mesmos `eid`.
            (Some(e.preparar_lote()), true)
        } else {
            (None, e.proximo_normal != agenda)
        }
    });
    let Some(Some((lote, novos))) = preparado else {
        return;
    };
    let uuid = crate::encode64(hbb_common::get_uuid());
    let resultado = postar(montar_pedido(&id, &uuid, agora(), &lote).to_string());
    com_estado(|e| {
        match &resultado {
            Ok((200, resposta)) => {
                e.confirmar(&lote, &ler_recebidos(resposta), agora(), sorteio())
            }
            // 400, 403, 429 e o resto: guarda e tenta depois.
            Ok((status, _)) => {
                if (400..500).contains(status) {
                    e.descongelar(&novos);
                }
                e.falhou(agora(), sorteio());
            }
            Err(_) => e.falhou(agora(), sorteio()),
        }
        ((), true)
    });
    match resultado {
        Ok((status, _)) => log::debug!(
            "MF Suporte: diagnóstico enviado ({} registros), resposta {status}",
            lote.len()
        ),
        Err(err) => log::debug!("MF Suporte: diagnóstico não enviado: {err}"),
    }
}

/// Recebido por IPC no `--server`. `false` = este processo não é o dono: quem mandou guarda e tenta depois.
pub fn receber(eventos: Vec<Evento>) -> bool {
    if !ATIVO.load(Ordering::Relaxed) || PAPEL.get() != Some(&Papel::Servidor) {
        return false;
    }
    let mut pendentes = travar(&PENDENTES);
    for evento in eventos
        .into_iter()
        .filter(|e| e.valido())
        .take(MAX_REGISTROS)
    {
        juntar(
            &mut pendentes,
            Evento {
                congelado: false,
                ..evento
            },
        );
    }
    aparar(&mut pendentes, agora());
    true
}

fn passo_do_servidor(vigia: &mut VigiaConexao, passou: i64) {
    let permitido = !crate::common::mf_access_off();
    if let Some(fora) = vigia.passo(config::get_online_state() > 0, permitido, passou) {
        registrar_desde(CONEXAO_SERVIDOR, "", agora() - fora);
    }
    let instalador = com_estado(|e| {
        let r = e.conferir_instalador(agora(), MF_RELEASE);
        (r, r.is_some())
    });
    if instalador.flatten() == Some(true) {
        registrar(ATUALIZACAO_INSTALADOR, "");
    }
    let (mut novos, tomadas) = recolher(&pasta(), agora());
    novos.extend(tirar_pendentes());
    if !novos.is_empty() {
        com_estado(|e| (e.receber(novos, agora()), true));
    }
    apagar(&tomadas);
    enviar_se_preciso();
}

/// Entrega ao `--server` o que este processo e os outros do mesmo usuário juntaram.
fn entregar_ao_servidor(rodada: u32) {
    let mut lista = tirar_pendentes();
    // Sem novidade, tenta de novo só a cada 5 min (e logo ao abrir).
    if lista.is_empty() && rodada % 10 != 0 {
        return;
    }
    let pasta = pasta();
    let (guardados, tomadas) = recolher(&pasta, agora());
    for evento in guardados {
        juntar(&mut lista, evento);
    }
    aparar(&mut lista, agora());
    if lista.is_empty()
        || crate::ipc::mf_entregar_diagnostico(lista.clone()).is_ok()
        || gravar_entrega(&pasta, &lista)
    {
        apagar(&tomadas);
    }
}

fn avisar_servico(vigia: &mut VigiaServico, passou: i64) {
    if let Some(codigo) = vigia.passo(falha_do_servico(), passou) {
        com_estado(|e| {
            let agora = agora();
            let avisa = e.pode_avisar_servico(agora);
            if avisa {
                e.receber(vec![Evento::novo(codigo, "", 1, agora, agora)], agora);
            }
            ((), avisa)
        });
    }
    enviar_se_preciso();
}

fn laco(papel: Papel) {
    CALADO.with(|c| c.set(true));
    let mut conexao = VigiaConexao::default();
    let mut servico = VigiaServico::default();
    let mut antes = Instant::now();
    let mut rodada = 0u32;
    loop {
        std::thread::sleep(PASSO);
        let passou = antes.elapsed().as_secs() as i64;
        antes = Instant::now();
        match papel {
            Papel::Servidor => passo_do_servidor(&mut conexao, passou),
            Papel::Servico => {
                let novos = tirar_pendentes();
                if !novos.is_empty() {
                    gravar_entrega(&pasta(), &novos);
                }
            }
            Papel::Janela => {
                entregar_ao_servidor(rodada);
                avisar_servico(&mut servico, passou);
            }
            Papel::Auxiliar => entregar_ao_servidor(rodada),
        }
        rodada = rodada.wrapping_add(1);
    }
}

fn papel_do_argumento(primeiro: Option<&str>) -> Option<Papel> {
    match primeiro {
        Some("--server") => Some(Papel::Servidor),
        Some("--service") => Some(Papel::Servico),
        // Bandeja, janela de conexões e janelas abertas já conectando. Estas não avisam sobre o serviço: seriam
        // dois processos gravando o mesmo `janela.json`.
        Some(
            "--tray" | "--cm" | "--connect" | "--play" | "--file-transfer" | "--view-camera"
            | "--port-forward" | "--terminal" | "--terminal-admin" | "--rdp",
        ) => Some(Papel::Auxiliar),
        // A janela principal, aberta direto ou por link.
        None => Some(Papel::Janela),
        Some(outro) => (!outro.starts_with("--")).then_some(Papel::Janela),
    }
}

/// Liga a coleta neste processo. Chamar depois de `iniciar_log`; repetir não faz nada.
pub fn iniciar() {
    static INICIO: Once = Once::new();
    INICIO.call_once(|| {
        let primeiro = std::env::args_os()
            .nth(1)
            .map(|a| a.to_string_lossy().into_owned());
        let Some(papel) = papel_do_argumento(primeiro.as_deref()) else {
            return;
        };
        // Portátil, instalador e cópia fora da pasta de instalação não participam.
        if !crate::platform::is_cur_exe_the_installed() {
            return;
        }
        PAPEL.set(papel).ok();
        if let Some(arquivo) = abrir_arquivo_de_panico() {
            instalar_gancho_de_panico(arquivo);
        }
        ATIVO.store(true, Ordering::Relaxed);
        let thread = std::thread::Builder::new()
            .name("mf-diagnostico".to_owned())
            .spawn(move || laco(papel));
        if let Err(err) = thread {
            ATIVO.store(false, Ordering::Relaxed);
            log::warn!("MF Suporte: diagnóstico desligado, a thread não iniciou: {err}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const HORA: i64 = 1_798_059_000;

    fn evento(codigo: &str, detalhe: &str, quando: i64) -> Evento {
        Evento::novo(codigo, detalhe, 1, quando, quando)
    }

    fn estado(eventos: Vec<Evento>) -> Estado {
        Estado {
            eventos,
            ..Default::default()
        }
    }

    fn eids(lista: &[Evento]) -> HashSet<String> {
        lista.iter().map(|e| e.eid.clone()).collect()
    }

    fn pasta_de_teste(nome: &str) -> PathBuf {
        let pasta = std::env::temp_dir().join(format!(
            "mf-diagnostico-{nome}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&pasta).unwrap();
        pasta
    }

    #[test]
    fn repetidos_viram_um_registro_com_contagem() {
        let mut lista = Vec::new();
        for i in 0..1000 {
            juntar(&mut lista, evento(SESSAO_CAPTURA, "os:5", HORA + i));
        }
        assert_eq!(lista.len(), 1);
        assert_eq!(lista[0].quantidade, 1000);
        assert_eq!((lista[0].primeira, lista[0].ultima), (HORA, HORA + 999));

        juntar(&mut lista, evento(SESSAO_CAPTURA, "", HORA));
        let mut outra_release = evento(SESSAO_CAPTURA, "os:5", HORA);
        outra_release.release += 1;
        juntar(&mut lista, outra_release);
        assert_eq!(lista.len(), 3);

        lista[0].quantidade = MAX_QUANTIDADE;
        juntar(&mut lista, evento(SESSAO_CAPTURA, "os:5", HORA));
        assert_eq!(lista[0].quantidade, MAX_QUANTIDADE);
    }

    #[test]
    fn ao_encher_sai_o_menos_grave_e_mais_antigo() {
        let mut lista = vec![
            evento(TRAVAMENTO, "", HORA - 500),
            evento(SESSAO_VIDEO, "", HORA - 400),
        ];
        for i in 0..MAX_REGISTROS as i64 {
            lista.push(evento(ERRO_CODIGO, &format!("src/a.rs:{i}"), HORA + i));
        }
        aparar(&mut lista, HORA + 1000);
        assert_eq!(lista.len(), MAX_REGISTROS);
        assert!(lista.iter().any(|e| e.codigo == TRAVAMENTO));
        assert!(lista.iter().any(|e| e.codigo == SESSAO_VIDEO));
        assert!(!lista.iter().any(|e| e.detalhe == "src/a.rs:0"));
        assert!(!lista.iter().any(|e| e.detalhe == "src/a.rs:1"));
        assert!(lista.iter().any(|e| e.detalhe == "src/a.rs:2"));
    }

    #[test]
    fn registro_com_mais_de_14_dias_e_descartado() {
        let mut lista = vec![
            evento(TRAVAMENTO, "", HORA - MAX_IDADE - 1),
            evento(ERRO_CODIGO, "src/a.rs:1", HORA - MAX_IDADE),
        ];
        aparar(&mut lista, HORA);
        assert_eq!(lista.len(), 1);
        assert_eq!(lista[0].codigo, ERRO_CODIGO);
    }

    #[test]
    fn lote_congelado_nao_muda_e_so_o_confirmado_e_apagado() {
        let mut e = estado(vec![
            evento(SESSAO_VIDEO, "", HORA),
            evento(TRAVAMENTO, "src/server.rs:10", HORA),
        ]);
        let (lote, novos) = e.preparar_lote();
        assert_eq!(lote.len(), 2);
        assert_eq!(lote[0].codigo, TRAVAMENTO);
        assert_eq!(novos, eids(&lote));

        // Ocorrência durante o envio: registro novo, com eid novo.
        e.receber(vec![evento(SESSAO_VIDEO, "", HORA + 5)], HORA + 5);
        assert_eq!(e.eventos.len(), 3);
        assert!(e.eventos.iter().all(|x| x.quantidade == 1));

        // Confirmação parcial: só o travamento sai, e o resto espera.
        let recebidos: HashSet<String> = [lote[0].eid.clone()].into_iter().collect();
        e.confirmar(&lote, &recebidos, HORA + 6, 0);
        assert_eq!(e.eventos.len(), 2);
        assert!(!e.eventos.iter().any(|x| x.codigo == TRAVAMENTO));
        assert_eq!(e.nao_antes_de, HORA + 6 + PRIMEIRA_ESPERA);

        // O não confirmado vai de novo com o mesmo eid.
        let (de_novo, _) = e.preparar_lote();
        assert!(de_novo.iter().any(|x| x.eid == lote[1].eid));
        e.confirmar(&de_novo, &eids(&de_novo), HORA + 700, 0);
        assert!(e.eventos.is_empty());
        assert_eq!((e.falhas, e.nao_antes_de), (0, 0));
    }

    #[test]
    fn recusa_do_painel_so_descongela_o_que_foi_pela_primeira_vez() {
        let mut e = estado(vec![evento(SESSAO_VIDEO, "", HORA)]);
        // Primeiro envio sem resposta: continua congelado.
        e.preparar_lote();
        e.falhou(HORA, 0);
        e.receber(vec![evento(SESSAO_CAPTURA, "", HORA)], HORA);
        let (_, novos) = e.preparar_lote();
        assert_eq!(novos.len(), 1);
        e.descongelar(&novos);
        for x in &e.eventos {
            assert_eq!(x.congelado, x.codigo == SESSAO_VIDEO);
        }
    }

    #[test]
    fn lote_tem_no_maximo_50_e_o_resto_vai_em_seguida() {
        let mut e = estado(
            (0..60)
                .map(|i| evento(ERRO_CODIGO, &format!("src/a.rs:{i}"), HORA + i))
                .collect(),
        );
        let (lote, _) = e.preparar_lote();
        assert_eq!(lote.len(), MAX_LOTE);
        e.confirmar(&lote, &eids(&lote), HORA + 100, 0);
        assert_eq!(e.eventos.len(), 10);
        assert!(!e.deve_enviar(HORA + 101, 0));
        assert!(e.deve_enviar(HORA + 160, 0));
    }

    #[test]
    fn janela_de_envio_normal_e_grave() {
        assert!(!estado(vec![]).deve_enviar(HORA, 0));

        // Normal: espera o sorteio na primeira vez e 6 h depois de um envio.
        let mut e = estado(vec![evento(SESSAO_VIDEO, "", HORA)]);
        assert!(!e.deve_enviar(HORA, 300));
        assert!(!e.deve_enviar(HORA + 299, 0));
        assert!(e.deve_enviar(HORA + 300, 0));
        let mut e = estado(vec![evento(SESSAO_VIDEO, "", HORA)]);
        e.ultimo_envio = HORA - 60;
        assert!(!e.deve_enviar(HORA, 0));
        assert!(!e.deve_enviar(HORA - 61 + INTERVALO_NORMAL, 0));
        assert!(e.deve_enviar(HORA - 60 + INTERVALO_NORMAL, 0));

        // Grave: não espera as 6 h, mas respeita 5 min desde o último envio.
        let mut e = estado(vec![evento(TRAVAMENTO, "", HORA)]);
        assert!(e.deve_enviar(HORA, 599));
        e.ultimo_envio = HORA;
        assert!(!e.deve_enviar(HORA + 299, 0));
        assert!(e.deve_enviar(HORA + INTERVALO_GRAVE, 0));
    }

    #[test]
    fn espera_cresce_depois_de_falha_ate_6_horas() {
        let mut e = estado(vec![evento(TRAVAMENTO, "", HORA)]);
        let mut esperas = Vec::new();
        for _ in 0..20 {
            e.falhou(HORA, 0);
            esperas.push(e.nao_antes_de - HORA);
        }
        assert_eq!(esperas[..4], [600, 1200, 2400, 4800]);
        assert_eq!(esperas[19], INTERVALO_NORMAL);
        assert!(!e.deve_enviar(HORA + INTERVALO_NORMAL - 1, 0));
        assert!(e.deve_enviar(HORA + INTERVALO_NORMAL, 0));
        // Relógio do PC atrasado em um ano: a espera gravada não prende o envio.
        assert!(e.deve_enviar(HORA - 365 * UM_DIA, 0));
    }

    #[test]
    fn detalhe_so_aceita_ponto_do_codigo_ou_numero() {
        let no_limite = format!("src/{}.rs:1", "a".repeat(MAX_DETALHE - 9));
        for bom in [
            "",
            "os:5",
            "os:-2005270488",
            "http:503",
            "exit:3221226505",
            "src/common.rs:999999",
            "src/server/video_service.rs:1322",
            "libs/hbb_common/src/lib.rs:88",
            no_limite.as_str(),
        ] {
            assert!(detalhe_valido(bom), "{bom}");
        }
        let longo = format!("src/{}.rs:1", "a".repeat(MAX_DETALHE - 8));
        for ruim in [
            "C:/Users/fulano/x.rs:1",
            "Users/fulano/x.rs:1",
            "../x.rs:1",
            "PC-DA-MARIA",
            "192.168.0.15:21118",
            "erro ao abrir",
            "fulano",
            "os:",
            "os:-",
            "os:--5",
            "os:cinco",
            "os:12345678901",
            "erro:5",
            "/src/x.rs:1",
            "src/../x.rs:1",
            "src//x.rs:1",
            "src/.rs:1",
            "src/x.rs",
            "src/x.rs:",
            "src/x.rs:-1",
            "src/x.rs:1234567",
            "src/x.rs:1:2",
            "src/x.txt:1",
            "src/pasta.d/x.rs:1",
            "src/ação.rs:1",
            "src/x y.rs:1",
            "src\\server.rs:1",
            "src/x.rs:1\n",
            "crates/tokio-1.44.2/src/lib.rs:7",
            longo.as_str(),
        ] {
            assert!(!detalhe_valido(ruim), "{ruim}");
        }
    }

    #[test]
    fn caminho_do_compilador_e_reduzido_ou_descartado() {
        for (caminho, esperado) in [
            ("src\\server\\connection.rs", Some("src/server/connection.rs:9")),
            ("src/server.rs", Some("src/server.rs:9")),
            (
                "libs\\hbb_common\\src\\config.rs",
                Some("libs/hbb_common/src/config.rs:9"),
            ),
            (
                "C:\\Users\\fulano\\.cargo\\registry\\src\\indice\\tokio-1.44.2\\src\\lib.rs",
                None,
            ),
            ("/rustc/82e1608dfa6e/library\\core\\src\\option.rs", None),
            ("C:\\Users\\fulano\\projeto\\src\\main.rs", None),
            ("/home/fulano/src/main.rs", None),
            ("src/../../fulano/main.rs", None),
            ("", None),
        ] {
            assert_eq!(ponto(caminho, 9).as_deref(), esperado, "{caminho}");
        }
    }

    #[test]
    fn fora_do_repositorio_erro_codigo_some_e_travamento_vai_sem_detalhe() {
        assert!(!evento(ERRO_CODIGO, "", HORA).valido());
        assert!(evento(ERRO_CODIGO, "src/a.rs:1", HORA).valido());
        let texto = format!("{HORA} 14 7 C:\\Users\\fulano\\.cargo\\registry\\src\\i\\x-1.0\\src\\lib.rs\n");
        let lidos = ler_panicos(&texto);
        assert_eq!(lidos.len(), 1);
        assert_eq!((lidos[0].codigo.as_str(), lidos[0].detalhe.as_str()), (TRAVAMENTO, ""));
    }

    #[test]
    fn arquivo_corrompido_nao_derruba_e_aproveita_o_que_da() {
        for texto in [&b""[..], b"{", b"[]", b"null", b"\xff\xfe\x00", b"{\"eventos\": 3}"] {
            assert_eq!(Estado::de_texto(texto), Estado::default());
        }
        let bom = evento(TRAVAMENTO, "src/server.rs:10", HORA);
        let mut livre = evento(TRAVAMENTO, "", HORA);
        livre.detalhe = "texto livre".to_owned();
        let texto = json!({
            "falhas": 2,
            "campo_de_versao_futura": true,
            "eventos": [bom, livre, {"eid": "x"}, 7],
        })
        .to_string();
        let lido = Estado::de_texto(texto.as_bytes());
        assert_eq!(lido.falhas, 2);
        assert_eq!(lido.eventos, vec![bom]);
    }

    #[test]
    fn estado_vai_e_volta_do_arquivo() {
        let pasta = pasta_de_teste("estado");
        let arquivo = pasta.join("estado.json");
        let mut e = estado(vec![evento(TRAVAMENTO, "src/server.rs:10", HORA)]);
        e.preparar_lote();
        e.falhas_baixar = 2;
        for _ in 0..2 {
            // A segunda troca o arquivo que já existe.
            gravar(&arquivo, &serde_json::to_vec(&e).unwrap()).unwrap();
        }
        let lido = Estado::de_texto(&ler(&arquivo));
        let arquivos = std::fs::read_dir(&pasta).unwrap().count();
        std::fs::remove_dir_all(&pasta).ok();
        assert_eq!(lido, e);
        assert!(lido.eventos[0].congelado);
        assert_eq!(arquivos, 1);
    }

    #[test]
    fn entregas_e_travamentos_sao_recolhidos_uma_vez() {
        let pasta = pasta_de_teste("entregas");
        assert!(gravar_entrega(&pasta, &[evento(SERVICO_CAIU, "exit:1", HORA)]));
        let mut panico = Vec::new();
        escrever_panico(&mut panico, Location::caller(), HORA);
        std::fs::write(pasta.join("panico-1.txt"), &panico).unwrap();
        std::fs::write(pasta.join("panico-2.txt"), b"").unwrap();
        std::fs::write(pasta.join("entrega-ruim.json"), b"{").unwrap();

        let (eventos, tomadas) = recolher(&pasta, HORA);
        let (segunda, _) = recolher(&pasta, HORA + 1);
        // Quem tomou caiu: depois de 1 h a entrega volta para a fila e é lida na rodada seguinte.
        recolher(&pasta, HORA + 4000);
        let (resgatadas, _) = recolher(&pasta, HORA + 4001);
        std::fs::remove_dir_all(&pasta).ok();

        assert_eq!(eventos.len(), 2);
        assert_eq!(tomadas.len(), 2);
        assert!(eventos.iter().any(|e| e.codigo == SERVICO_CAIU));
        let travamento = eventos.iter().find(|e| e.codigo == TRAVAMENTO).unwrap();
        assert!(travamento.detalhe.starts_with("src/mf_diagnostico.rs:"));
        assert_eq!(travamento.ultima, HORA);
        assert!(segunda.is_empty());
        assert_eq!(resgatadas.len(), 1);
    }

    #[test]
    fn conexao_conta_quando_volta_depois_de_10_minutos() {
        let mut v = VigiaConexao::default();
        for _ in 0..20 {
            assert_eq!(v.passo(false, true, 30), None);
        }
        assert_eq!(v.passo(true, true, 30), None);
        for _ in 0..21 {
            v.passo(false, true, 30);
        }
        assert_eq!(v.passo(true, true, 30), Some(630));
        assert_eq!(v.passo(true, true, 30), None);
        // Acesso desligado e computador suspenso não são falha de conexão.
        for (permitido, passou) in [(false, 30), (true, 8 * 3600)] {
            for _ in 0..21 {
                v.passo(false, true, 30);
            }
            assert_eq!(v.passo(false, permitido, passou), None);
            assert_eq!(v.passo(true, true, 30), None);
        }
    }

    #[test]
    fn aviso_de_servico_espera_3_minutos_e_sai_uma_vez_por_dia() {
        let mut v = VigiaServico::default();
        for _ in 0..5 {
            assert_eq!(v.passo(Some(SERVICO_PARADO), 30), None);
        }
        assert_eq!(v.passo(None, 30), None);
        for _ in 0..5 {
            assert_eq!(v.passo(Some(SERVICO_PARADO), 30), None);
        }
        assert_eq!(v.passo(Some(SERVICO_REMOVIDO), 30), Some(SERVICO_REMOVIDO));

        let mut e = Estado::default();
        assert!(e.pode_avisar_servico(HORA));
        assert!(!e.pode_avisar_servico(HORA + UM_DIA - 1));
        assert!(e.pode_avisar_servico(HORA + UM_DIA));
    }

    #[test]
    fn instalador_e_adiamento() {
        let mut e = Estado::default();
        assert_eq!(e.conferir_instalador(HORA, 14), None);
        e.instalador = Some(Lancamento {
            alvo: 15,
            quando: HORA,
        });
        assert_eq!(e.conferir_instalador(HORA + 30, 14), None);
        assert_eq!(e.clone().conferir_instalador(HORA + 30, 15), Some(false));
        assert_eq!(
            e.conferir_instalador(HORA + ESPERA_INSTALADOR, 14),
            Some(true)
        );
        assert_eq!(e.conferir_instalador(HORA + ESPERA_INSTALADOR, 14), None);

        assert!(!e.marcar_adiada(HORA));
        assert!(!e.marcar_adiada(HORA + UM_DIA));
        assert!(e.marcar_adiada(HORA + UM_DIA + 1));
        assert!(!e.marcar_adiada(HORA + UM_DIA + 1800));
    }

    #[test]
    fn pedido_e_resposta_identicos_ao_contrato() {
        let mut e = evento(SESSAO_CAPTURA, "", HORA);
        e.eid = "7f0c2f3e-4b0a-4f0e-9d51-0d5a4a1f2b3c".to_owned();
        e.quantidade = 40;
        e.primeira = 1_798_050_000;
        e.congelado = true;
        assert_eq!(
            montar_pedido("123456789", "dXVpZA==", 1_798_059_446, &[e]),
            json!({
                "id": "123456789", "uuid": "dXVpZA==", "mf_release": MF_RELEASE, "enviado_em": 1_798_059_446,
                "eventos": [
                    { "eid": "7f0c2f3e-4b0a-4f0e-9d51-0d5a4a1f2b3c", "codigo": "sessao_captura", "detalhe": "",
                      "release": MF_RELEASE, "quantidade": 40, "primeira": 1_798_050_000, "ultima": 1_798_059_000 }
                ]
            })
        );
        let esperados: HashSet<String> = ["a".to_owned(), "b".to_owned()].into_iter().collect();
        assert_eq!(
            ler_recebidos(br#"{"recebidos": ["a", "b", 3]}"#),
            esperados
        );
        assert!(ler_recebidos(br#"{"error": "x"}"#).is_empty());
        assert!(ler_recebidos(b"<html>").is_empty());
        // Lote cheio, com os maiores valores possíveis, cabe nos 64 KB do contrato.
        let detalhe = format!("src/{}.rs:1", "a".repeat(MAX_DETALHE - 9));
        assert!(detalhe_valido(&detalhe));
        let cheio: Vec<_> = (0..MAX_LOTE)
            .map(|_| Evento::novo(SESSAO_JANELA_CONEXOES, &detalhe, u32::MAX, HORA, HORA))
            .collect();
        assert!(montar_pedido("123456789", "x", HORA, &cheio).to_string().len() < 64 * 1024);
    }

    #[test]
    fn papel_de_cada_processo_e_saida_do_servico() {
        assert_eq!(papel_do_argumento(None), Some(Papel::Janela));
        assert_eq!(papel_do_argumento(Some("--connect")), Some(Papel::Auxiliar));
        assert_eq!(
            papel_do_argumento(Some("mfsuporte://1")),
            Some(Papel::Janela)
        );
        assert_eq!(papel_do_argumento(Some("--server")), Some(Papel::Servidor));
        assert_eq!(papel_do_argumento(Some("--service")), Some(Papel::Servico));
        assert_eq!(papel_do_argumento(Some("--tray")), Some(Papel::Auxiliar));
        assert_eq!(papel_do_argumento(Some("--update")), None);
        assert_eq!(papel_do_argumento(Some("--password")), None);

        assert!(!saida_inesperada(0));
        assert!(!saida_inesperada(-1i32 as u32));
        assert!(saida_inesperada(1));
        assert!(saida_inesperada(0xC000_0005));
    }
}
