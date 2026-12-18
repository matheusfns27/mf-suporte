# Atualização automática do MF Suporte

O MF Suporte **instalado** (o portátil não se atualiza) verifica quando a agenda do cartão
**Configurações → Geral → Atualizações** manda (ver abaixo; de fábrica: 30 s depois de iniciar o
Windows e ao abrir o aplicativo). Ele baixa do GitHub do fork:

- `https://github.com/matheusfns27/mf-suporte/releases/latest/download/mfsuporte-update.json`
- `https://github.com/matheusfns27/mf-suporte/releases/latest/download/mfsuporte-update.json.sig`

e só instala se a assinatura bater com a chave pública embutida (`2026-mfsuporte-ed25519`), se o
executável estiver em `.../releases/download/<tag>/MFSuporte-x86_64.exe` com o tamanho e o sha256
assinados, e se o N da tag `mf-v1.5.5-rN` for **maior** que o `MF_RELEASE` do programa instalado.
Instala em silêncio, só quando não há conexão ativa.

A chave privada fica **só** no PC do Matheus. O GitHub nunca a recebe.

### Cartão "Atualizações" (Configurações → Geral)

Qualquer usuário pode mudar (fica fora do cadeado de Segurança). Código: `src/updater/schedule.rs`
(agenda, funções puras com testes), `src/updater.rs` (laço do serviço) e `mf_update.dart`.

- **Gatilhos** (caixas): "Ao iniciar o Windows ou o serviço" (na prática, a cada início do
  processo do serviço: ligar o PC, reiniciar o serviço; no máximo 1 checagem a cada 10 min dentro do mesmo processo; reiniciar o serviço zera essa conta), "Ao abrir o aplicativo", "Todo dia às HH:MM",
  "Toda semana: <dia> às HH:MM". A tela não deixa desmarcar o último; se o serviço ler tudo
  desligado, trata "Ao abrir o aplicativo" como ligado. Horários no relógio **local** da máquina.
  Padrão de fábrica: iniciar + abrir ligados; diário e semanal desligados (12:00, segunda-feira).
- **Modo** (vale para todos os gatilhos): "Atualizar em silêncio" (padrão) = o serviço baixa e
  instala sozinho, sem perguntar; "Mostrar aviso na tela" = toda versão nova achada mostra
  "Nova versão disponível, deseja atualizar?"; "Sim" atualiza, "Agora não" pergunta de novo na
  próxima abertura da janela (ou na versão seguinte). Respondido (Sim ou Agora não), o vigia da
  tela não pergunta de novo pela mesma versão enquanto a janela estiver aberta.
- **Botão "Buscar e atualizar agora"**: o fluxo manual do Sobre, independente do modo.
- **Opções** (gravadas pelo caminho normal das opções, lidas pelo serviço SYSTEM):
  `mf-update-on-boot`, `mf-update-on-open`, `mf-update-daily`, `mf-update-daily-time`,
  `mf-update-weekly`, `mf-update-weekly-day` (0 = domingo ... 6 = sábado), `mf-update-weekly-time`
  (valores "Y"/"N" e "HH:MM"), `mf-update-mode` (`silent`/`notify`). O serviço grava
  `mf-update-last-check` (segundos Unix da última verificação concluída) e, no modo aviso,
  `mf-update-available` (número da release nova; a tela consulta a cada minuto e ao abrir, e o
  serviço apaga o aviso se a release já estiver instalada) e `mf-update-available-since`
  (segundos Unix da primeira vez que o aviso apareceu; uma release mais nova não zera a conta).
- **Laço do serviço:** acorda a cada 1 min, relê as opções e verifica quando um horário marcado
  venceu. **PC desligado no horário:** se a ocorrência mais recente (diária/semanal) é posterior à
  última verificação, verifica uma vez depois que o serviço sobe (até 10 min depois, se "Ao iniciar" estiver
  desligado). A checagem fixa de 24 h acabou:
  ela agora é o gatilho diário opcional. Mantidos: nova tentativa em 30 min depois de erro ou
  conexão ativa, `INSTALLER_GRACE`, limite de relançamentos do instalador (depois dele, só 1 vez
  por dia) e o lock de execução única. No modo aviso, conexão ativa não adia a checagem (nada
  é instalado).
- **Proteções de 7 dias** (aprovadas pelo Matheus, `MAX_SECS_WITHOUT_UPDATE`): sem verificação
  concluída há 7 dias (ou sem nenhuma), o serviço verifica de qualquer jeito, mesmo sem gatilho;
  no modo aviso, um aviso pendente há 7 dias é instalado **em silêncio** (respeitando conexão
  ativa: tenta de novo em 30 min). A tela mostra essa regra abaixo da opção "Mostrar aviso".
- **Qualidade da imagem (r9):** padrão de fábrica "Personalizada" 100 % e 30 fps
  (`DEFAULT_DISPLAY_SETTINGS` em `apply_mf_suporte`). A migração única `mf_migrar_qualidade`
  (marcador `mf-migracao-qualidade-v1` no LocalConfig, só na janela principal) limpa o padrão do
  usuário e grava "Personalizada 100" em cada computador salvo que já conectou (`platform`
  preenchido). Computadores salvos que nunca conectaram ficam como estavam.
- **Ao abrir o aplicativo:** só acontece se a opção estiver ligada. Modo silencioso: a tela pede
  ao serviço (`mf-update-auto-start`, IPC `MfUpdateAutoNow`, sem parâmetros) uma checagem **como
  a automática**: com conexão ativa não instala e o serviço tenta de novo em 30 min. Sem diálogo;
  o programa fecha e reabre sozinho ao terminar. (`mf-update-start` é só o botão manual.)
  Modo aviso: mostra o diálogo.

### Atualização pedida pelo usuário (a partir da r6)

- **Sobre → "Buscar atualizações"** e, ao abrir a janela principal, uma verificação em segundo
  plano que só pergunta se houver versão nova ("Agora não" volta a perguntar na próxima abertura).
  A tela (usuário comum) só verifica, pelo mesmo caminho assinado acima.
- **"Sim"** manda ao serviço (`--server`, SYSTEM) a mensagem IPC `MfUpdateNow`, **sem parâmetros**.
  O serviço refaz a verificação sozinho e instala pelo caminho de sempre, sem UAC, mesmo com
  conexão ativa (o usuário pediu). Um pedido por vez; repetidos são ignorados, e pedidos aceitos
  têm 10 s de intervalo mínimo. Depois de lançar o instalador, nenhum outro é lançado por 5 min;
  se o instalador falhar 2 vezes sem o serviço reiniciar, o arquivo baixado é apagado e a
  checagem automática volta a 1 vez por dia. "Fechar" no diálogo só fecha a tela: a atualização
  continua no serviço. A tela acompanha
  por `MfUpdateStatus` (verificando / baixando / instalando / erro). Código: `src/updater/manual.rs`.
- O `--update` do instalador fecha e reabre a janela principal e a bandeja na sessão do usuário.
- Portátil: o Sobre mostra só "Versão portátil: baixe a nova versão em mfsolution.tech/suporte".
- **Diagnóstico:** o log do processo `--server` (pasta `log\server` do MF Suporte da conta
  SYSTEM; o caminho exato não foi conferido) tem uma linha `MF Suporte:` para cada passo: início da checagem
  (automática/manual), versão encontrada ou "sem atualização", adiada por conexão ativa, início e
  fim do download com o tamanho, sha256 conferido, lançamento do instalador, erro com a causa e a
  próxima checagem. Falha na checagem automática tenta de novo em 30 min (antes: 24 h).

## Publicar uma versão nova

O GitHub Actions cria a release como **rascunho**. Rascunho nunca é o "latest": os programas
instalados só enxergam a versão nova depois do passo 8, quando ela já está assinada.

1. Em `src/common.rs`, subir `MF_RELEASE` em 1 (ex.: 4 → 5). **Nunca** reiniciar nem
   reaproveitar um número, mesmo se a versão do RustDesk mudar.
2. Commit e push do código.
3. Criar e enviar a tag `mf-v<VERSION>-r<MF_RELEASE>` (ex.: `git tag mf-v1.5.5-r5` e
   `git push origin mf-v1.5.5-r5`). O workflow falha se a tag não bater com o código.
4. Esperar o GitHub Actions terminar (build, testes, sha256 no log, atestação de origem e
   rascunho da release com `MFSuporte-x86_64.exe`).
5. Baixar o executável do rascunho numa pasta de trabalho (o `gh` encontra rascunhos pela tag
   quando a conta tem acesso de escrita ao repositório):
   `gh release download mf-v1.5.5-r5 -p MFSuporte-x86_64.exe -D <pasta>`
   Se não encontrar, baixar pela página do rascunho no GitHub (logado) ou pelo artefato
   `MFSuporte-x86_64` da execução do workflow. A atestação garante a origem do arquivo de
   qualquer jeito.
6. Assinar, com o repositório local no commit da tag (`git checkout mf-v1.5.5-r5`, ou o branch
   com o HEAD nesse commit) e o `gh` logado. Requer PyNaCl (`pip install pynacl`):

   ```
   python ferramentas/assinar-atualizacao.py --tag mf-v1.5.5-r5 --commit <sha completo> \
       --exe <pasta>/MFSuporte-x86_64.exe --chave <arquivo da semente> --saida <pasta>/assinado
   ```

   `<sha completo>` = `git rev-parse mf-v1.5.5-r5^{commit}`. Antes de assinar, o script confere
   (só leitura) se a tag local aponta para esse commit e se ele é o HEAD local, e roda
   `gh attestation verify` exigindo que o exe tenha sido gerado pelo workflow
   `.github/workflows/mf-suporte-windows.yml` deste repositório, a partir de `refs/tags/<tag>` e
   desse commit. Também confere se a chave é a do MF Suporte e confere a assinatura no fim.
   Qualquer falha aborta sem gravar. Não sobrescreve arquivos e nunca imprime a semente.
7. Na pasta de saída: `gh release upload mf-v1.5.5-r5 mfsuporte-update.json mfsuporte-update.json.sig`
8. Publicar: `gh release edit mf-v1.5.5-r5 --draft=false --latest`
9. Conferir no navegador o endereço `.../releases/latest/download/mfsuporte-update.json`.

Para corrigir um executável errado, publique **outra** tag (N+1); não troque arquivos de uma
release já assinada.

**Não reexecute (re-run) o workflow de uma tag que já tem rascunho:** a action de release não
enxerga rascunhos e cria um **segundo** rascunho com a mesma tag; o `gh release` pode pegar o
errado. Se precisar rodar de novo, apague o rascunho antes (`gh release delete <tag>`, sem
`--cleanup-tag`).

## Se a chave privada vazar

1. Gerar um par novo com o próprio script. A semente vai direto para o arquivo (ele recusa
   sobrescrever) e só a chave pública aparece na tela:

   ```
   python ferramentas/assinar-atualizacao.py --gerar-chave <arquivo novo, fora do Git>
   ```

   Guardar o arquivo junto das senhas (fora de qualquer repositório).
2. Trocar a chave pública e o `key_id` em `src/update_metadata.rs` (`TRUSTED_UPDATE_KEYS`, os
   bytes impressos pelo script) e em `ferramentas/assinar-atualizacao.py` (`CHAVE_PUBLICA_B64`,
   `ID_CHAVE`), subir `MF_RELEASE`, publicar a release nova e assiná-la com a chave nova.
3. Os programas já instalados confiam na chave antiga e **não** aceitam a release nova: reinstalar
   o MF Suporte à mão em cada PC com o instalador da release nova. Até lá, quem tiver a chave
   antiga e conseguir publicar arquivos nas releases do repositório (ou interceptar o HTTPS)
   consegue entregar uma "atualização" a esses PCs. Tratar como urgente e revisar também o
   acesso à conta do GitHub.
