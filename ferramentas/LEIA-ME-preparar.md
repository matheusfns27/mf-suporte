# Preparar o computador para ligar a distância (r17)

Bloco "Ligar a distância" em Configurações → Segurança (atrás do cadeado) e caixa desmarcada na instalação. Quem muda o
Windows é o serviço instalado (processo `--server`, como SYSTEM). Código: `src/mf_prep.rs` (serviço, ipc e instalação),
`src/mf_prep/regras.rs` (o que muda; testado com um sistema de mentira), `src/mf_prep/sistema.rs` (registro, energia e
placas), `src/mf_prep/bios.rs` (leitura da BIOS) e `flutter/lib/common/widgets/mf_preparo.dart` (tela).

## O que muda no Windows

| Opção | Muda |
|---|---|
| Pode ser ligado a distância (`mf-preparar` = `ligar`) | Em cada placa de cabo física com a função: `*WakeOnMagicPacket` 1, `*WakeOnPattern` 0 (se existir), `PnPCapabilities` 0x100. `HiberbootEnabled` 0 |
| Fica sempre ligado (`sempre`) | No plano de energia em uso, só na tomada: suspender e hibernar = nunca. `PnPCapabilities` 0x18 nas placas de cabo |
| Hibernar em vez de desligar (`mf-hibernar` = `Y`) | `HibernateEnabled` 1, `ShowHibernateOption` 1, botão de energia = hibernar (tomada e bateria) |

- Confere ao iniciar, ao mudar a opção e a cada 5 min. O que foi mudado na placa só vale depois de reiniciar.
- Placa de cabo: `*IfType` 6, `*MediaType` 0, `*PhysicalMediaType` 14, física e não virtual em `Characteristics`, no PCI
  ou USB, e presente no computador.
- Hibernar só quando o Windows já permite (arquivo de hibernação existe). O programa não cria o arquivo.

## Guardar e devolver

O valor anterior fica em `HKLM\SOFTWARE\MFSuporte\Preparo`, antes da primeira mudança. Desmarcar ou desinstalar devolve
(apaga o que não existia). Cada valor é conferido antes de voltar: nome fora da lista ou valor fora do esperado é
descartado, sem devolver. Um valor atual que não daria para devolver não é mudado (`erro`).

- Desinstalar: `--mf-devolver-preparo` no script, depois de o serviço sair. Fica a marca `desinstalado`, para uma
  instalação nova começar sem as opções antigas.
- Reinstalar por cima, instalar em silêncio, atualizar e parar o serviço não devolvem nem mudam as opções.

## Limites conhecidos

- **"Reiniciar" ou "aplicado"** sai da comparação entre a hora da mudança e a do último boot, pelo relógio do Windows. Se
  o relógio for corrigido no meio, a situação pode aparecer errada até o próximo boot.
- **Placa recriada com outro GUID** (troca de driver, atualização grande do Windows): o valor guardado era da placa
  antiga e se perde. A placa nova é preparada do zero, e o que for guardado dela é o que o Windows trouxe.
- **No modo "sempre", a placa não é preparada para acordar o computador**: ela só deixa de ser desligada para
  economizar. Se o computador for desligado à mão, não dá para ligar a distância.

## Quem muda as opções

Só `ipc::Data::MfPreparo`. O mapa de opções da tela, a importação da configuração e o painel não mudam. **Limite
conhecido:** o cadeado é da tela; o ipc não confere se quem pede é administrador. Pedido igual ao que já vale não grava
nem aplica nada, e o cadastro é reenviado por mudança do preparo no máximo uma vez por minuto (o que mudar antes sai
depois).

Depois de `falhou` ou com devolução pendente, clicar de novo na mesma opção força outra tentativa, no máximo uma a cada
10 s. Sem clicar, a próxima é na conferência de 5 min.

Se algo não puder ser devolvido, a tela avisa (`devolucao_pendente`, na resposta à tela) mesmo com tudo desmarcado; no
cadastro a situação continua `nenhum`.

Se só o hibernar não der, a tela diz que o modo foi aplicado (`modo_aplicado` e `reiniciar`, na resposta à tela). No
cadastro continua `falhou` com `sem_hibernar`.

## O que vai ao painel

`mf_prep` no cadastro, só do programa instalado: modo, hibernar, situação, motivo, BIOS, fabricante e modelo (sem número
de série). A BIOS é só lida, em Dell, HP e Lenovo, pelo WMI do fabricante, com limite de 10 s, ao iniciar e a cada 24 h.
