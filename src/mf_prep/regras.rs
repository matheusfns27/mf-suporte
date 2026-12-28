// MF Suporte (r17): as regras de "preparar o Windows", sem falar com o Windows: quem lê e grava é o `Sistema`.
// Nada daqui usa `crate::`, para dar para testar com um sistema de mentira.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fmt,
    time::{Duration, Instant},
};

// ── Opções ──────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Modo {
    #[default]
    Nada,
    /// Pode ser ligado a distância.
    Ligar,
    /// Fica sempre ligado.
    Sempre,
}

impl Modo {
    /// Qualquer outro texto é o mesmo que não preparar.
    pub fn ler(texto: &str) -> Self {
        match texto {
            "ligar" => Self::Ligar,
            "sempre" => Self::Sempre,
            _ => Self::Nada,
        }
    }

    pub fn texto(self) -> &'static str {
        match self {
            Self::Nada => "",
            Self::Ligar => "ligar",
            Self::Sempre => "sempre",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Opcoes {
    pub modo: Modo,
    pub hibernar: bool,
}

impl Opcoes {
    pub fn ler(preparar: &str, hibernar: &str) -> Self {
        Self {
            modo: Modo::ler(preparar),
            hibernar: hibernar == "Y",
        }
    }

    pub fn texto_hibernar(self) -> &'static str {
        if self.hibernar {
            "Y"
        } else {
            ""
        }
    }

    pub fn vazias(self) -> bool {
        self == Self::default()
    }

    /// Pedido da tela: `{"modo": "ligar"}` e/ou `{"hibernar": true}`. O campo que não veio fica como está. `None` se
    /// não é um pedido.
    pub fn com_pedido(self, pedido: &str) -> Option<Self> {
        if pedido.len() > MAX_PEDIDO {
            return None;
        }
        let pedido: Value = serde_json::from_str(pedido).ok()?;
        let campos = pedido.as_object()?;
        let mut novas = self;
        if let Some(modo) = campos.get("modo") {
            novas.modo = Modo::ler(modo.as_str().unwrap_or_default());
        }
        if let Some(hibernar) = campos.get("hibernar") {
            novas.hibernar = hibernar.as_bool() == Some(true);
        }
        Some(novas)
    }
}

const MAX_PEDIDO: usize = 256;

/// O que fazer com um pedido da tela.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pedido {
    Invalido,
    /// Já é a opção em vigor: nada a gravar nem a aplicar.
    Igual,
    Mudar(Opcoes),
}

impl Pedido {
    pub fn ler(atuais: Opcoes, pedido: &str) -> Self {
        match atuais.com_pedido(pedido) {
            None => Self::Invalido,
            Some(novas) if novas == atuais => Self::Igual,
            Some(novas) => Self::Mudar(novas),
        }
    }
}

/// Clicar de novo na opção que já vale: só vira nova tentativa se a última não deu certo, e com intervalo.
#[derive(Default)]
pub struct Insistencia {
    ultima: Option<Instant>,
}

impl Insistencia {
    const INTERVALO: Duration = Duration::from_secs(10);

    /// `true` = tentar de novo agora. `estado` é o da última conferência; `None` se ainda há uma em andamento.
    pub fn tentar(&mut self, estado: Option<&Estado>, agora: Instant) -> bool {
        let falta = estado.map_or(false, |e| e.situacao == "falhou" || e.devolucao_pendente);
        let cedo = self
            .ultima
            .map_or(false, |u| agora.saturating_duration_since(u) < Self::INTERVALO);
        if !falta || cedo {
            return false;
        }
        self.ultima = Some(agora);
        true
    }
}

/// Reenvio do cadastro quando a situação muda: no máximo um por minuto. O que mudar antes disso fica pendente.
#[derive(Default)]
pub struct Reenvio {
    pendente: bool,
    ultimo: Option<Instant>,
}

impl Reenvio {
    const INTERVALO: Duration = Duration::from_secs(60);

    pub fn anotar(&mut self) {
        self.pendente = true;
    }

    /// `true` = reenviar agora.
    pub fn sair(&mut self, agora: Instant) -> bool {
        let cedo = self
            .ultimo
            .map_or(false, |u| agora.saturating_duration_since(u) < Self::INTERVALO);
        if !self.pendente || cedo {
            return false;
        }
        self.pendente = false;
        self.ultimo = Some(agora);
        true
    }
}

// ── O que pode ser mudado ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Valor {
    Texto(String),
    Numero(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CampoPlaca {
    /// `*WakeOnMagicPacket`
    PacoteMagico,
    /// `*WakeOnPattern`
    Padrao,
    /// `PnPCapabilities`
    Energia,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ajuste {
    Suspender,
    HibernarDepois,
    BotaoLigar,
}

/// A lista fechada do que o serviço muda. O nome (`nome`/`ler`) é só a etiqueta do valor guardado: a chave e o GUID
/// de verdade são constantes do `Sistema`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Alvo {
    /// `HiberbootEnabled`
    InicioRapido,
    /// `HibernateEnabled`
    Hibernacao,
    /// `ShowHibernateOption`
    MenuHibernar,
    Placa { guid: String, campo: CampoPlaca },
    Energia { plano: String, ajuste: Ajuste, bateria: bool },
}

impl Alvo {
    pub fn nome(&self) -> String {
        match self {
            Self::InicioRapido => "inicio_rapido".to_owned(),
            Self::Hibernacao => "hibernacao".to_owned(),
            Self::MenuHibernar => "menu_hibernar".to_owned(),
            Self::Placa { guid, campo } => {
                let campo = match campo {
                    CampoPlaca::PacoteMagico => "magico",
                    CampoPlaca::Padrao => "padrao",
                    CampoPlaca::Energia => "energia",
                };
                format!("placa|{guid}|{campo}")
            }
            Self::Energia {
                plano,
                ajuste,
                bateria,
            } => {
                let ajuste = match ajuste {
                    Ajuste::Suspender => "suspender",
                    Ajuste::HibernarDepois => "hibernar",
                    Ajuste::BotaoLigar => "botao",
                };
                let fonte = if *bateria { "bateria" } else { "tomada" };
                format!("plano|{plano}|{ajuste}|{fonte}")
            }
        }
    }

    pub fn ler(nome: &str) -> Option<Self> {
        let partes: Vec<&str> = nome.split('|').collect();
        match partes.as_slice() {
            ["inicio_rapido"] => Some(Self::InicioRapido),
            ["hibernacao"] => Some(Self::Hibernacao),
            ["menu_hibernar"] => Some(Self::MenuHibernar),
            ["placa", guid, campo] if guid_valido(guid) => Some(Self::Placa {
                guid: (*guid).to_owned(),
                campo: match *campo {
                    "magico" => CampoPlaca::PacoteMagico,
                    "padrao" => CampoPlaca::Padrao,
                    "energia" => CampoPlaca::Energia,
                    _ => return None,
                },
            }),
            ["plano", plano, ajuste, fonte] if guid_valido(plano) => {
                let ajuste = match *ajuste {
                    "suspender" => Ajuste::Suspender,
                    "hibernar" => Ajuste::HibernarDepois,
                    "botao" => Ajuste::BotaoLigar,
                    _ => return None,
                };
                let bateria = match *fonte {
                    "tomada" => false,
                    // Na bateria só o botão de energia é mudado.
                    "bateria" if ajuste == Ajuste::BotaoLigar => true,
                    _ => return None,
                };
                Some(Self::Energia {
                    plano: (*plano).to_owned(),
                    ajuste,
                    bateria,
                })
            }
            _ => None,
        }
    }

    /// O valor anterior (`None` = não existia) pode ser guardado e devolvido?
    fn aceita(&self, valor: &Option<Valor>) -> bool {
        match (self, valor) {
            (Self::InicioRapido | Self::Hibernacao | Self::MenuHibernar, None) => true,
            (Self::InicioRapido | Self::Hibernacao | Self::MenuHibernar, Some(Valor::Numero(n))) => {
                *n <= 1
            }
            (Self::Placa { campo, .. }, valor) => match (campo, valor) {
                (CampoPlaca::Energia, None) => true,
                (CampoPlaca::Energia, Some(Valor::Numero(n))) => *n <= 0xffff,
                (CampoPlaca::Energia, _) => false,
                (_, Some(Valor::Numero(n))) => *n <= 1,
                (_, Some(Valor::Texto(t))) => t == "0" || t == "1",
                (_, None) => false,
            },
            (Self::Energia { ajuste, .. }, Some(Valor::Numero(n))) => {
                *ajuste != Ajuste::BotaoLigar || *n <= 4
            }
            _ => false,
        }
    }
}

/// `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`, com chaves, em hexadecimal.
pub fn guid_valido(texto: &str) -> bool {
    let bytes = texto.as_bytes();
    bytes.len() == 38
        && bytes.iter().enumerate().all(|(i, b)| match i {
            0 => *b == b'{',
            37 => *b == b'}',
            9 | 14 | 19 | 24 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn escrever_guardado(valor: &Option<Valor>) -> String {
    match valor {
        None => "nao_existia".to_owned(),
        Some(Valor::Numero(n)) => format!("n:{n}"),
        Some(Valor::Texto(t)) => format!("t:{t}"),
    }
}

/// O que está guardado, conferido de novo antes de voltar para o Windows. `None` = não devolver.
fn ler_guardado(alvo: &Alvo, texto: &str) -> Option<Option<Valor>> {
    let valor = if texto == "nao_existia" {
        None
    } else if let Some(n) = texto.strip_prefix("n:") {
        Some(Valor::Numero(n.parse().ok()?))
    } else {
        Some(Valor::Texto(texto.strip_prefix("t:")?.to_owned()))
    };
    alvo.aceita(&valor).then_some(valor)
}

// ── Placas ──────────────────────────────────────────────────────────────────────────────────

/// O que o registro diz de uma placa, na chave da classe de rede.
#[derive(Debug, Clone, Default)]
pub struct DadosPlaca {
    pub guid: String,
    /// `*IfType`
    pub tipo: Option<u32>,
    /// `*MediaType`
    pub midia: Option<u32>,
    /// `*PhysicalMediaType`
    pub midia_fisica: Option<u32>,
    /// `Characteristics`
    pub caracteristicas: Option<u32>,
    /// `DeviceInstanceID`
    pub dispositivo: String,
}

/// Placa de rede por cabo de verdade: Ethernet 802.3, física e não virtual, ligada na placa-mãe (PCI) ou por USB.
/// Ficam de fora Wi-Fi, Bluetooth, VPN, máquina virtual e a placa de depuração do Windows.
pub fn placa_de_cabo(placa: &DadosPlaca) -> bool {
    const IF_ETHERNET: u32 = 6;
    const MIDIA_802_3: u32 = 0;
    const MIDIA_FISICA_802_3: u32 = 14;
    const NCF_VIRTUAL: u32 = 0x1;
    const NCF_PHYSICAL: u32 = 0x4;
    let caracteristicas = placa.caracteristicas.unwrap_or_default();
    let dispositivo = placa.dispositivo.to_ascii_uppercase();
    guid_valido(&placa.guid)
        && placa.tipo == Some(IF_ETHERNET)
        && placa.midia == Some(MIDIA_802_3)
        && placa.midia_fisica == Some(MIDIA_FISICA_802_3)
        && caracteristicas & NCF_PHYSICAL != 0
        && caracteristicas & NCF_VIRTUAL == 0
        && (dispositivo.starts_with("PCI\\") || dispositivo.starts_with("USB\\"))
}

// ── Acesso ao Windows ───────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Falha {
    /// A placa ou o plano de energia não existe mais: não há onde devolver.
    Sumiu,
    Erro(String),
}

impl fmt::Display for Falha {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sumiu => f.write_str("não existe mais"),
            Self::Erro(texto) => f.write_str(texto),
        }
    }
}

pub trait Sistema {
    /// `NetCfgInstanceId` das placas de cabo presentes no computador.
    fn placas(&self) -> Result<Vec<String>, Falha>;
    /// `Ok(None)`: o valor não existe.
    fn ler(&self, alvo: &Alvo) -> Result<Option<Valor>, Falha>;
    fn gravar(&mut self, alvo: &Alvo, valor: &Valor) -> Result<(), Falha>;
    fn apagar(&mut self, alvo: &Alvo) -> Result<(), Falha>;
    fn plano_ativo(&self) -> Result<String, Falha>;
    /// Faz valer o que mudou no plano de energia em uso.
    fn ativar_plano(&mut self) -> Result<(), Falha>;
    fn pode_hibernar(&self) -> bool;
    /// Segundos desde 1970.
    fn agora(&self) -> i64;
    fn ultimo_boot(&self) -> i64;

    // Os valores anteriores, onde só administradores e o SYSTEM gravam.
    fn guardados(&self) -> Result<Vec<(String, String)>, Falha>;
    fn guardar(&mut self, nome: &str, texto: &str) -> Result<(), Falha>;
    fn esquecer(&mut self, nome: &str) -> Result<(), Falha>;
    fn esquecer_tudo(&mut self) -> Result<(), Falha>;
}

// ── Aplicar e devolver ──────────────────────────────────────────────────────────────────────

/// Alguma opção está ligada: a desinstalação sabe que há o que desfazer.
const MARCA_ATIVO: &str = "ativo";
/// Quando a placa foi mudada: só vale depois de o computador reiniciar.
const MARCA_REINICIAR: &str = "placa_mudou_em";
/// O plano de energia foi mudado e ainda não foi reativado.
const MARCA_ATIVAR: &str = "ativar_plano";
/// Desinstalado: as opções que sobraram na configuração do serviço não valem numa instalação nova.
const MARCA_DESINSTALADO: &str = "desinstalado";
const MARCAS: &[&str] = &[
    MARCA_ATIVO,
    MARCA_REINICIAR,
    MARCA_ATIVAR,
    MARCA_DESINSTALADO,
];

const PNP_SO_PACOTE_MAGICO: u32 = 0x100;
const PNP_NAO_DESLIGAR: u32 = 0x18;
const BOTAO_HIBERNAR: u32 = 2;

pub const MOTIVO_SEM_CABO: &str = "sem_cabo";
pub const MOTIVO_SEM_FUNCAO: &str = "sem_funcao";
pub const MOTIVO_SEM_HIBERNAR: &str = "sem_hibernar";
pub const MOTIVO_ERRO: &str = "erro";

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Estado {
    pub opcoes: Opcoes,
    /// `nenhum`, `aplicado`, `reiniciar` ou `falhou`.
    pub situacao: &'static str,
    /// Só com `falhou`.
    pub motivo: Option<&'static str>,
    /// A placa mudou e o computador ainda não reiniciou, mesmo com `falhou`. Só para a tela, não vai no cadastro.
    pub reiniciar: bool,
    /// O modo pedido foi aplicado, mesmo que o hibernar não. Só para a tela, não vai no cadastro.
    pub modo_aplicado: bool,
    /// Algo que não é mais pedido ainda não voltou ao que era, mesmo com `nenhum`. Só para a tela, não vai no cadastro.
    pub devolucao_pendente: bool,
    /// Para o log.
    pub avisos: Vec<String>,
}

#[derive(Default)]
struct Guarda {
    anteriores: BTreeMap<String, (Alvo, Option<Valor>)>,
    marcas: BTreeMap<String, String>,
}

impl Guarda {
    /// O que não passa na conferência é descartado, sem ser devolvido.
    fn ler(s: &mut dyn Sistema, avisos: &mut Vec<String>) -> Result<Self, Falha> {
        let mut guarda = Self::default();
        for (nome, texto) in s.guardados()? {
            if MARCAS.contains(&nome.as_str()) {
                guarda.marcas.insert(nome, texto);
                continue;
            }
            let anterior = Alvo::ler(&nome)
                .and_then(|alvo| ler_guardado(&alvo, &texto).map(|valor| (alvo, valor)));
            match anterior {
                Some(anterior) => {
                    guarda.anteriores.insert(nome, anterior);
                }
                None => {
                    avisos.push("valor guardado inválido, descartado sem devolver".to_owned());
                    s.esquecer(&nome)?;
                }
            }
        }
        Ok(guarda)
    }

    fn marcar(&mut self, s: &mut dyn Sistema, nome: &str, texto: String) -> Result<(), Falha> {
        s.guardar(nome, &texto)?;
        self.marcas.insert(nome.to_owned(), texto);
        Ok(())
    }

    fn desmarcar(&mut self, s: &mut dyn Sistema, nome: &str) -> Result<(), Falha> {
        if self.marcas.remove(nome).is_some() {
            s.esquecer(nome)?;
        }
        Ok(())
    }

    /// Antes de mudar, para uma interrupção no meio não esconder o que falta.
    fn antes_de_mudar(&mut self, s: &mut dyn Sistema, alvo: &Alvo) -> Result<(), Falha> {
        match alvo {
            Alvo::Placa { .. } => {
                let agora = s.agora().to_string();
                self.marcar(s, MARCA_REINICIAR, agora)
            }
            Alvo::Energia { .. } => self.marcar(s, MARCA_ATIVAR, "1".to_owned()),
            _ => Ok(()),
        }
    }
}

/// O que as opções pedem neste computador, e o motivo do que não dá para fazer.
struct Desejo {
    alvos: Vec<(Alvo, Valor)>,
    /// Os primeiros `do_modo` alvos são do modo; os outros, do hibernar.
    do_modo: usize,
    motivo_do_modo: Option<&'static str>,
    motivo_do_hibernar: Option<&'static str>,
}

fn desejar(s: &dyn Sistema, opcoes: Opcoes) -> Result<Desejo, Falha> {
    let mut desejados = Vec::new();
    let mut motivo = None;
    let mut motivo_do_hibernar = None;
    let placa = |guid: &str, campo| Alvo::Placa {
        guid: guid.to_owned(),
        campo,
    };
    match opcoes.modo {
        Modo::Nada => {}
        Modo::Ligar => {
            let placas = s.placas()?;
            if placas.is_empty() {
                motivo = Some(MOTIVO_SEM_CABO);
            } else {
                for guid in &placas {
                    let magico = placa(guid, CampoPlaca::PacoteMagico);
                    let Some(atual) = s.ler(&magico)? else {
                        continue;
                    };
                    desejados.push((magico, no_mesmo_formato(&atual, 1)));
                    let padrao = placa(guid, CampoPlaca::Padrao);
                    if let Some(atual) = s.ler(&padrao)? {
                        desejados.push((padrao, no_mesmo_formato(&atual, 0)));
                    }
                    desejados.push((
                        placa(guid, CampoPlaca::Energia),
                        Valor::Numero(PNP_SO_PACOTE_MAGICO),
                    ));
                }
                if desejados.is_empty() {
                    motivo = Some(MOTIVO_SEM_FUNCAO);
                } else {
                    desejados.push((Alvo::InicioRapido, Valor::Numero(0)));
                }
            }
        }
        Modo::Sempre => {
            let plano = s.plano_ativo()?;
            for ajuste in [Ajuste::Suspender, Ajuste::HibernarDepois] {
                desejados.push((
                    Alvo::Energia {
                        plano: plano.clone(),
                        ajuste,
                        bateria: false,
                    },
                    Valor::Numero(0),
                ));
            }
            for guid in &s.placas()? {
                desejados.push((
                    placa(guid, CampoPlaca::Energia),
                    Valor::Numero(PNP_NAO_DESLIGAR),
                ));
            }
        }
    }
    let do_modo = desejados.len();
    if opcoes.hibernar {
        if s.pode_hibernar() {
            let plano = s.plano_ativo()?;
            desejados.push((Alvo::Hibernacao, Valor::Numero(1)));
            desejados.push((Alvo::MenuHibernar, Valor::Numero(1)));
            for bateria in [false, true] {
                desejados.push((
                    Alvo::Energia {
                        plano: plano.clone(),
                        ajuste: Ajuste::BotaoLigar,
                        bateria,
                    },
                    Valor::Numero(BOTAO_HIBERNAR),
                ));
            }
        } else {
            motivo_do_hibernar = Some(MOTIVO_SEM_HIBERNAR);
        }
    }
    Ok(Desejo {
        alvos: desejados,
        do_modo,
        motivo_do_modo: motivo,
        motivo_do_hibernar,
    })
}

/// O driver guarda "0"/"1" como texto; se um guardar como número, continua número.
fn no_mesmo_formato(atual: &Valor, novo: u32) -> Valor {
    match atual {
        Valor::Texto(_) => Valor::Texto(novo.to_string()),
        Valor::Numero(_) => Valor::Numero(novo),
    }
}

fn devolver(
    s: &mut dyn Sistema,
    guarda: &mut Guarda,
    alvo: &Alvo,
    anterior: &Option<Valor>,
) -> Result<(), Falha> {
    if s.ler(alvo)? == *anterior {
        return Ok(());
    }
    guarda.antes_de_mudar(s, alvo)?;
    match anterior {
        Some(valor) => s.gravar(alvo, valor),
        None => s.apagar(alvo),
    }
}

fn aplicar(
    s: &mut dyn Sistema,
    guarda: &mut Guarda,
    alvo: &Alvo,
    desejado: &Valor,
) -> Result<(), Falha> {
    let atual = s.ler(alvo)?;
    if atual.as_ref() == Some(desejado) {
        return Ok(());
    }
    // O plano de energia sem esse ajuste (computador sem hibernação, por exemplo): não há o que mudar.
    if atual.is_none() && matches!(alvo, Alvo::Energia { .. }) {
        return Ok(());
    }
    let nome = alvo.nome();
    if !guarda.anteriores.contains_key(&nome) {
        if !alvo.aceita(&atual) {
            return Err(Falha::Erro(
                "o valor atual não é um dos conhecidos; não foi mudado".to_owned(),
            ));
        }
        s.guardar(&nome, &escrever_guardado(&atual))?;
        guarda.anteriores.insert(nome, (alvo.clone(), atual));
    }
    guarda.antes_de_mudar(s, alvo)?;
    s.gravar(alvo, desejado)
}

#[derive(Default)]
struct Resultado {
    motivo: Option<&'static str>,
    reiniciar: bool,
    modo_aplicado: bool,
    devolucao_pendente: bool,
}

fn tentar(
    s: &mut dyn Sistema,
    opcoes: Opcoes,
    avisos: &mut Vec<String>,
) -> Result<Resultado, Falha> {
    let mut guarda = Guarda::ler(s, avisos)?;
    if !opcoes.vazias() && !guarda.marcas.contains_key(MARCA_ATIVO) {
        guarda.marcar(s, MARCA_ATIVO, "1".to_owned())?;
    }
    let desejo = desejar(s, opcoes)?;
    let desejados = &desejo.alvos;
    let mut falhou = false;
    let mut modo_falhou = false;
    let mut devolucao_pendente = false;

    let sobrando: Vec<(String, Alvo, Option<Valor>)> = guarda
        .anteriores
        .iter()
        .filter(|(nome, _)| !desejados.iter().any(|(alvo, _)| alvo.nome() == **nome))
        .map(|(nome, (alvo, valor))| (nome.clone(), alvo.clone(), valor.clone()))
        .collect();
    for (nome, alvo, anterior) in sobrando {
        match devolver(s, &mut guarda, &alvo, &anterior) {
            Ok(()) | Err(Falha::Sumiu) => {
                s.esquecer(&nome)?;
                guarda.anteriores.remove(&nome);
            }
            // Continua guardado: tenta de novo na próxima conferência.
            Err(err) => {
                avisos.push(format!("não devolvido ({nome}): {err}"));
                falhou = true;
                modo_falhou = true;
                devolucao_pendente = true;
            }
        }
    }
    for (i, (alvo, desejado)) in desejados.iter().enumerate() {
        if let Err(err) = aplicar(s, &mut guarda, alvo, desejado) {
            avisos.push(format!("não aplicado ({}): {err}", alvo.nome()));
            falhou = true;
            modo_falhou |= i < desejo.do_modo;
        }
    }
    if guarda.marcas.contains_key(MARCA_ATIVAR) {
        // Com erro, a marca fica: tenta de novo na próxima conferência.
        match s.ativar_plano() {
            Ok(()) => guarda.desmarcar(s, MARCA_ATIVAR)?,
            Err(err) => {
                avisos.push(format!("plano de energia não reativado: {err}"));
                falhou = true;
                modo_falhou = true;
                // Nada do plano é pedido agora: o que falta valer é o que foi devolvido.
                devolucao_pendente |= !desejados
                    .iter()
                    .any(|(alvo, _)| matches!(alvo, Alvo::Energia { .. }));
            }
        }
    }
    if opcoes.vazias()
        && guarda.anteriores.is_empty()
        && !guarda.marcas.is_empty()
        && !guarda.marcas.contains_key(MARCA_ATIVAR)
    {
        s.esquecer_tudo()?;
        guarda.marcas.clear();
    }
    let reiniciou = guarda
        .marcas
        .get(MARCA_REINICIAR)
        .map(|quando| quando.parse::<i64>().map_or(true, |quando| s.ultimo_boot() > quando));
    if reiniciou == Some(true) {
        guarda.desmarcar(s, MARCA_REINICIAR)?;
    }
    let motivo = if falhou {
        Some(MOTIVO_ERRO)
    } else {
        desejo.motivo_do_modo.or(desejo.motivo_do_hibernar)
    };
    Ok(Resultado {
        motivo,
        reiniciar: reiniciou == Some(false),
        modo_aplicado: opcoes.modo != Modo::Nada
            && desejo.motivo_do_modo.is_none()
            && !modo_falhou,
        devolucao_pendente,
    })
}

/// Deixa o Windows como as opções pedem: devolve o que não é mais pedido e aplica o que falta. Pode repetir à vontade
/// e continuar de onde parou.
pub fn conferir(s: &mut dyn Sistema, opcoes: Opcoes) -> Estado {
    let mut avisos = Vec::new();
    let resultado = match tentar(s, opcoes, &mut avisos) {
        Ok(resultado) => resultado,
        Err(err) => {
            avisos.push(err.to_string());
            Resultado {
                motivo: Some(MOTIVO_ERRO),
                // Parou no meio com tudo desmarcado: não dá para dizer que tudo voltou.
                devolucao_pendente: opcoes.vazias(),
                ..Default::default()
            }
        }
    };
    let motivo = resultado.motivo.filter(|_| !opcoes.vazias());
    let situacao = if opcoes.vazias() {
        "nenhum"
    } else if motivo.is_some() {
        "falhou"
    } else if resultado.reiniciar {
        "reiniciar"
    } else {
        "aplicado"
    };
    Estado {
        opcoes,
        situacao,
        motivo,
        reiniciar: resultado.reiniciar,
        modo_aplicado: resultado.modo_aplicado,
        devolucao_pendente: resultado.devolucao_pendente,
        avisos,
    }
}

/// Na desinstalação. Sem nada preparado, não toca em nada.
pub fn devolver_ao_desinstalar(s: &mut dyn Sistema) -> Vec<String> {
    match s.guardados() {
        Ok(guardados) if guardados.is_empty() => return Vec::new(),
        Ok(_) => {}
        Err(err) => return vec![err.to_string()],
    }
    let mut avisos = conferir(s, Opcoes::default()).avisos;
    if let Err(err) = s.guardar(MARCA_DESINSTALADO, "1") {
        avisos.push(err.to_string());
    }
    avisos
}

/// O programa foi desinstalado e instalado de novo? `true` uma vez só: as opções antigas têm de ser esquecidas.
pub fn veio_de_desinstalacao(s: &mut dyn Sistema) -> bool {
    let marcado = s
        .guardados()
        .map_or(false, |g| g.iter().any(|(nome, _)| nome == MARCA_DESINSTALADO));
    marcado && s.esquecer(MARCA_DESINSTALADO).is_ok()
}

// ── Fabricante, modelo e BIOS ───────────────────────────────────────────────────────────────

pub const BIOS_OK: &str = "ok";
pub const BIOS_AJUSTAR: &str = "ajustar";
pub const BIOS_DESCONHECIDA: &str = "desconhecida";
const MAX_NOME: usize = 60;

/// Uma linha, sem caracteres de controle e com até 60 caracteres.
pub fn limpar_nome(texto: &str) -> String {
    let texto: String = texto
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let texto = texto.split_whitespace().collect::<Vec<_>>().join(" ");
    texto
        .chars()
        .take(MAX_NOME)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// O texto que a fábrica esqueceu de preencher.
fn generico(texto: &str) -> bool {
    let texto = texto.to_lowercase();
    texto.contains("o.e.m")
        || matches!(
            texto.as_str(),
            "" | "oem"
                | "system manufacturer"
                | "system product name"
                | "system name"
                | "default string"
                | "not applicable"
                | "not specified"
                | "none"
                | "unknown"
                | "n/a"
        )
}

/// Fabricante e modelo do computador ou, quando vierem genéricos, os da placa-mãe.
pub fn fabricante_e_modelo(computador: [&str; 2], placa_mae: [&str; 2]) -> (String, String) {
    let escolher = |i: usize| {
        let (nome, reserva) = (limpar_nome(computador[i]), limpar_nome(placa_mae[i]));
        if !generico(&nome) {
            nome
        } else if !generico(&reserva) {
            reserva
        } else {
            String::new()
        }
    };
    (escolher(0), escolher(1))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marca {
    Dell,
    Hp,
    Lenovo,
}

impl Marca {
    pub fn do_fabricante(fabricante: &str) -> Option<Self> {
        let nome = fabricante.trim().to_lowercase();
        if nome.starts_with("dell") {
            Some(Self::Dell)
        } else if nome == "hp" || nome.starts_with("hp ") || nome.starts_with("hewlett-packard") {
            Some(Self::Hp)
        } else if nome.starts_with("lenovo") {
            Some(Self::Lenovo)
        } else {
            None
        }
    }
}

/// `itens`: nome e valor de cada opção da BIOS. Na Lenovo os dois vêm juntos no valor (`WakeOnLAN,Enable;...`).
/// Uma opção desligada basta para pedir o ajuste; um valor não entendido, para não afirmar nada.
pub fn interpretar_bios(marca: Marca, itens: &[(String, String)]) -> &'static str {
    let mut achou = false;
    let mut duvida = false;
    for (nome, valor) in itens {
        let (nome, valor) = match marca {
            Marca::Lenovo => {
                let atual = valor.split(';').next().unwrap_or_default();
                atual.split_once(',').unwrap_or((atual, ""))
            }
            _ => (nome.as_str(), valor.as_str()),
        };
        let nome = so_letras(nome);
        let da_rede = match marca {
            Marca::Dell | Marca::Lenovo => nome == "wakeonlan",
            // "Wake On LAN Power-on Password Policy" é outra opção.
            Marca::Hp => nome.ends_with("wakeonlan"),
        };
        if !da_rede {
            continue;
        }
        achou = true;
        match (marca, so_letras(valor).as_str()) {
            (_, "disabled" | "disable" | "off") => return BIOS_AJUSTAR,
            // Só pela rede sem fio: por cabo não liga.
            (Marca::Dell, "wlanonly") => return BIOS_AJUSTAR,
            (_, "enabled" | "enable") => {}
            (Marca::Dell, "lanonly" | "lanwlan" | "lanwithpxeboot") => {}
            (
                Marca::Hp,
                "boottoharddrive" | "boottonetwork" | "followbootorder" | "boottonormalbootorder",
            ) => {}
            (Marca::Lenovo, "primary" | "automatic" | "aconly" | "acandbattery") => {}
            _ => duvida = true,
        }
    }
    if achou && !duvida {
        BIOS_OK
    } else {
        BIOS_DESCONHECIDA
    }
}

fn so_letras(texto: &str) -> String {
    texto
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// O campo `mf_prep` do cadastro.
pub fn cadastro(estado: &Estado, bios: &str, fabricante: &str, modelo: &str) -> Value {
    json!({
        "modo": estado.opcoes.modo.texto(),
        "hibernar": estado.opcoes.hibernar,
        "situacao": estado.situacao,
        "motivo": estado.motivo,
        "bios": bios,
        "fabricante": fabricante,
        "modelo": modelo,
    })
}
