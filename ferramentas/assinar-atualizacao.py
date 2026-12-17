#!/usr/bin/env python3
"""Gera e assina os metadados de atualização automática do MF Suporte.

Uso (na raiz do repositório, no PC do Matheus, depois que o GitHub Actions criou o rascunho):

    python ferramentas/assinar-atualizacao.py --tag mf-v1.5.5-r4 --commit <sha da tag> \\
        --exe <MFSuporte-x86_64.exe baixado do rascunho> \\
        --chave <arquivo da semente> --saida <pasta>

Antes de assinar, confere (só leitura):
  - no Git local, que a tag aponta para --commit e que esse commit é o HEAD local;
  - com `gh attestation verify`, que o exe foi gerado pelo workflow
    .github/workflows/mf-suporte-windows.yml do repositório, a partir da tag e do commit.
Qualquer falha aborta sem gravar nada.

Grava <saida>/mfsuporte-update.json e <saida>/mfsuporte-update.json.sig no formato que o
programa verifica (src/update_metadata.rs e src/update_metadata/mf.rs), confere a assinatura
antes de terminar e não faz upload (isso é feito com `gh release upload`).

Chave nova (só se a atual vazar): `--gerar-chave <arquivo>` grava a semente direto no arquivo
(recusa sobrescrever) e imprime só a chave pública.

Arquivo da chave: linhas começando com "#" são comentário; uma única linha com a semente
ed25519 de 32 bytes em base64. A semente nunca é impressa.

Requer PyNaCl (pip install pynacl).
"""
import argparse
import base64
import binascii
import datetime
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

try:
    from nacl.exceptions import BadSignatureError
    from nacl.signing import SigningKey, VerifyKey
except ImportError:  # pragma: no cover - depende do ambiente
    sys.exit("Erro: PyNaCl não instalado (pip install pynacl).")

# ── Precisa bater com o código Rust ────────────────────────────────────────────────────────
# src/update_metadata.rs: UPDATE_METADATA_SIGNATURE_CONTEXT, UPDATE_APP,
# PUBLIC_UPDATE_PACKAGE_ID, TRUSTED_UPDATE_KEYS. src/common.rs: MF_GITHUB_OWNER/REPO,
# MF_UPDATE_METADATA_FILE, MF_UPDATE_ARTIFACT_FILE, mf_release_from_release_id.
CONTEXTO_ASSINATURA = b"MFSuporte update metadata v1\n"
APP = "mfsuporte"
PACOTE = "mfsuporte"
ID_CHAVE = "2026-mfsuporte-ed25519"
CHAVE_PUBLICA_B64 = "apVktIoK/P3iSz8AwBwSxJm9PiyyFdayM6MP6Z45LfE="
REPOSITORIO_GH = "matheusfns27/mf-suporte"
REPOSITORIO = f"https://github.com/{REPOSITORIO_GH}"
WORKFLOW = ".github/workflows/mf-suporte-windows.yml"
ARQUIVO_METADADOS = "mfsuporte-update.json"
ARQUIVO_EXE = "MFSuporte-x86_64.exe"
PLATAFORMA, ARQUITETURA, FORMATO = "windows", "x86_64", "exe"
VERSAO_ESQUEMA = 1
ALGORITMO = "ed25519"

TAG_RE = re.compile(r"mf-v([0-9]+)\.([0-9]+)\.([0-9]+)-r([1-9][0-9]*)")
COMMIT_RE = re.compile(r"[0-9a-f]{40}")


class ErroAssinatura(Exception):
    """Falha que aborta o script com mensagem para o usuário."""


def json_estavel(valor):
    # Mesmo formato do gerador original do RustDesk: chaves ordenadas, sem espaços, UTF-8.
    return json.dumps(valor, separators=(",", ":"), sort_keys=True, ensure_ascii=False).encode(
        "utf-8"
    )


def b64_canonico(texto, tamanho, nome):
    try:
        valor = base64.b64decode(texto, validate=True)
    except (ValueError, binascii.Error):
        raise ErroAssinatura(f"{nome}: base64 inválido")
    if len(valor) != tamanho:
        raise ErroAssinatura(f"{nome}: deveria ter {tamanho} bytes, tem {len(valor)}")
    if base64.b64encode(valor).decode("ascii") != texto:
        raise ErroAssinatura(f"{nome}: base64 não canônico")
    return valor


def analisar_tag(tag):
    """'mf-v1.5.5-r4' -> ('1.5.5-r4', 4), com as mesmas regras de mf_release_from_release_id."""
    m = TAG_RE.fullmatch(tag)
    if not m:
        raise ErroAssinatura(f"tag inválida: {tag!r} (esperado mf-vX.Y.Z-rN, N >= 1)")
    partes = [int(p) for p in m.group(1, 2, 3)]
    if any(p > 65535 for p in partes) or not any(partes):
        raise ErroAssinatura(f"tag inválida: {tag!r} (versão fora do intervalo)")
    n = int(m.group(4))
    if n > 0xFFFFFFFF:
        raise ErroAssinatura(f"tag inválida: {tag!r} (N grande demais)")
    base = f"{m.group(1)}.{m.group(2)}.{m.group(3)}"
    return f"{base}-r{n}", n


def prefixo_download(tag):
    return f"{REPOSITORIO}/releases/download/{tag}/"


def ler_semente(caminho):
    # Lê em bytes: comentários podem estar em qualquer codificação (ex.: cp1252);
    # só a linha da semente precisa ser ASCII.
    bruto = Path(caminho).read_bytes()
    if bruto.startswith(b"\xef\xbb\xbf"):
        bruto = bruto[3:]
    linhas = []
    for linha in bruto.splitlines():
        linha = linha.strip()
        if not linha or linha.startswith(b"#"):
            continue
        try:
            linhas.append(linha.decode("ascii"))
        except UnicodeDecodeError:
            raise ErroAssinatura("linha da semente com caracteres fora de ASCII") from None
    if len(linhas) != 1:
        raise ErroAssinatura(
            "arquivo da chave deve ter exatamente uma linha (além dos comentários com #)"
        )
    return b64_canonico(linhas[0], 32, "semente da chave")


def sha256_arquivo(caminho):
    h = hashlib.sha256()
    with Path(caminho).open("rb") as f:
        for bloco in iter(lambda: f.read(1024 * 1024), b""):
            h.update(bloco)
    return h.hexdigest()


def agora_utc():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def montar_metadados(tag, exe, publicado_em):
    versao, _ = analisar_tag(tag)
    exe = Path(exe)
    if not exe.is_file():
        raise ErroAssinatura(f"executável não encontrado: {exe}")
    tamanho = exe.stat().st_size
    with exe.open("rb") as f:
        if f.read(2) != b"MZ":
            raise ErroAssinatura(f"o arquivo não parece um executável do Windows: {exe}")
    metadados = {
        "schema_version": VERSAO_ESQUEMA,
        "app": APP,
        "package_id": PACOTE,
        "version": versao,
        "release_id": tag,
        "published_at": publicado_em,
        "signature_key_id": ID_CHAVE,
        "artifacts": [
            {
                "platform": PLATAFORMA,
                "arch": ARQUITETURA,
                "format": FORMATO,
                "url": prefixo_download(tag) + ARQUIVO_EXE,
                "file_name": ARQUIVO_EXE,
                "size": tamanho,
                "sha256": sha256_arquivo(exe),
            }
        ],
    }
    return json_estavel(metadados)


def assinar(semente, metadados_bytes):
    chave = SigningKey(semente)
    assinatura = chave.sign(CONTEXTO_ASSINATURA + metadados_bytes).signature
    return json_estavel(
        {
            "schema_version": VERSAO_ESQUEMA,
            "algorithm": ALGORITMO,
            "key_id": ID_CHAVE,
            "signature": base64.b64encode(assinatura).decode("ascii"),
        }
    )


def verificar(metadados_bytes, assinatura_bytes, chave_publica, tag, exe=None):
    """Repete as verificações do programa (Rust). Lança ErroAssinatura se algo não confere."""
    try:
        assinatura = json.loads(assinatura_bytes)
    except ValueError:
        raise ErroAssinatura("assinatura: JSON inválido")
    if (
        assinatura.get("schema_version") != VERSAO_ESQUEMA
        or assinatura.get("algorithm") != ALGORITMO
        or assinatura.get("key_id") != ID_CHAVE
    ):
        raise ErroAssinatura("assinatura: esquema, algoritmo ou id da chave incorreto")
    bruta = b64_canonico(assinatura.get("signature", ""), 64, "assinatura")
    try:
        VerifyKey(chave_publica).verify(CONTEXTO_ASSINATURA + metadados_bytes, bruta)
    except BadSignatureError:
        raise ErroAssinatura("assinatura NÃO confere com a chave pública")
    try:
        meta = json.loads(metadados_bytes)
    except ValueError:
        raise ErroAssinatura("metadados: JSON inválido")
    versao, _ = analisar_tag(tag)
    esperado = {
        "schema_version": VERSAO_ESQUEMA,
        "app": APP,
        "package_id": PACOTE,
        "version": versao,
        "release_id": tag,
        "signature_key_id": ID_CHAVE,
    }
    for campo, valor in esperado.items():
        if meta.get(campo) != valor:
            raise ErroAssinatura(f"metadados: campo {campo} = {meta.get(campo)!r}, esperado {valor!r}")
    if not isinstance(meta.get("published_at"), str):
        raise ErroAssinatura("metadados: published_at ausente")
    artefatos = meta.get("artifacts")
    if not isinstance(artefatos, list) or len(artefatos) != 1:
        raise ErroAssinatura("metadados: deve haver exatamente um artefato")
    a = artefatos[0]
    if (a.get("platform"), a.get("arch"), a.get("format")) != (PLATAFORMA, ARQUITETURA, FORMATO):
        raise ErroAssinatura("metadados: plataforma/arquitetura/formato incorretos")
    if a.get("file_name") != ARQUIVO_EXE or a.get("url") != prefixo_download(tag) + ARQUIVO_EXE:
        raise ErroAssinatura("metadados: nome ou URL do executável incorretos")
    sha = a.get("sha256")
    if not isinstance(sha, str) or not re.fullmatch(r"[0-9a-f]{64}", sha):
        raise ErroAssinatura("metadados: sha256 malformado")
    if not isinstance(a.get("size"), int) or a["size"] <= 0:
        raise ErroAssinatura("metadados: tamanho inválido")
    if exe is not None:
        if Path(exe).stat().st_size != a["size"]:
            raise ErroAssinatura("metadados: tamanho não confere com o executável")
        if sha256_arquivo(exe) != sha:
            raise ErroAssinatura("metadados: sha256 não confere com o executável")
    return meta


def rodar_comando(argumentos):
    """Executa um comando de leitura (git/gh) e devolve (código, stdout, stderr)."""
    try:
        r = subprocess.run(argumentos, capture_output=True, text=True, encoding="utf-8")
    except FileNotFoundError:
        raise ErroAssinatura(f"comando não encontrado: {argumentos[0]}")
    return r.returncode, r.stdout, r.stderr


def raiz_repositorio():
    return Path(__file__).resolve().parent.parent


def conferir_git(tag, commit):
    """A tag local aponta para --commit e esse commit é o HEAD local."""
    raiz = str(raiz_repositorio())
    rc, saida, erro = rodar_comando(["git", "-C", raiz, "rev-parse", "--verify", f"{tag}^{{commit}}"])
    if rc != 0:
        raise ErroAssinatura(f"tag {tag} não encontrada no Git local: {erro.strip()}")
    if saida.strip() != commit:
        raise ErroAssinatura(f"a tag {tag} aponta para {saida.strip()}, não para {commit}")
    rc, saida, erro = rodar_comando(["git", "-C", raiz, "rev-parse", "--verify", "HEAD"])
    if rc != 0:
        raise ErroAssinatura(f"não foi possível ler o HEAD local: {erro.strip()}")
    if saida.strip() != commit:
        raise ErroAssinatura(f"o HEAD local é {saida.strip()}, não {commit}")


def conferir_atestacao(exe, tag, commit, sha256):
    """O exe tem atestação de origem do workflow do repositório, da tag e do commit."""
    rc, saida, erro = rodar_comando(
        [
            "gh", "attestation", "verify", str(exe),
            "--repo", REPOSITORIO_GH,
            "--signer-workflow", f"github.com/{REPOSITORIO_GH}/{WORKFLOW}",
            "--source-ref", f"refs/tags/{tag}",
            "--source-digest", commit,
            "--deny-self-hosted-runners",
            "--format", "json",
        ]
    )
    if rc != 0:
        raise ErroAssinatura(f"atestação de origem NÃO confere: {(erro or saida).strip()}")
    try:
        resultados = json.loads(saida)
    except ValueError:
        raise ErroAssinatura("atestação: saída do gh não é JSON")
    if not isinstance(resultados, list) or not resultados:
        raise ErroAssinatura("atestação: nenhum resultado verificado")
    # Confere de novo, na saída, o que as opções do gh já exigiram.
    for r in resultados:
        try:
            v = r["verificationResult"]
            cert = v["signature"]["certificate"]
            assuntos = v["statement"]["subject"]
        except (KeyError, TypeError):
            continue
        if (
            cert.get("sourceRepositoryRef") == f"refs/tags/{tag}"
            and cert.get("sourceRepositoryDigest") == commit
            and f"/{REPOSITORIO_GH}/{WORKFLOW}@" in str(cert.get("buildSignerURI", ""))
            and any(isinstance(a, dict) and a.get("digest", {}).get("sha256") == sha256 for a in assuntos)
        ):
            return
    raise ErroAssinatura("atestação: nenhum resultado com o workflow, a tag, o commit e o sha256 esperados")


def gerar_chave(arquivo):
    """Gera um par novo; grava a semente só no arquivo (sem sobrescrever) e devolve a pública."""
    chave = SigningKey.generate()
    semente = base64.b64encode(bytes(chave)).decode("ascii")
    conteudo = (
        "# Semente ed25519 da atualização automática do MF Suporte. NÃO versionar, NÃO enviar.\n"
        + semente
        + "\n"
    )
    try:
        gravar_novo(arquivo, conteudo.encode("utf-8"))
    except FileExistsError:
        raise ErroAssinatura(f"já existe {arquivo}; nada foi gravado")
    del semente, conteudo
    return bytes(chave.verify_key)


def gravar_novo(caminho, dados):
    caminho = Path(caminho)
    with caminho.open("xb") as f:  # "x": nunca sobrescreve
        f.write(dados)


def executar(argv=None):
    p = argparse.ArgumentParser(description="Assina a atualização automática do MF Suporte.")
    p.add_argument("--tag", help="tag da release, ex.: mf-v1.5.5-r4")
    p.add_argument("--commit", help="sha completo (40 hex) do commit da tag")
    p.add_argument("--exe", help="MFSuporte-x86_64.exe baixado do rascunho da release")
    p.add_argument("--chave", help="arquivo com a semente ed25519 (base64)")
    p.add_argument("--saida", help="pasta onde gravar os dois arquivos")
    p.add_argument(
        "--publicado-em",
        default=None,
        help="data/hora UTC ISO (padrão: agora), ex.: 2026-12-16T21:00:00Z",
    )
    p.add_argument(
        "--gerar-chave",
        metavar="ARQUIVO",
        help="gera um par novo: grava a semente no ARQUIVO (sem sobrescrever) e imprime só a pública",
    )
    args = p.parse_args(argv)

    if args.gerar_chave:
        if any((args.tag, args.commit, args.exe, args.chave, args.saida, args.publicado_em)):
            raise ErroAssinatura("--gerar-chave não se combina com as opções de assinatura")
        publica = gerar_chave(args.gerar_chave)
        print(f"Semente gravada em {args.gerar_chave} (não foi impressa).")
        print(f"Chave pública (base64): {base64.b64encode(publica).decode('ascii')}")
        print(f"Bytes para TRUSTED_UPDATE_KEYS: {', '.join(str(b) for b in publica)}")
        return 0

    faltando = [
        nome
        for nome, valor in (
            ("--tag", args.tag),
            ("--commit", args.commit),
            ("--exe", args.exe),
            ("--chave", args.chave),
            ("--saida", args.saida),
        )
        if not valor
    ]
    if faltando:
        raise ErroAssinatura("faltam opções obrigatórias: " + ", ".join(faltando))

    versao, n = analisar_tag(args.tag)
    commit = args.commit.strip().lower()
    if not COMMIT_RE.fullmatch(commit):
        raise ErroAssinatura("--commit deve ser o sha completo do commit (40 caracteres hex)")
    chave_publica = b64_canonico(CHAVE_PUBLICA_B64, 32, "chave pública embutida")
    semente = ler_semente(args.chave)
    derivada = bytes(SigningKey(semente).verify_key)
    if derivada != chave_publica:
        raise ErroAssinatura(
            "a chave informada NÃO corresponde à chave pública do MF Suporte "
            f"({CHAVE_PUBLICA_B64}). Nada foi gravado."
        )
    publicado_em = args.publicado_em or agora_utc()
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z", publicado_em):
        raise ErroAssinatura("--publicado-em deve estar no formato AAAA-MM-DDTHH:MM:SSZ (UTC)")

    saida = Path(args.saida)
    arq_meta = saida / ARQUIVO_METADADOS
    arq_sig = saida / (ARQUIVO_METADADOS + ".sig")
    for arq in (arq_meta, arq_sig):
        if arq.exists():
            raise ErroAssinatura(f"já existe {arq}; apague ou use outra pasta. Nada foi gravado.")

    # Origem do exe: tag/commit no Git local e atestação do workflow (só leitura).
    metadados = montar_metadados(args.tag, args.exe, publicado_em)
    sha256 = json.loads(metadados)["artifacts"][0]["sha256"]
    conferir_git(args.tag, commit)
    conferir_atestacao(args.exe, args.tag, commit, sha256)

    assinatura = assinar(semente, metadados)
    del semente

    # Confere antes de gravar e de novo lendo do disco.
    verificar(metadados, assinatura, chave_publica, args.tag, args.exe)
    saida.mkdir(parents=True, exist_ok=True)
    gravar_novo(arq_meta, metadados)
    gravar_novo(arq_sig, assinatura)
    meta = verificar(arq_meta.read_bytes(), arq_sig.read_bytes(), chave_publica, args.tag, args.exe)

    artefato = meta["artifacts"][0]
    print("Origem conferida (Git local e atestação do GitHub Actions). Assinatura conferida.")
    print(f"  tag:        {args.tag} (versão {versao}, release {n}), commit {commit}")
    print(f"  publicado:  {publicado_em} (UTC)")
    print(f"  executável: {artefato['url']}")
    print(f"  tamanho:    {artefato['size']} bytes")
    print(f"  sha256:     {artefato['sha256']}")
    print(f"  gravado:    {arq_meta}")
    print(f"              {arq_sig}")
    print("Próximos passos (na pasta de saída):")
    print(f"  gh release upload {args.tag} {ARQUIVO_METADADOS} {ARQUIVO_METADADOS}.sig")
    print(f"  gh release edit {args.tag} --draft=false --latest")
    return 0


def main(argv=None):
    try:
        return executar(argv)
    except ErroAssinatura as erro:
        print(f"Erro: {erro}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
