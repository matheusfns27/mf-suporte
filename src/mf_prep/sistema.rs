// MF Suporte (r17): o `Sistema` de verdade. Toda chave, GUID e nome de valor é constante daqui; do que está guardado
// só se aproveita o GUID da placa ou do plano, já conferido, e só para achar o que o próprio Windows lista.
use super::regras::{
    guid_valido, placa_de_cabo, Ajuste, Alvo, CampoPlaca, DadosPlaca, Falha, Sistema, Valor,
};
use std::{
    io,
    ptr::null_mut,
    time::{SystemTime, UNIX_EPOCH},
};
use winapi::{
    ctypes::c_void,
    um::{
        cfgmgr32::CM_Locate_DevNodeW,
        sysinfoapi::GetTickCount64,
        winbase::{GetSystemPowerStatus, LocalFree, SYSTEM_POWER_STATUS},
    },
};
use winreg::{enums::*, RegKey};

const CHAVE_PLACAS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";
const CHAVE_INICIO_RAPIDO: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Power";
const CHAVE_ENERGIA: &str = r"SYSTEM\CurrentControlSet\Control\Power";
const CHAVE_MENU: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\FlyoutMenuSettings";
const CHAVE_BIOS: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
/// Valores anteriores. Herda a permissão de `HKLM\SOFTWARE`: só administradores e o SYSTEM gravam.
const CHAVE_GUARDA: &str = r"SOFTWARE\MFSuporte\Preparo";

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}

// SUB_SLEEP, STANDBYIDLE, HIBERNATEIDLE, SUB_BUTTONS e PBUTTONACTION do Windows.
const GRUPO_SUSPENSAO: Guid = Guid {
    a: 0x238c9fa8,
    b: 0x0aad,
    c: 0x41ed,
    d: [0x83, 0xf4, 0x97, 0xbe, 0x24, 0x2c, 0x8f, 0x20],
};
const SUSPENDER_DEPOIS: Guid = Guid {
    a: 0x29f6c1db,
    b: 0x86da,
    c: 0x48c5,
    d: [0x9f, 0xdb, 0xf2, 0xb6, 0x7b, 0x1f, 0x44, 0xda],
};
const HIBERNAR_DEPOIS: Guid = Guid {
    a: 0x9d7815a6,
    b: 0x7ee4,
    c: 0x497e,
    d: [0x88, 0x88, 0x51, 0x5a, 0x05, 0xf0, 0x23, 0x64],
};
const GRUPO_BOTOES: Guid = Guid {
    a: 0x4f971e89,
    b: 0xeebd,
    c: 0x4455,
    d: [0xa8, 0xde, 0x9e, 0x59, 0x04, 0x0e, 0x73, 0x47],
};
const BOTAO_LIGAR: Guid = Guid {
    a: 0x7648efa3,
    b: 0xdd9c,
    c: 0x4e3e,
    d: [0xb5, 0x66, 0x50, 0xf9, 0x29, 0x38, 0x62, 0x80],
};

// API de energia do Windows. Devolvem o código do erro (0 = certo).
#[link(name = "powrprof")]
extern "system" {
    fn PowerGetActiveScheme(raiz: *mut c_void, plano: *mut *mut Guid) -> u32;
    fn PowerSetActiveScheme(raiz: *mut c_void, plano: *const Guid) -> u32;
    fn PowerReadACValueIndex(
        raiz: *mut c_void,
        plano: *const Guid,
        grupo: *const Guid,
        ajuste: *const Guid,
        valor: *mut u32,
    ) -> u32;
    fn PowerReadDCValueIndex(
        raiz: *mut c_void,
        plano: *const Guid,
        grupo: *const Guid,
        ajuste: *const Guid,
        valor: *mut u32,
    ) -> u32;
    fn PowerWriteACValueIndex(
        raiz: *mut c_void,
        plano: *const Guid,
        grupo: *const Guid,
        ajuste: *const Guid,
        valor: u32,
    ) -> u32;
    fn PowerWriteDCValueIndex(
        raiz: *mut c_void,
        plano: *const Guid,
        grupo: *const Guid,
        ajuste: *const Guid,
        valor: u32,
    ) -> u32;
    /// O Windows aceita hibernar agora: tem suporte (S4) e o arquivo de hibernação existe.
    fn IsPwrHibernateAllowed() -> u8;
}

const ERRO_NAO_ENCONTRADO: u32 = 2;

impl Guid {
    /// De `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`.
    fn ler(texto: &str) -> Option<Self> {
        if !guid_valido(texto) {
            return None;
        }
        let hex = |de: usize, ate: usize| u64::from_str_radix(&texto[de..ate], 16).ok();
        let mut d = [0u8; 8];
        for (i, posicao) in [20, 22, 25, 27, 29, 31, 33, 35].into_iter().enumerate() {
            d[i] = hex(posicao, posicao + 2)? as u8;
        }
        Some(Self {
            a: hex(1, 9)? as u32,
            b: hex(10, 14)? as u16,
            c: hex(15, 19)? as u16,
            d,
        })
    }

    fn texto(&self) -> String {
        let d = &self.d;
        format!(
            "{{{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
            self.a, self.b, self.c, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
        )
    }
}

fn erro_do_registro(err: io::Error) -> Falha {
    Falha::Erro(format!("registro do Windows: {err}"))
}

fn erro_de_energia(codigo: u32) -> Falha {
    if codigo == ERRO_NAO_ENCONTRADO {
        Falha::Sumiu
    } else {
        Falha::Erro(format!("plano de energia: erro {codigo}"))
    }
}

fn local() -> RegKey {
    RegKey::predef(HKEY_LOCAL_MACHINE)
}

fn ler_valor(chave: &RegKey, nome: &str) -> io::Result<Option<Valor>> {
    match chave.get_value::<u32, _>(nome) {
        Ok(numero) => return Ok(Some(Valor::Numero(numero))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        // Existe, mas não é número.
        Err(_) => {}
    }
    chave
        .get_value::<String, _>(nome)
        .map(|texto| Some(Valor::Texto(texto)))
}

fn numero(chave: &RegKey, nome: &str) -> Option<u32> {
    chave.get_value::<u32, _>(nome).ok()
}

fn texto(chave: &RegKey, nome: &str) -> String {
    chave.get_value::<String, _>(nome).unwrap_or_default()
}

/// As placas de cabo que a classe de rede lista: nome da subchave (`0002`) e dados. Inclui as que já saíram do
/// computador, para poder devolver o que era delas.
fn listar_placas() -> Result<Vec<(String, DadosPlaca)>, Falha> {
    let classe = local()
        .open_subkey_with_flags(CHAVE_PLACAS, KEY_READ)
        .map_err(erro_do_registro)?;
    let mut placas = Vec::new();
    for nome in classe.enum_keys().flatten() {
        if nome.len() != 4 || !nome.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(chave) = classe.open_subkey_with_flags(&nome, KEY_READ) else {
            continue;
        };
        let dados = DadosPlaca {
            guid: texto(&chave, "NetCfgInstanceId"),
            tipo: numero(&chave, "*IfType"),
            midia: numero(&chave, "*MediaType"),
            midia_fisica: numero(&chave, "*PhysicalMediaType"),
            caracteristicas: numero(&chave, "Characteristics"),
            dispositivo: texto(&chave, "DeviceInstanceID"),
        };
        if placa_de_cabo(&dados) {
            placas.push((nome, dados));
        }
    }
    Ok(placas)
}

/// Está no computador agora? A chave da classe continua lá depois de trocar a placa.
fn presente(dispositivo: &str) -> bool {
    let mut id: Vec<u16> = dispositivo.encode_utf16().chain(Some(0)).collect();
    let mut no = 0;
    // 0 = CR_SUCCESS; a opção 0 (normal) só acha o que está presente.
    unsafe { CM_Locate_DevNodeW(&mut no, id.as_mut_ptr(), 0) == 0 }
}

/// A chave da placa, conferida de novo como placa de cabo física.
fn abrir_placa(guid: &str, permissao: u32) -> Result<RegKey, Falha> {
    let (nome, _) = listar_placas()?
        .into_iter()
        .find(|(_, dados)| dados.guid.eq_ignore_ascii_case(guid))
        .ok_or(Falha::Sumiu)?;
    local()
        .open_subkey_with_flags(format!("{CHAVE_PLACAS}\\{nome}"), permissao)
        .map_err(erro_do_registro)
}

/// Chave e nome do valor no registro. `None` para o plano de energia, que é pela API.
fn no_registro(alvo: &Alvo) -> Option<(Option<&'static str>, &'static str)> {
    match alvo {
        Alvo::InicioRapido => Some((Some(CHAVE_INICIO_RAPIDO), "HiberbootEnabled")),
        Alvo::Hibernacao => Some((Some(CHAVE_ENERGIA), "HibernateEnabled")),
        Alvo::MenuHibernar => Some((Some(CHAVE_MENU), "ShowHibernateOption")),
        Alvo::Placa { campo, .. } => Some((
            None,
            match campo {
                CampoPlaca::PacoteMagico => "*WakeOnMagicPacket",
                CampoPlaca::Padrao => "*WakeOnPattern",
                CampoPlaca::Energia => "PnPCapabilities",
            },
        )),
        Alvo::Energia { .. } => None,
    }
}

/// `None` se a chave ainda não existe (`FlyoutMenuSettings` só aparece depois do primeiro ajuste).
fn abrir(alvo: &Alvo, permissao: u32) -> Result<Option<(RegKey, &'static str)>, Falha> {
    let Some((chave, nome)) = no_registro(alvo) else {
        return Err(Falha::Erro("não fica no registro".to_owned()));
    };
    let aberta = match (chave, alvo) {
        (Some(chave), _) => match local().open_subkey_with_flags(chave, permissao) {
            Ok(aberta) => aberta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(erro_do_registro(err)),
        },
        (None, Alvo::Placa { guid, .. }) => abrir_placa(guid, permissao)?,
        (None, _) => return Err(Falha::Sumiu),
    };
    Ok(Some((aberta, nome)))
}

fn ajuste_de_energia(ajuste: Ajuste) -> (&'static Guid, &'static Guid) {
    match ajuste {
        Ajuste::Suspender => (&GRUPO_SUSPENSAO, &SUSPENDER_DEPOIS),
        Ajuste::HibernarDepois => (&GRUPO_SUSPENSAO, &HIBERNAR_DEPOIS),
        Ajuste::BotaoLigar => (&GRUPO_BOTOES, &BOTAO_LIGAR),
    }
}

fn plano_em_uso() -> Result<Guid, Falha> {
    let mut plano: *mut Guid = null_mut();
    let codigo = unsafe { PowerGetActiveScheme(null_mut(), &mut plano) };
    if codigo != 0 || plano.is_null() {
        return Err(Falha::Erro(format!("plano de energia: erro {codigo}")));
    }
    let copia = unsafe { *plano };
    unsafe { LocalFree(plano as *mut _) };
    Ok(copia)
}

pub struct Windows;

impl Sistema for Windows {
    fn placas(&self) -> Result<Vec<String>, Falha> {
        Ok(listar_placas()?
            .into_iter()
            .filter(|(_, dados)| presente(&dados.dispositivo))
            .map(|(_, dados)| dados.guid)
            .collect())
    }

    fn ler(&self, alvo: &Alvo) -> Result<Option<Valor>, Falha> {
        if let Alvo::Energia {
            plano,
            ajuste,
            bateria,
        } = alvo
        {
            let plano = Guid::ler(plano).ok_or(Falha::Sumiu)?;
            let (grupo, ajuste) = ajuste_de_energia(*ajuste);
            let mut valor = 0;
            let codigo = unsafe {
                if *bateria {
                    PowerReadDCValueIndex(null_mut(), &plano, grupo, ajuste, &mut valor)
                } else {
                    PowerReadACValueIndex(null_mut(), &plano, grupo, ajuste, &mut valor)
                }
            };
            return match codigo {
                0 => Ok(Some(Valor::Numero(valor))),
                ERRO_NAO_ENCONTRADO => Ok(None),
                outro => Err(erro_de_energia(outro)),
            };
        }
        match abrir(alvo, KEY_QUERY_VALUE)? {
            Some((chave, nome)) => ler_valor(&chave, nome).map_err(erro_do_registro),
            None => Ok(None),
        }
    }

    fn gravar(&mut self, alvo: &Alvo, valor: &Valor) -> Result<(), Falha> {
        if let Alvo::Energia {
            plano,
            ajuste,
            bateria,
        } = alvo
        {
            let Valor::Numero(valor) = valor else {
                return Err(Falha::Erro("plano de energia: valor que não é número".to_owned()));
            };
            let plano = Guid::ler(plano).ok_or(Falha::Sumiu)?;
            let (grupo, ajuste) = ajuste_de_energia(*ajuste);
            let codigo = unsafe {
                if *bateria {
                    PowerWriteDCValueIndex(null_mut(), &plano, grupo, ajuste, *valor)
                } else {
                    PowerWriteACValueIndex(null_mut(), &plano, grupo, ajuste, *valor)
                }
            };
            return if codigo == 0 {
                Ok(())
            } else {
                Err(erro_de_energia(codigo))
            };
        }
        let (chave, nome) = match abrir(alvo, KEY_SET_VALUE)? {
            Some(aberta) => aberta,
            None => {
                let Some((Some(chave), nome)) = no_registro(alvo) else {
                    return Err(Falha::Sumiu);
                };
                let (criada, _) = local()
                    .create_subkey_with_flags(chave, KEY_SET_VALUE)
                    .map_err(erro_do_registro)?;
                (criada, nome)
            }
        };
        match valor {
            Valor::Numero(numero) => chave.set_value(nome, numero),
            Valor::Texto(texto) => chave.set_value(nome, texto),
        }
        .map_err(erro_do_registro)
    }

    fn apagar(&mut self, alvo: &Alvo) -> Result<(), Falha> {
        // No plano de energia nada "não existia": não há o que apagar.
        if let Alvo::Energia { .. } = alvo {
            return Err(Falha::Sumiu);
        }
        let Some((chave, nome)) = abrir(alvo, KEY_SET_VALUE)? else {
            return Ok(());
        };
        match chave.delete_value(nome) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(erro_do_registro(err)),
            _ => Ok(()),
        }
    }

    fn plano_ativo(&self) -> Result<String, Falha> {
        plano_em_uso().map(|plano| plano.texto())
    }

    fn ativar_plano(&mut self) -> Result<(), Falha> {
        let plano = plano_em_uso()?;
        match unsafe { PowerSetActiveScheme(null_mut(), &plano) } {
            0 => Ok(()),
            codigo => Err(Falha::Erro(format!("plano de energia: erro {codigo}"))),
        }
    }

    fn pode_hibernar(&self) -> bool {
        unsafe { IsPwrHibernateAllowed() != 0 }
    }

    fn agora(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or_default()
    }

    fn ultimo_boot(&self) -> i64 {
        self.agora() - (unsafe { GetTickCount64() } / 1000) as i64
    }

    fn guardados(&self) -> Result<Vec<(String, String)>, Falha> {
        let chave = match local().open_subkey_with_flags(CHAVE_GUARDA, KEY_READ) {
            Ok(chave) => chave,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(erro_do_registro(err)),
        };
        let mut itens = Vec::new();
        for item in chave.enum_values() {
            let (nome, _) = item.map_err(erro_do_registro)?;
            // Outro tipo de valor vira texto vazio, que não passa na conferência.
            let guardado = texto(&chave, &nome);
            itens.push((nome, guardado));
        }
        Ok(itens)
    }

    fn guardar(&mut self, nome: &str, texto: &str) -> Result<(), Falha> {
        let (chave, _) = local()
            .create_subkey_with_flags(CHAVE_GUARDA, KEY_SET_VALUE)
            .map_err(erro_do_registro)?;
        chave.set_value(nome, &texto).map_err(erro_do_registro)
    }

    fn esquecer(&mut self, nome: &str) -> Result<(), Falha> {
        let chave = match local().open_subkey_with_flags(CHAVE_GUARDA, KEY_SET_VALUE) {
            Ok(chave) => chave,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(erro_do_registro(err)),
        };
        match chave.delete_value(nome) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(erro_do_registro(err)),
            _ => Ok(()),
        }
    }

    /// Só a chave `Preparo`: a de cima é também a do instalador.
    fn esquecer_tudo(&mut self) -> Result<(), Falha> {
        match local().delete_subkey(CHAVE_GUARDA) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(erro_do_registro(err)),
            _ => Ok(()),
        }
    }
}

/// Notebook (ou no-break ligado por USB, que o Windows trata igual).
pub fn tem_bateria() -> bool {
    const SEM_BATERIA: u8 = 128;
    const NAO_SABE: u8 = 255;
    let mut energia: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    let leu = unsafe { GetSystemPowerStatus(&mut energia) } != 0;
    leu && energia.BatteryFlag != NAO_SABE && energia.BatteryFlag & SEM_BATERIA == 0
}

/// Fabricante e modelo do computador e da placa-mãe. O número de série nem é lido.
pub fn identificacao() -> ([String; 2], [String; 2]) {
    let Ok(chave) = local().open_subkey_with_flags(CHAVE_BIOS, KEY_READ) else {
        return Default::default();
    };
    (
        [
            texto(&chave, "SystemManufacturer"),
            texto(&chave, "SystemProductName"),
        ],
        [
            texto(&chave, "BaseBoardManufacturer"),
            texto(&chave, "BaseBoardProduct"),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_vai_e_volta() {
        let texto = "{238c9fa8-0aad-41ed-83f4-97be242c8f20}";
        let guid = Guid::ler(texto).unwrap();
        assert_eq!(guid.texto(), texto);
        assert_eq!(guid.a, GRUPO_SUSPENSAO.a);
        assert_eq!(guid.b, GRUPO_SUSPENSAO.b);
        assert_eq!(guid.c, GRUPO_SUSPENSAO.c);
        assert_eq!(guid.d, GRUPO_SUSPENSAO.d);
        assert!(Guid::ler("238c9fa8-0aad-41ed-83f4-97be242c8f20").is_none());
        assert!(Guid::ler("").is_none());
    }

    /// Os GUIDs do Windows, na forma em que a documentação e o `powercfg /aliases` os mostram.
    #[test]
    fn guids_de_energia_sao_os_do_windows() {
        for (guid, texto) in [
            (SUSPENDER_DEPOIS, "{29f6c1db-86da-48c5-9fdb-f2b67b1f44da}"),
            (HIBERNAR_DEPOIS, "{9d7815a6-7ee4-497e-8888-515a05f02364}"),
            (GRUPO_BOTOES, "{4f971e89-eebd-4455-a8de-9e59040e7347}"),
            (BOTAO_LIGAR, "{7648efa3-dd9c-4e3e-b566-50f929386280}"),
        ] {
            assert_eq!(guid.texto(), texto);
        }
    }
}
