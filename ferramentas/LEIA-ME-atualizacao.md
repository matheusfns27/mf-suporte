# Atualização automática do MF Suporte

O MF Suporte **instalado** (o portátil não se atualiza) verifica 30 s depois de iniciar e
depois uma vez por dia. Ele baixa do GitHub do fork:

- `https://github.com/matheusfns27/mf-suporte/releases/latest/download/mfsuporte-update.json`
- `https://github.com/matheusfns27/mf-suporte/releases/latest/download/mfsuporte-update.json.sig`

e só instala se a assinatura bater com a chave pública embutida (`2026-mfsuporte-ed25519`), se o
executável estiver em `.../releases/download/<tag>/MFSuporte-x86_64.exe` com o tamanho e o sha256
assinados, e se o N da tag `mf-v1.5.5-rN` for **maior** que o `MF_RELEASE` do programa instalado.
Instala em silêncio, só quando não há conexão ativa.

A chave privada fica **só** no PC do Matheus. O GitHub nunca a recebe.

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
