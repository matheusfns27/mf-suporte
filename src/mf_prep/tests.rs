// Testes do preparo do Windows com um sistema de mentira: nada aqui lê nem muda o registro ou a energia deste PC.
use super::regras::*;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const PLACA: &str = "{11111111-2222-3333-4444-555555555555}";
const PLACA_2: &str = "{66666666-7777-8888-9999-aaaaaaaaaaaa}";
const PLANO: &str = "{381b4222-f694-41f0-9685-ff5bb260df2e}";
const PLANO_2: &str = "{8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c}";
const BOOT: i64 = 1_000;

const LIGAR: Opcoes = Opcoes {
    modo: Modo::Ligar,
    hibernar: false,
};
const SEMPRE: Opcoes = Opcoes {
    modo: Modo::Sempre,
    hibernar: false,
};
const HIBERNAR: Opcoes = Opcoes {
    modo: Modo::Nada,
    hibernar: true,
};
const NADA: Opcoes = Opcoes {
    modo: Modo::Nada,
    hibernar: false,
};

#[derive(Clone)]
struct Falso {
    valores: BTreeMap<String, Valor>,
    /// Presentes no computador.
    placas: Vec<&'static str>,
    /// Placas e planos que o Windows ainda conhece.
    conhecidos: BTreeSet<&'static str>,
    plano: &'static str,
    guardados: BTreeMap<String, String>,
    pode_hibernar: bool,
    agora: i64,
    boot: i64,
    gravacoes: usize,
    ativacoes: usize,
    /// Este alvo dá erro ao gravar.
    com_defeito: Option<String>,
    plano_com_defeito: bool,
}

fn magico(guid: &str) -> Alvo {
    Alvo::Placa {
        guid: guid.to_owned(),
        campo: CampoPlaca::PacoteMagico,
    }
}

fn padrao(guid: &str) -> Alvo {
    Alvo::Placa {
        guid: guid.to_owned(),
        campo: CampoPlaca::Padrao,
    }
}

fn energia_da_placa(guid: &str) -> Alvo {
    Alvo::Placa {
        guid: guid.to_owned(),
        campo: CampoPlaca::Energia,
    }
}

fn plano(plano: &str, ajuste: Ajuste, bateria: bool) -> Alvo {
    Alvo::Energia {
        plano: plano.to_owned(),
        ajuste,
        bateria,
    }
}

fn texto(t: &str) -> Valor {
    Valor::Texto(t.to_owned())
}

impl Falso {
    /// Um computador comum: uma placa de cabo que acorda com qualquer pacote, Inicialização rápida ligada, suspende
    /// em 30 min e desliga no botão.
    fn novo() -> Self {
        let mut s = Self {
            valores: BTreeMap::new(),
            placas: vec![PLACA],
            conhecidos: BTreeSet::from([PLACA, PLANO, PLANO_2]),
            plano: PLANO,
            guardados: BTreeMap::new(),
            pode_hibernar: true,
            agora: 5_000,
            boot: BOOT,
            gravacoes: 0,
            ativacoes: 0,
            com_defeito: None,
            plano_com_defeito: false,
        };
        s.por(&magico(PLACA), texto("0"));
        s.por(&padrao(PLACA), texto("1"));
        s.por(&Alvo::InicioRapido, Valor::Numero(1));
        for p in [PLANO, PLANO_2] {
            s.por(&plano(p, Ajuste::Suspender, false), Valor::Numero(1_800));
            s.por(&plano(p, Ajuste::HibernarDepois, false), Valor::Numero(10_800));
            s.por(&plano(p, Ajuste::BotaoLigar, false), Valor::Numero(3));
            s.por(&plano(p, Ajuste::BotaoLigar, true), Valor::Numero(1));
        }
        s
    }

    fn por(&mut self, alvo: &Alvo, valor: Valor) {
        self.valores.insert(alvo.nome(), valor);
    }

    fn valor(&self, alvo: &Alvo) -> Option<&Valor> {
        self.valores.get(&alvo.nome())
    }

    fn existe(&self, alvo: &Alvo) -> Result<(), Falha> {
        let dono = match alvo {
            Alvo::Placa { guid, .. } => guid,
            Alvo::Energia { plano, .. } => plano,
            _ => return Ok(()),
        };
        if self.conhecidos.contains(dono.as_str()) {
            Ok(())
        } else {
            Err(Falha::Sumiu)
        }
    }

    fn reiniciar(&mut self) {
        self.agora += 1_000;
        self.boot = self.agora;
        self.agora += 60;
    }

    fn conferir(&mut self, opcoes: Opcoes) -> (&'static str, Option<&'static str>) {
        self.agora += 1;
        let estado = conferir(self, opcoes);
        assert_eq!(estado.opcoes, opcoes);
        (estado.situacao, estado.motivo)
    }
}

impl Sistema for Falso {
    fn placas(&self) -> Result<Vec<String>, Falha> {
        Ok(self.placas.iter().map(|p| (*p).to_owned()).collect())
    }

    fn ler(&self, alvo: &Alvo) -> Result<Option<Valor>, Falha> {
        self.existe(alvo)?;
        Ok(self.valor(alvo).cloned())
    }

    fn gravar(&mut self, alvo: &Alvo, valor: &Valor) -> Result<(), Falha> {
        self.existe(alvo)?;
        if self.com_defeito == Some(alvo.nome()) {
            return Err(Falha::Erro("acesso negado".to_owned()));
        }
        self.gravacoes += 1;
        self.por(alvo, valor.clone());
        Ok(())
    }

    fn apagar(&mut self, alvo: &Alvo) -> Result<(), Falha> {
        self.existe(alvo)?;
        self.gravacoes += 1;
        self.valores.remove(&alvo.nome());
        Ok(())
    }

    fn plano_ativo(&self) -> Result<String, Falha> {
        Ok(self.plano.to_owned())
    }

    fn ativar_plano(&mut self) -> Result<(), Falha> {
        if self.plano_com_defeito {
            return Err(Falha::Erro("acesso negado".to_owned()));
        }
        self.ativacoes += 1;
        Ok(())
    }

    fn pode_hibernar(&self) -> bool {
        self.pode_hibernar
    }

    fn agora(&self) -> i64 {
        self.agora
    }

    fn ultimo_boot(&self) -> i64 {
        self.boot
    }

    fn guardados(&self) -> Result<Vec<(String, String)>, Falha> {
        Ok(self.guardados.clone().into_iter().collect())
    }

    fn guardar(&mut self, nome: &str, texto: &str) -> Result<(), Falha> {
        self.guardados.insert(nome.to_owned(), texto.to_owned());
        Ok(())
    }

    fn esquecer(&mut self, nome: &str) -> Result<(), Falha> {
        self.guardados.remove(nome);
        Ok(())
    }

    fn esquecer_tudo(&mut self) -> Result<(), Falha> {
        self.guardados.clear();
        Ok(())
    }
}

#[test]
fn opcoes_invalidas_viram_vazio() {
    assert_eq!(Opcoes::ler("ligar", ""), LIGAR);
    assert_eq!(Opcoes::ler("sempre", ""), SEMPRE);
    assert_eq!(Opcoes::ler("", "Y"), HIBERNAR);
    for ruim in ["", "LIGAR", "ligar ", "Y", "1", "nada", "ligar;sempre"] {
        assert_eq!(Opcoes::ler(ruim, ""), NADA, "{ruim}");
    }
    for ruim in ["", "y", "N", "true", "1"] {
        assert_eq!(Opcoes::ler("", ruim), NADA, "{ruim}");
    }
    assert_eq!(LIGAR.modo.texto(), "ligar");
    assert_eq!(SEMPRE.modo.texto(), "sempre");
    assert_eq!(HIBERNAR.texto_hibernar(), "Y");
    assert_eq!((NADA.modo.texto(), NADA.texto_hibernar()), ("", ""));
}

#[test]
fn pedido_da_tela_muda_so_o_campo_que_veio() {
    let ambos = Opcoes {
        modo: Modo::Ligar,
        hibernar: true,
    };
    assert_eq!(NADA.com_pedido(PEDIDO_DA_INSTALACAO), Some(LIGAR));
    assert_eq!(LIGAR.com_pedido(r#"{"hibernar":true}"#), Some(ambos));
    assert_eq!(ambos.com_pedido(r#"{"modo":""}"#), Some(HIBERNAR));
    assert_eq!(ambos.com_pedido(r#"{"modo":"outro"}"#), Some(HIBERNAR));
    assert_eq!(ambos.com_pedido(r#"{"modo":5,"hibernar":"Y"}"#), Some(NADA));
    assert_eq!(ambos.com_pedido("{}"), Some(ambos));
    let grande = format!(r#"{{"modo":"{}"}}"#, "x".repeat(300));
    for ruim in ["", "ligar", "[]", "null", grande.as_str()] {
        assert_eq!(ambos.com_pedido(ruim), None, "{ruim}");
    }
}

#[test]
fn ligar_aplica_guarda_e_devolve() {
    let mut s = Falso::novo();
    let antes = s.valores.clone();
    assert_eq!(s.conferir(LIGAR), ("reiniciar", None));
    assert_eq!(s.valor(&magico(PLACA)), Some(&texto("1")));
    assert_eq!(s.valor(&padrao(PLACA)), Some(&texto("0")));
    assert_eq!(s.valor(&energia_da_placa(PLACA)), Some(&Valor::Numero(0x100)));
    assert_eq!(s.valor(&Alvo::InicioRapido), Some(&Valor::Numero(0)));
    // O plano de energia não entra neste modo.
    let suspender = plano(PLANO, Ajuste::Suspender, false);
    assert_eq!(s.valor(&suspender), Some(&Valor::Numero(1_800)));
    assert_eq!(s.ativacoes, 0);
    assert_eq!(s.guardados[&energia_da_placa(PLACA).nome()], "nao_existia");
    assert_eq!(s.guardados[&magico(PLACA).nome()], "t:0");
    assert_eq!(s.guardados[&Alvo::InicioRapido.nome()], "n:1");

    assert_eq!(s.conferir(NADA), ("nenhum", None));
    assert_eq!(s.valores, antes, "o que não existia foi apagado");
    assert!(s.guardados.is_empty());
}

#[test]
fn sempre_so_mexe_na_tomada_e_devolve() {
    let mut s = Falso::novo();
    let antes = s.valores.clone();
    assert_eq!(s.conferir(SEMPRE), ("reiniciar", None));
    for ajuste in [Ajuste::Suspender, Ajuste::HibernarDepois] {
        assert_eq!(s.valor(&plano(PLANO, ajuste, false)), Some(&Valor::Numero(0)));
    }
    assert_eq!(s.valor(&energia_da_placa(PLACA)), Some(&Valor::Numero(0x18)));
    assert_eq!(s.valor(&magico(PLACA)), Some(&texto("0")));
    assert_eq!(s.valor(&Alvo::InicioRapido), Some(&Valor::Numero(1)));
    assert!(s.guardados.keys().all(|nome| !nome.ends_with("|bateria")));
    assert_eq!(s.ativacoes, 1);
    assert_eq!(s.conferir(NADA), ("nenhum", None));
    assert_eq!(s.valores, antes);
    assert_eq!(s.ativacoes, 2);
}

#[test]
fn sempre_sem_placa_de_cabo_vale_na_hora() {
    let mut s = Falso::novo();
    s.placas.clear();
    assert_eq!(s.conferir(SEMPRE), ("aplicado", None));
}

#[test]
fn hibernar_aplica_e_devolve_na_tomada_e_na_bateria() {
    let mut s = Falso::novo();
    let antes = s.valores.clone();
    assert_eq!(s.conferir(HIBERNAR), ("aplicado", None));
    assert_eq!(s.valor(&Alvo::Hibernacao), Some(&Valor::Numero(1)));
    assert_eq!(s.valor(&Alvo::MenuHibernar), Some(&Valor::Numero(1)));
    for bateria in [false, true] {
        let botao = plano(PLANO, Ajuste::BotaoLigar, bateria);
        assert_eq!(s.valor(&botao), Some(&Valor::Numero(2)));
    }
    assert_eq!(s.conferir(NADA), ("nenhum", None));
    assert_eq!(s.valores, antes);
}

#[test]
fn sem_hibernacao_nao_muda_nada() {
    let mut s = Falso::novo();
    s.pode_hibernar = false;
    let antes = s.valores.clone();
    assert_eq!(s.conferir(HIBERNAR), ("falhou", Some("sem_hibernar")));
    assert_eq!(s.valores, antes);
    // O modo é aplicado mesmo assim, e o motivo continua à vista.
    let ambos = Opcoes {
        hibernar: true,
        ..LIGAR
    };
    assert_eq!(s.conferir(ambos), ("falhou", Some("sem_hibernar")));
    assert_eq!(s.valor(&magico(PLACA)), Some(&texto("1")));
}

#[test]
fn modo_aplicado_mesmo_sem_hibernar() {
    let mut s = Falso::novo();
    s.pode_hibernar = false;
    let ambos = Opcoes {
        hibernar: true,
        ..LIGAR
    };
    // (situação, motivo, reiniciar, modo aplicado)
    let ver = |s: &mut Falso, opcoes| {
        s.agora += 1;
        let e = conferir(s, opcoes);
        (e.situacao, e.motivo, e.reiniciar, e.modo_aplicado)
    };
    let sem_hibernar = Some(MOTIVO_SEM_HIBERNAR);
    assert_eq!(ver(&mut s, ambos), ("falhou", sem_hibernar, true, true));
    s.reiniciar();
    assert_eq!(ver(&mut s, ambos), ("falhou", sem_hibernar, false, true));
    // Só o hibernar pedido: não há modo aplicado (e a placa, devolvida, espera reiniciar).
    assert_eq!(ver(&mut s, HIBERNAR), ("falhou", sem_hibernar, true, false));
    assert_eq!(ver(&mut s, NADA), ("nenhum", None, false, false));
    assert_eq!(ver(&mut s, LIGAR), ("reiniciar", None, true, true));
}

#[test]
fn modo_nao_aplicado_quando_ele_falha() {
    let ambos = Opcoes {
        hibernar: true,
        ..LIGAR
    };
    // Sem placa de cabo e sem hibernar: vale o motivo do modo.
    let mut s = Falso::novo();
    s.pode_hibernar = false;
    s.placas.clear();
    let e = conferir(&mut s, ambos);
    assert_eq!((e.motivo, e.modo_aplicado), (Some(MOTIVO_SEM_CABO), false));
    // Erro no modo.
    let mut s = Falso::novo();
    s.com_defeito = Some(padrao(PLACA).nome());
    let e = conferir(&mut s, ambos);
    assert_eq!((e.motivo, e.modo_aplicado), (Some(MOTIVO_ERRO), false));
    assert!(e.reiniciar, "outra parte da placa já mudou");
    // Erro só no hibernar.
    let mut s = Falso::novo();
    s.com_defeito = Some(Alvo::Hibernacao.nome());
    let e = conferir(&mut s, ambos);
    assert_eq!((e.motivo, e.modo_aplicado), (Some(MOTIVO_ERRO), true));
}

#[test]
fn plano_que_nao_reativou_e_tentado_de_novo() {
    let mut s = Falso::novo();
    s.conferir(SEMPRE);
    s.plano_com_defeito = true;
    let e = conferir(&mut s, NADA);
    assert_eq!((e.situacao, e.devolucao_pendente), ("nenhum", true));
    assert!(!s.guardados.is_empty(), "ainda falta reativar o plano");
    s.plano_com_defeito = false;
    let ativacoes = s.ativacoes;
    assert!(!conferir(&mut s, NADA).devolucao_pendente);
    assert_eq!(s.ativacoes, ativacoes + 1);
    assert!(s.guardados.is_empty());
}

#[test]
fn devolucao_que_falhou_aparece() {
    let mut s = Falso::novo();
    assert!(!conferir(&mut s, LIGAR).devolucao_pendente);
    s.com_defeito = Some(magico(PLACA).nome());
    for _ in 0..2 {
        let e = conferir(&mut s, NADA);
        assert_eq!((e.situacao, e.motivo), ("nenhum", None));
        assert!(e.devolucao_pendente);
    }
    // Com outro modo pedido também.
    let e = conferir(&mut s, SEMPRE);
    assert_eq!((e.situacao, e.devolucao_pendente), ("falhou", true));
    s.com_defeito = None;
    assert!(!conferir(&mut s, NADA).devolucao_pendente);
    assert!(s.guardados.is_empty());

    // Falha ao aplicar não é devolução pendente.
    s.plano_com_defeito = true;
    let e = conferir(&mut s, SEMPRE);
    assert_eq!((e.situacao, e.devolucao_pendente), ("falhou", false));
}

#[test]
fn pedido_igual_so_tenta_de_novo_o_que_falhou() {
    let inicio = Instant::now();
    let em = |s| inicio + Duration::from_secs(s);
    let estado = |situacao, devolucao_pendente| Estado {
        situacao,
        devolucao_pendente,
        ..Default::default()
    };
    let mut i = Insistencia::default();
    assert!(!i.tentar(None, em(0)), "conferência em andamento");
    for situacao in ["nenhum", "aplicado", "reiniciar"] {
        assert!(!i.tentar(Some(&estado(situacao, false)), em(0)), "{situacao}");
    }
    assert!(i.tentar(Some(&estado("falhou", false)), em(0)));
    assert!(!i.tentar(Some(&estado("falhou", false)), em(9)));
    assert!(!i.tentar(Some(&estado("nenhum", true)), em(9)));
    assert!(i.tentar(Some(&estado("nenhum", true)), em(10)));
}

#[test]
fn insistir_deixa_a_tela_perguntando_de_novo() {
    let inicio = Instant::now();
    let mut c = Controle {
        estado: Some(Estado {
            situacao: "falhou",
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(c.insistir(inicio));
    // Pedido sem atender: a resposta à tela é "aplicando", e outro clique não soma outro pedido.
    assert_eq!((c.pedido, c.atendido), (1, 0));
    let depois = inicio + Duration::from_secs(30);
    assert!(!c.insistir(depois));
    c.atendido = c.pedido;
    assert!(c.insistir(depois));
}

#[test]
fn trocar_de_modo_devolve_o_primeiro_e_guarda_o_original() {
    let mut s = Falso::novo();
    s.por(&energia_da_placa(PLACA), Valor::Numero(0x10));
    let antes = s.valores.clone();
    let mut so_sempre = s.clone();
    s.conferir(LIGAR);
    assert_eq!(s.conferir(SEMPRE), ("reiniciar", None));
    so_sempre.conferir(SEMPRE);
    assert_eq!(s.valores, so_sempre.valores, "nada do outro modo ficou");
    assert_eq!(s.guardados[&energia_da_placa(PLACA).nome()], "n:16");
    s.conferir(LIGAR);
    s.conferir(NADA);
    assert_eq!(s.valores, antes);
    assert!(s.guardados.is_empty());
}

#[test]
fn desligar_uma_opcao_nao_desfaz_a_outra() {
    let mut s = Falso::novo();
    let ambos = Opcoes {
        hibernar: true,
        ..LIGAR
    };
    s.conferir(ambos);
    s.conferir(LIGAR);
    assert_eq!(s.valor(&magico(PLACA)), Some(&texto("1")));
    let botao = plano(PLANO, Ajuste::BotaoLigar, false);
    assert_eq!(s.valor(&botao), Some(&Valor::Numero(3)));
}

#[test]
fn reaplicar_nao_sobrescreve_o_guardado() {
    let mut s = Falso::novo();
    s.conferir(LIGAR);
    let gravacoes = s.gravacoes;
    s.conferir(LIGAR);
    assert_eq!(s.gravacoes, gravacoes, "nada a mudar, nada gravado");
    // Alguém desfez à mão: aplica de novo e o guardado continua o primeiro.
    s.por(&energia_da_placa(PLACA), Valor::Numero(0x10));
    s.por(&Alvo::InicioRapido, Valor::Numero(1));
    s.conferir(LIGAR);
    assert_eq!(s.valor(&energia_da_placa(PLACA)), Some(&Valor::Numero(0x100)));
    assert_eq!(s.valor(&Alvo::InicioRapido), Some(&Valor::Numero(0)));
    assert_eq!(s.guardados[&energia_da_placa(PLACA).nome()], "nao_existia");
    s.conferir(NADA);
    assert_eq!(s.valor(&energia_da_placa(PLACA)), None);
}

#[test]
fn guardado_invalido_nao_e_devolvido() {
    let bom = energia_da_placa(PLACA).nome();
    for (nome, valor) in [
        (bom.as_str(), "n:4294967296"),
        (bom.as_str(), "n:65536"),
        (bom.as_str(), "t:0"),
        (bom.as_str(), ""),
        (magico(PLACA).nome().as_str(), "t:calc.exe"),
        (magico(PLACA).nome().as_str(), "nao_existia"),
        ("inicio_rapido", "n:2"),
        ("inicio_rapido", "t:1"),
        ("menu_hibernar", "n:-1"),
        (r"placa|..\..\outra|energia", "n:0"),
        ("placa|{11111111-2222-3333-4444-555555555555}|Imagem", "n:0"),
        ("plano|{381b4222-f694-41f0-9685-ff5bb260df2e}|suspender|bateria", "n:0"),
        ("plano|{381b4222-f694-41f0-9685-ff5bb260df2e}|botao|tomada", "n:9"),
        ("plano|{381b4222-f694-41f0-9685-ff5bb260df2e}|botao|tomada", "nao_existia"),
        ("outro", "n:0"),
        ("", "n:0"),
    ] {
        let mut s = Falso::novo();
        let antes = s.valores.clone();
        s.guardados.insert(nome.to_owned(), valor.to_owned());
        let estado = conferir(&mut s, NADA);
        assert_eq!(estado.situacao, "nenhum");
        assert_eq!(estado.avisos.len(), 1, "{nome} {valor}");
        assert_eq!(s.valores, antes, "{nome} {valor}");
        assert_eq!(s.gravacoes, 0);
        assert!(s.guardados.is_empty());
    }
}

#[test]
fn valor_atual_desconhecido_nao_e_mudado() {
    let mut s = Falso::novo();
    // Não daria para devolver: fica como está.
    s.por(&energia_da_placa(PLACA), texto("estranho"));
    assert_eq!(s.conferir(LIGAR), ("falhou", Some("erro")));
    assert_eq!(s.valor(&energia_da_placa(PLACA)), Some(&texto("estranho")));
}

#[test]
fn placa_que_nao_existe_mais_e_esquecida() {
    let mut s = Falso::novo();
    s.conferir(LIGAR);
    s.placas.clear();
    s.conhecidos.remove(PLACA);
    assert_eq!(s.conferir(NADA), ("nenhum", None));
    assert_eq!(s.valor(&Alvo::InicioRapido), Some(&Valor::Numero(1)));
    assert!(s.guardados.is_empty());
}

#[test]
fn sem_cabo_nao_muda_nada() {
    let mut s = Falso::novo();
    s.placas.clear();
    let antes = s.valores.clone();
    assert_eq!(s.conferir(LIGAR), ("falhou", Some("sem_cabo")));
    assert_eq!(s.valores, antes);
}

#[test]
fn placa_sem_a_funcao_fica_de_fora() {
    let mut s = Falso::novo();
    s.valores.remove(&magico(PLACA).nome());
    let antes = s.valores.clone();
    assert_eq!(s.conferir(LIGAR), ("falhou", Some("sem_funcao")));
    assert_eq!(s.valores, antes);
    // Com outra placa que tem, só ela muda. Sem `*WakeOnPattern` no driver, ele não é criado.
    s.placas.push(PLACA_2);
    s.conhecidos.insert(PLACA_2);
    s.por(&magico(PLACA_2), Valor::Numero(0));
    assert_eq!(s.conferir(LIGAR), ("reiniciar", None));
    assert_eq!(s.valor(&energia_da_placa(PLACA)), None);
    assert_eq!(s.valor(&magico(PLACA_2)), Some(&Valor::Numero(1)));
    assert_eq!(s.valor(&padrao(PLACA_2)), None);
}

#[test]
fn so_vale_depois_de_reiniciar() {
    let mut s = Falso::novo();
    assert_eq!(s.conferir(LIGAR), ("reiniciar", None));
    assert_eq!(s.conferir(LIGAR), ("reiniciar", None));
    s.reiniciar();
    assert_eq!(s.conferir(LIGAR), ("aplicado", None));
    assert_eq!(s.conferir(LIGAR), ("aplicado", None));
    // Trocar de modo mexe na placa outra vez.
    assert_eq!(s.conferir(SEMPRE), ("reiniciar", None));
    s.reiniciar();
    assert_eq!(s.conferir(SEMPRE), ("aplicado", None));
}

#[test]
fn placa_que_ja_estava_certa_nao_pede_para_reiniciar() {
    let mut s = Falso::novo();
    s.por(&magico(PLACA), texto("1"));
    s.por(&padrao(PLACA), texto("0"));
    s.por(&energia_da_placa(PLACA), Valor::Numero(0x100));
    assert_eq!(s.conferir(LIGAR), ("aplicado", None));
}

#[test]
fn erro_no_meio_continua_na_proxima_conferencia() {
    let mut s = Falso::novo();
    let antes = s.valores.clone();
    s.com_defeito = Some(padrao(PLACA).nome());
    assert_eq!(s.conferir(LIGAR), ("falhou", Some("erro")));
    s.com_defeito = None;
    assert_eq!(s.conferir(LIGAR), ("reiniciar", None));
    // Ao devolver, o que falhou continua guardado até dar certo.
    s.com_defeito = Some(magico(PLACA).nome());
    assert_eq!(s.conferir(NADA), ("nenhum", None));
    assert_eq!(s.guardados[&magico(PLACA).nome()], "t:0");
    s.com_defeito = None;
    s.conferir(NADA);
    assert_eq!(s.valores, antes);
    assert!(s.guardados.is_empty());
}

#[test]
fn plano_de_energia_trocado_acompanha_e_devolve_o_antigo() {
    let mut s = Falso::novo();
    let antes = s.valores.clone();
    s.conferir(SEMPRE);
    s.plano = PLANO_2;
    s.conferir(SEMPRE);
    let suspender = |p| plano(p, Ajuste::Suspender, false);
    assert_eq!(s.valor(&suspender(PLANO)), Some(&Valor::Numero(1_800)));
    assert_eq!(s.valor(&suspender(PLANO_2)), Some(&Valor::Numero(0)));
    s.conferir(NADA);
    assert_eq!(s.valores, antes);
}

#[test]
fn desinstalar_devolve_e_a_instalacao_nova_comeca_desmarcada() {
    let mut s = Falso::novo();
    let antes = s.valores.clone();
    // Nada preparado: nem a chave é criada.
    assert!(regras::devolver_ao_desinstalar(&mut s).is_empty());
    assert!(s.guardados.is_empty());

    s.conferir(LIGAR);
    assert!(regras::devolver_ao_desinstalar(&mut s).is_empty());
    assert_eq!(s.valores, antes);
    assert!(veio_de_desinstalacao(&mut s));
    assert!(!veio_de_desinstalacao(&mut s), "uma vez só");
    assert_eq!(s.conferir(NADA), ("nenhum", None));

    // Opção marcada que não deu para aplicar também é esquecida.
    s.placas.clear();
    s.conferir(LIGAR);
    regras::devolver_ao_desinstalar(&mut s);
    assert!(veio_de_desinstalacao(&mut s));
}

#[test]
fn nome_do_alvo_vai_e_volta() {
    for alvo in [
        Alvo::InicioRapido,
        Alvo::Hibernacao,
        Alvo::MenuHibernar,
        magico(PLACA),
        padrao(PLACA),
        energia_da_placa(PLACA),
        plano(PLANO, Ajuste::Suspender, false),
        plano(PLANO, Ajuste::HibernarDepois, false),
        plano(PLANO, Ajuste::BotaoLigar, false),
        plano(PLANO, Ajuste::BotaoLigar, true),
    ] {
        assert_eq!(Alvo::ler(&alvo.nome()), Some(alvo));
    }
}

#[test]
fn so_placa_de_cabo_fisica() {
    let cabo = DadosPlaca {
        guid: PLACA.to_owned(),
        tipo: Some(6),
        midia: Some(0),
        midia_fisica: Some(14),
        caracteristicas: Some(0x84),
        dispositivo: r"PCI\VEN_0000&DEV_0000\0".to_owned(),
    };
    assert!(placa_de_cabo(&cabo));
    let usb = DadosPlaca {
        dispositivo: r"USB\VID_0000&PID_0000\0".to_owned(),
        ..cabo.clone()
    };
    assert!(placa_de_cabo(&usb));
    for (qual, placa) in [
        ("vazia", DadosPlaca::default()),
        ("wi-fi", DadosPlaca { tipo: Some(71), midia: Some(16), midia_fisica: Some(9), ..cabo.clone() }),
        ("bluetooth", DadosPlaca { midia_fisica: Some(10), ..cabo.clone() }),
        ("depuração do Windows", DadosPlaca { caracteristicas: Some(0x9), dispositivo: r"ROOT\KDNIC\0000".to_owned(), ..cabo.clone() }),
        ("vpn", DadosPlaca { dispositivo: r"ROOT\NET\0000".to_owned(), ..cabo.clone() }),
        ("virtual", DadosPlaca { caracteristicas: Some(0x5), ..cabo.clone() }),
        ("guid ruim", DadosPlaca { guid: "0002".to_owned(), ..cabo.clone() }),
    ] {
        assert!(!placa_de_cabo(&placa), "{qual}");
    }
}

fn bios(marca: Marca, itens: &[(&str, &str)]) -> &'static str {
    let itens: Vec<(String, String)> = itens
        .iter()
        .map(|(nome, valor)| ((*nome).to_owned(), (*valor).to_owned()))
        .collect();
    interpretar_bios(marca, &itens)
}

#[test]
fn bios_da_dell() {
    for (valor, esperado) in [
        ("LanOnly", BIOS_OK),
        ("LanWlan", BIOS_OK),
        ("LanWithPxeBoot", BIOS_OK),
        ("Disabled", BIOS_AJUSTAR),
        ("WlanOnly", BIOS_AJUSTAR),
        ("", BIOS_DESCONHECIDA),
        ("7", BIOS_DESCONHECIDA),
    ] {
        assert_eq!(bios(Marca::Dell, &[("WakeOnLan", valor)]), esperado, "{valor}");
    }
    assert_eq!(bios(Marca::Dell, &[]), BIOS_DESCONHECIDA);
    assert_eq!(bios(Marca::Dell, &[("Outra", "Disabled")]), BIOS_DESCONHECIDA);
}

#[test]
fn bios_da_hp() {
    for (valor, esperado) in [
        ("Boot to Hard Drive", BIOS_OK),
        ("Boot to Network", BIOS_OK),
        ("Enable", BIOS_OK),
        ("Disabled", BIOS_AJUSTAR),
        ("Disable", BIOS_AJUSTAR),
        ("Outro valor", BIOS_DESCONHECIDA),
    ] {
        assert_eq!(bios(Marca::Hp, &[("Wake On LAN", valor)]), esperado, "{valor}");
    }
    // Uma das duas desligada: ajustar. A da senha não conta.
    let senha = ("Wake On LAN Power-on Password Policy", "Disable");
    let normal = ("Wake On LAN", "Boot to Hard Drive");
    assert_eq!(bios(Marca::Hp, &[senha]), BIOS_DESCONHECIDA);
    assert_eq!(bios(Marca::Hp, &[normal, senha]), BIOS_OK);
    assert_eq!(
        bios(Marca::Hp, &[normal, ("S4/S5 Wake on LAN", "Disable")]),
        BIOS_AJUSTAR
    );
}

#[test]
fn bios_da_lenovo() {
    for (valor, esperado) in [
        ("WakeOnLAN,Enable", BIOS_OK),
        ("WakeOnLAN,ACOnly", BIOS_OK),
        ("Wake on LAN,Primary;[Optional:Disabled,Primary,Automatic]", BIOS_OK),
        ("Wake on LAN,Disabled;[Optional:Disabled,Primary,Automatic]", BIOS_AJUSTAR),
        ("WakeOnLAN,Disable", BIOS_AJUSTAR),
        ("WakeOnLAN", BIOS_DESCONHECIDA),
        ("WakeOnLAN,Estranho", BIOS_DESCONHECIDA),
        ("WakeOnLANDock,Disable", BIOS_DESCONHECIDA),
    ] {
        assert_eq!(bios(Marca::Lenovo, &[("", valor)]), esperado, "{valor}");
    }
    let itens = [("", "USBBIOSSupport,Disable"), ("", "WakeOnLANDock,Disable"), ("", "WakeOnLAN,Enable")];
    assert_eq!(bios(Marca::Lenovo, &itens), BIOS_OK);
}

#[test]
fn bios_so_nas_tres_marcas() {
    for (nome, marca) in [
        ("Dell Inc.", Some(Marca::Dell)),
        ("HP", Some(Marca::Hp)),
        ("Hewlett-Packard", Some(Marca::Hp)),
        ("LENOVO", Some(Marca::Lenovo)),
        ("Gigabyte Technology Co., Ltd.", None),
        ("HPX", None),
        ("", None),
    ] {
        assert_eq!(Marca::do_fabricante(nome), marca, "{nome}");
    }
}

#[test]
fn fabricante_e_modelo_curtos_e_da_placa_mae_quando_generico() {
    let placa_mae = ["Gigabyte Technology Co., Ltd.", "B550M DS3H"];
    let da_placa = ("Gigabyte Technology Co., Ltd.".to_owned(), "B550M DS3H".to_owned());
    for generico in ["", "To Be Filled By O.E.M.", "System manufacturer", "Default string", " \r\n"] {
        assert_eq!(fabricante_e_modelo([generico, generico], placa_mae), da_placa, "{generico}");
    }
    assert_eq!(
        fabricante_e_modelo(["Dell Inc.", "OptiPlex\t7010\u{0}"], placa_mae),
        ("Dell Inc.".to_owned(), "OptiPlex 7010".to_owned())
    );
    assert_eq!(fabricante_e_modelo(["", ""], ["None", ""]), (String::new(), String::new()));
    assert_eq!(limpar_nome(&"ã".repeat(200)).chars().count(), 60);
}

#[test]
fn preparo_identico_ao_contrato() {
    let estado = Estado {
        opcoes: LIGAR,
        situacao: "reiniciar",
        ..Default::default()
    };
    assert_eq!(
        cadastro(&estado, "desconhecida", "Gigabyte Technology Co., Ltd.", "B550M DS3H"),
        json!({
            "modo": "ligar", "hibernar": false, "situacao": "reiniciar", "motivo": null,
            "bios": "desconhecida", "fabricante": "Gigabyte Technology Co., Ltd.", "modelo": "B550M DS3H",
        })
    );
    let falhou = Estado {
        opcoes: HIBERNAR,
        situacao: "falhou",
        motivo: Some(MOTIVO_SEM_HIBERNAR),
        ..Default::default()
    };
    let campo = cadastro(&falhou, "ok", "", "");
    assert_eq!(campo["modo"], "");
    assert_eq!(campo["hibernar"], true);
    assert_eq!(campo["motivo"], "sem_hibernar");
}

#[test]
fn cadastro_so_e_reenviado_quando_muda() {
    let mut c = Controle::default();
    let estado = Estado {
        opcoes: LIGAR,
        situacao: "reiniciar",
        ..Default::default()
    };
    assert_eq!(c.cadastro(), None);
    c.mudar(|c| c.estado = Some(estado.clone()));
    let agora = Instant::now();
    assert!(c.reenvio.sair(agora));
    c.mudar(|c| {
        c.estado = Some(Estado {
            avisos: vec!["só para o log".to_owned()],
            reiniciar: true,
            modo_aplicado: true,
            devolucao_pendente: true,
            ..estado.clone()
        })
    });
    let depois = agora + Duration::from_secs(60);
    assert!(!c.reenvio.sair(depois));
    c.mudar(|c| c.bios = BIOS_OK);
    assert!(c.reenvio.sair(depois));
}

#[test]
fn reenvio_no_maximo_um_por_minuto() {
    let mut r = Reenvio::default();
    let inicio = Instant::now();
    let em = |s| inicio + Duration::from_secs(s);
    assert!(!r.sair(em(0)), "nada mudou");
    r.anotar();
    assert!(r.sair(em(0)));
    for s in 1..60 {
        r.anotar();
        assert!(!r.sair(em(s)), "{s}");
    }
    // O que mudou no meio não se perde, e sai uma vez só.
    assert!(r.sair(em(60)));
    assert!(!r.sair(em(200)));
}

#[test]
fn pedido_igual_ao_atual_nao_muda_nada() {
    assert_eq!(Pedido::ler(LIGAR, r#"{"modo":"ligar"}"#), Pedido::Igual);
    assert_eq!(Pedido::ler(LIGAR, r#"{"hibernar":false}"#), Pedido::Igual);
    assert_eq!(Pedido::ler(NADA, r#"{"modo":"outro"}"#), Pedido::Igual);
    assert_eq!(Pedido::ler(LIGAR, "{}"), Pedido::Igual);
    assert_eq!(
        Pedido::ler(LIGAR, r#"{"modo":"sempre"}"#),
        Pedido::Mudar(SEMPRE)
    );
    assert_eq!(Pedido::ler(LIGAR, "ligar"), Pedido::Invalido);
}

#[test]
fn tela_pergunta_de_novo_enquanto_aplica() {
    assert_eq!(
        resposta(LIGAR, None, true),
        json!({
            "modo": "ligar", "hibernar": false, "aplicando": true, "situacao": null, "motivo": null,
            "reiniciar": false, "modo_aplicado": false, "devolucao_pendente": false, "bateria": true,
        })
    );
    let estado = Estado {
        opcoes: LIGAR,
        situacao: "falhou",
        motivo: Some(MOTIVO_SEM_CABO),
        ..Default::default()
    };
    let pronta = resposta(LIGAR, Some(&estado), false);
    assert_eq!(pronta["aplicando"], false);
    assert_eq!(pronta["situacao"], "falhou");
    assert_eq!(pronta["motivo"], "sem_cabo");
    let parcial = Estado {
        motivo: Some(MOTIVO_SEM_HIBERNAR),
        reiniciar: true,
        modo_aplicado: true,
        devolucao_pendente: true,
        ..estado
    };
    let pronta = resposta(LIGAR, Some(&parcial), false);
    assert_eq!(pronta["reiniciar"], true);
    assert_eq!(pronta["modo_aplicado"], true);
    assert_eq!(pronta["devolucao_pendente"], true);
    // Só para a tela: o cadastro continua com os 7 campos do contrato.
    let campo = cadastro(&parcial, BIOS_OK, "", "");
    assert_eq!(campo.as_object().map(|c| c.len()), Some(7));
}

#[test]
fn caixa_da_instalacao_so_com_o_nome_exato() {
    assert!(marcado_na_instalacao(" startmenu desktopicon mfpreparar"));
    for sem in ["", "desktopicon startmenu printer", "mfpreparar2", "mf-preparar"] {
        assert!(!marcado_na_instalacao(sem), "{sem}");
    }
    // Os outros nomes são procurados com `contains`.
    for outro in ["startmenu", "desktopicon", "printer"] {
        assert!(!MF_INSTALAR_PREPARADO.contains(outro) && !outro.contains(MF_INSTALAR_PREPARADO));
    }
}

#[test]
fn importacao_mantem_as_opcoes_do_servico() {
    let mapa = |itens: &[(&str, &str)]| -> HashMap<String, String> {
        itens
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    };
    let mut novas = mapa(&[(MF_OPTION_PREPARAR, "sempre"), ("outra", "1")]);
    manter_na_importacao(&mut novas, &mapa(&[(MF_OPTION_HIBERNAR, "Y")]));
    assert_eq!(novas, mapa(&[(MF_OPTION_HIBERNAR, "Y"), ("outra", "1")]));
}

/// Nenhuma resposta do painel muda as opções: nem como política, nem como campo solto do heartbeat ou do cadastro.
#[test]
fn resposta_do_painel_nao_muda_o_preparo() {
    use crate::hbbs_http::sync::{filter_config_options, StrategyOptions};
    assert!(!crate::common::MF_ACEITA_POLITICAS_DO_PAINEL);
    let ruim = json!({
        "mf-preparar": "sempre", "mf-hibernar": "Y", "mf_preparar": "sempre",
        "mf_prep": { "modo": "sempre", "hibernar": true },
        "strategy": { "config_options": { "mf-preparar": "sempre", "mf-hibernar": "Y", "enable-audio": "N" } },
    });
    // Mesmo se um dia as políticas forem aceitas, as duas chaves são barradas.
    let politica: StrategyOptions = serde_json::from_value(ruim["strategy"].clone()).unwrap();
    let mut mudancas = politica.config_options;
    filter_config_options(&mut mudancas);
    assert_eq!(
        mudancas,
        HashMap::from([("enable-audio".to_owned(), "N".to_owned())])
    );
    // Do painel, o contato só chama `prep_mudou` e `prep_pronto` daqui; quem muda é `receber`, chamado só pelo ipc.
    let contato = include_str!("../hbbs_http/sync.rs");
    let usos: Vec<&str> = contato
        .split("mf_prep::")
        .skip(1)
        .map(|resto| {
            let fim = resto
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(resto.len());
            &resto[..fim]
        })
        .collect();
    assert_eq!(
        usos,
        ["prep_mudou", "prep_pronto", "MF_OPTION_PREPARAR", "MF_OPTION_HIBERNAR"]
    );
    assert!(!contato.contains("\"mf-preparar\"") && !contato.contains("\"mf-hibernar\""));
}

/// O mapa inteiro de opções que a tela manda não muda o preparo: vale o que está no serviço.
#[test]
fn mapa_de_opcoes_da_tela_nao_muda_o_preparo() {
    let mut mapa = HashMap::from([
        (MF_OPTION_PREPARAR.to_owned(), "tela".to_owned()),
        (MF_OPTION_HIBERNAR.to_owned(), "tela".to_owned()),
        ("enable-audio".to_owned(), "N".to_owned()),
    ]);
    crate::ipc::mf_keep_service_update_keys(&mut mapa);
    assert_eq!(mapa.get("enable-audio").map(String::as_str), Some("N"));
    for chave in [MF_OPTION_PREPARAR, MF_OPTION_HIBERNAR] {
        assert_ne!(mapa.get(chave).map(String::as_str), Some("tela"), "{chave}");
    }
}
