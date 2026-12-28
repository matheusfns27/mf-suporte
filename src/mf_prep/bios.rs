// MF Suporte (r17): lê, pelo WMI do próprio fabricante, se o Wake on LAN da BIOS está ligado. Só consulta (`SELECT`):
// nenhum método é chamado e nada é gravado na BIOS. As consultas são constantes.
use super::regras::Marca;
use hbb_common::{
    anyhow::{self, anyhow},
    bail, ResultType,
};
use windows::{
    core::{BSTR, HSTRING, PCWSTR},
    Win32::System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        },
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        Variant::{VARIANT, VT_BSTR},
        Wmi::{
            IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator,
            WBEM_FLAG_CONNECT_USE_MAX_WAIT, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
        },
    },
};

/// Espera por cada resposta. O limite de tudo (10 s) é de quem chama.
const ESPERA_ITEM_MS: i32 = 8_000;
/// Uma BIOS tem algumas centenas de opções.
const MAX_ITENS: usize = 2_000;

struct Consulta {
    espaco: &'static str,
    consulta: &'static str,
    nome: Option<&'static str>,
    valor: &'static str,
}

fn consulta(marca: Marca) -> Consulta {
    match marca {
        Marca::Dell => Consulta {
            espaco: r"root\dcim\sysman\biosattributes",
            consulta: "SELECT AttributeName, CurrentValue FROM EnumerationAttribute WHERE AttributeName = 'WakeOnLan'",
            nome: Some("AttributeName"),
            valor: "CurrentValue",
        },
        Marca::Hp => Consulta {
            espaco: r"root\HP\InstrumentedBIOS",
            consulta: "SELECT Name, CurrentValue FROM HP_BIOSEnumeration WHERE Name LIKE '%Wake On LAN%'",
            nome: Some("Name"),
            valor: "CurrentValue",
        },
        Marca::Lenovo => Consulta {
            espaco: r"root\wmi",
            consulta: "SELECT CurrentSetting FROM Lenovo_BiosSetting",
            nome: None,
            valor: "CurrentSetting",
        },
    }
}

struct Com;

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Nome e valor das opções encontradas. Bloqueia: chamar em thread própria.
pub fn ler(marca: Marca) -> ResultType<Vec<(String, String)>> {
    let resultado = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if resultado.is_err() {
        bail!("COM não iniciou: 0x{:08X}", resultado.0 as u32);
    }
    // Solto por último: tudo o que é COM vive e morre dentro de `consultar`, e dela só saem textos.
    let _com = Com;
    let consulta = consulta(marca);
    let resultado = consultar(&consulta);
    resultado
}

/// Só o número. O erro do crate `windows` guarda um objeto COM (IErrorInfo) e não pode sobreviver ao `CoUninitialize`:
/// aqui ele já é solto.
fn so_codigo(err: windows::core::Error) -> anyhow::Error {
    anyhow!("0x{:08X}", err.code().0 as u32)
}

fn consultar(c: &Consulta) -> ResultType<Vec<(String, String)>> {
    let vazio = BSTR::new();
    let localizador: IWbemLocator =
        unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER) }.map_err(so_codigo)?;
    let servico: IWbemServices = unsafe {
        localizador.ConnectServer(
            &BSTR::from(c.espaco),
            &vazio,
            &vazio,
            &vazio,
            WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
            &vazio,
            None,
        )
    }
    .map_err(so_codigo)?;
    unsafe {
        CoSetProxyBlanket(
            &servico,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
    .map_err(so_codigo)?;
    let linhas = unsafe {
        servico.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(c.consulta),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )
    }
    .map_err(so_codigo)?;
    let mut itens = Vec::new();
    while itens.len() < MAX_ITENS {
        let mut objetos = [None; 1];
        let mut quantos = 0;
        // Sem `.ok()`: converter este código em erro do crate `windows` busca o IErrorInfo do WMI e derrubou o
        // processo no teste (classe inexistente, 0x80041010). Só o número interessa.
        let resultado = unsafe { linhas.Next(ESPERA_ITEM_MS, &mut objetos, &mut quantos) };
        if resultado.is_err() {
            bail!("consulta recusada: 0x{:08X}", resultado.0 as u32);
        }
        let [Some(objeto)] = objetos else {
            break;
        };
        let nome = match c.nome {
            Some(nome) => propriedade(&objeto, nome)?,
            None => String::new(),
        };
        itens.push((nome, propriedade(&objeto, c.valor)?));
    }
    Ok(itens)
}

/// Só texto; outro tipo vira vazio, que as regras não entendem.
fn propriedade(objeto: &IWbemClassObject, nome: &str) -> ResultType<String> {
    let nome = HSTRING::from(nome);
    let mut valor = VARIANT::default();
    unsafe { objeto.Get(PCWSTR(nome.as_ptr()), 0, &mut valor, None, None) }.map_err(so_codigo)?;
    let texto = unsafe {
        if valor.Anonymous.Anonymous.vt == VT_BSTR {
            let texto = &valor.Anonymous.Anonymous.Anonymous.bstrVal;
            texto.to_string()
        } else {
            String::new()
        }
    };
    Ok(texto)
}
