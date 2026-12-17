// MF Suporte: testes com chaves de TESTE geradas na hora (nunca a chave real) e um vetor fixo
// gerado por ferramentas/assinar-atualizacao.py com semente de teste.
use super::*;
use hbb_common::{
    base64::engine::general_purpose::STANDARD,
    sodiumoxide::{self, crypto::sign},
    ResultType,
};
use serde_json::{json, Value};

const KEY_ID: &str = "2026-mfsuporte-ed25519";
const SHA256: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const RELEASE_ID: &str = "mf-v1.5.5-r5";
const VERSION: &str = "1.5.5-r5";
const PREFIX: &str = "https://github.com/matheusfns27/mf-suporte/releases/download/mf-v1.5.5-r5/";
const EXE: &str = "MFSuporte-x86_64.exe";
const EXE_URL: &str =
    "https://github.com/matheusfns27/mf-suporte/releases/download/mf-v1.5.5-r5/MFSuporte-x86_64.exe";
const RUSTDESK_CONTEXT: &[u8] = b"RustDesk update metadata v1\n";
// Chave pública oficial do RustDesk (removida de TRUSTED_UPDATE_KEYS).
const RUSTDESK_PUBLIC_KEY: [u8; 32] = [
    52, 214, 32, 65, 191, 134, 137, 75, 157, 74, 67, 221, 150, 161, 118, 215, 218, 35, 236, 156,
    127, 120, 133, 156, 197, 141, 37, 22, 47, 106, 181, 177,
];

struct Fixture {
    metadata: Vec<u8>,
    signature: Vec<u8>,
    public_key: [u8; 32],
}

fn artifact() -> Value {
    json!({"platform":"windows","arch":"x86_64","format":"exe","url":EXE_URL,"file_name":EXE,"size":123456,"sha256":SHA256})
}

fn metadata() -> Value {
    json!({"schema_version":1,"app":"mfsuporte","package_id":"mfsuporte","version":VERSION,"release_id":RELEASE_ID,"published_at":"2026-12-16T00:00:00Z","signature_key_id":KEY_ID,"artifacts":[artifact()]})
}

/// Metadados de outra release (tag, versão e URL coerentes entre si).
fn metadata_for_release(release_id: &str, version: &str) -> Value {
    let mut metadata = metadata();
    metadata["release_id"] = json!(release_id);
    metadata["version"] = json!(version);
    metadata["artifacts"][0]["url"] = json!(format!(
        "https://github.com/matheusfns27/mf-suporte/releases/download/{release_id}/{EXE}"
    ));
    metadata
}

fn set_value(metadata: &mut Value, key: &str, value: Value, artifact_field: bool) {
    let target = if artifact_field {
        &mut metadata["artifacts"][0]
    } else {
        metadata
    };
    target
        .as_object_mut()
        .expect("JSON object")
        .insert(key.to_string(), value);
}

fn sign_fixture_with_context(metadata: Value, signature_key_id: &str, context: &[u8]) -> Fixture {
    sodiumoxide::init().expect("test sodiumoxide init");
    let metadata = serde_json::to_vec(&metadata).expect("metadata JSON");
    let (public_key, secret_key) = sign::gen_keypair();
    let mut signed = context.to_vec();
    signed.extend_from_slice(&metadata);
    let sig = sign::sign_detached(&signed, &secret_key);
    let sig_json = json!({"schema_version":1,"algorithm":"ed25519","key_id":signature_key_id,"signature":STANDARD.encode(sig.to_bytes())});
    Fixture {
        metadata,
        signature: serde_json::to_vec(&sig_json).expect("signature JSON"),
        public_key: public_key.0,
    }
}

fn sign_fixture(metadata: Value, signature_key_id: &str) -> Fixture {
    sign_fixture_with_context(metadata, signature_key_id, UPDATE_METADATA_SIGNATURE_CONTEXT)
}

fn valid_fixture() -> Fixture {
    sign_fixture(metadata(), KEY_ID)
}
fn key(public_key: [u8; 32]) -> TrustedUpdateKey {
    TrustedUpdateKey {
        key_id: KEY_ID,
        algorithm: "ed25519",
        public_key,
    }
}
fn query<'a>() -> UpdateArtifactQuery<'a> {
    UpdateArtifactQuery {
        platform: "windows",
        arch: "x86_64",
        format: "exe",
    }
}
fn requirements<'a>(artifact: UpdateArtifactQuery<'a>) -> MetadataRequirements<'a> {
    MetadataRequirements {
        expected_version: VERSION,
        expected_release_id: RELEASE_ID,
        artifact,
    }
}
fn verify_with_query(
    fixture: &Fixture,
    query: &UpdateArtifactQuery<'_>,
) -> ResultType<VerifiedUpdateArtifact> {
    let trusted_keys = [key(fixture.public_key)];
    verify_update_metadata_with_options(
        &fixture.metadata,
        &fixture.signature,
        VerificationOptions {
            requirements: requirements(*query),
            expected_package_id: PUBLIC_UPDATE_PACKAGE_ID,
            artifact_url_policy: ArtifactUrlPolicy::ExactPrefix(PREFIX),
            trusted_keys: &trusted_keys,
        },
    )
}

fn verify(fixture: &Fixture) -> ResultType<VerifiedUpdateArtifact> {
    verify_with_query(fixture, &query())
}

/// Fluxo MF completo (mf::verify_mf_update_metadata_with_keys) com a chave do fixture.
fn verify_mf(
    fixture: &Fixture,
    expected_release_id: Option<&str>,
    current_release: u32,
) -> ResultType<Option<MfVerifiedRelease>> {
    let trusted_keys = [key(fixture.public_key)];
    mf::verify_mf_update_metadata_with_keys(
        &fixture.metadata,
        &fixture.signature,
        expected_release_id,
        query(),
        current_release,
        &trusted_keys,
    )
}

#[test]
fn accepts_valid_metadata_and_signature() {
    let artifact = verify(&valid_fixture()).expect("verified artifact");
    assert_eq!(EXE_URL, artifact.url);
    assert_eq!(123456, artifact.size);
    assert_eq!(SHA256, artifact.sha256);
    assert_eq!(VERSION, artifact.version);
}

#[test]
fn rejects_bad_signature_or_tampered_metadata() {
    let mut fixture = valid_fixture();
    fixture.metadata.push(b' ');
    assert!(verify(&fixture).is_err());
    for (key, value) in [
        ("schema_version", json!(2)),
        ("algorithm", json!("rsa")),
        ("signature", json!("not base64")),
        ("signature", json!(STANDARD.encode([1u8; 63]))),
    ] {
        let mut fixture = valid_fixture();
        let mut sig: Value = serde_json::from_slice(&fixture.signature).expect("signature");
        sig.as_object_mut()
            .expect("signature object")
            .insert(key.to_string(), value);
        fixture.signature = serde_json::to_vec(&sig).expect("signature bytes");
        assert!(verify(&fixture).is_err(), "{}", key);
    }
}

#[test]
fn rejects_schema_policy_artifact_and_url_mismatches() {
    let cases = [
        ("schema_version", json!(2), false), ("app", json!("rustdesk"), false),
        ("version", json!("1.5.5-r6"), false), ("release_id", json!("mf-v1.5.5-r6"), false),
        ("package_id", json!("rustdesk"), false), ("signature_key_id", json!("different-key"), false),
        ("arch", json!("x86"), true),
        ("sha256", json!("not-a-sha256"), true),
        ("url", json!("https://github.com/matheusfns27/mf-suporte/releases/download/mf-v1.5.5-r6/MFSuporte-x86_64.exe"), true),
        ("url", json!("https://github.com/matheusfns27/mf-suporte/releases/download/mf-v1.5.5-r5/other.exe"), true),
        ("url", json!("https://github.com/rustdesk/rustdesk/releases/download/mf-v1.5.5-r5/MFSuporte-x86_64.exe"), true),
    ];
    for (key, value, artifact_field) in cases {
        let mut metadata = metadata();
        set_value(&mut metadata, key, value, artifact_field);
        assert!(verify(&sign_fixture(metadata, KEY_ID)).is_err(), "{}", key);
    }
}

#[test]
fn rejects_artifact_file_name_path_components() {
    for file_name in [
        "",
        "nested/MFSuporte.exe",
        r"nested\MFSuporte.exe",
        "..",
        "MF Suporte.exe",
        "MFSuporte*.exe",
        "MFSuporte\n.exe",
        "MFSupörte.exe",
    ] {
        let mut invalid_metadata = metadata();
        invalid_metadata["artifacts"][0]["file_name"] = json!(file_name);
        invalid_metadata["artifacts"][0]["url"] = json!(format!("{PREFIX}{file_name}"));
        let fixture = sign_fixture(invalid_metadata, KEY_ID);

        let error = verify_with_query(&fixture, &query())
            .err()
            .expect("invalid file name");

        assert_eq!("invalid update artifact file name", error.to_string());
    }
}

// ── Fluxo do MF Suporte ─────────────────────────────────────────────────────────────────────

#[test]
fn mf_accepts_signed_newer_release() {
    let fixture = valid_fixture();
    for expected in [None, Some(RELEASE_ID)] {
        let release = verify_mf(&fixture, expected, 4)
            .expect("verified")
            .expect("newer release");
        assert_eq!(RELEASE_ID, release.release_id);
        assert_eq!(5, release.release);
        assert_eq!(EXE_URL, release.artifact.url);
        assert_eq!(SHA256, release.artifact.sha256);
        assert_eq!(123456, release.artifact.size);
        assert_eq!(VERSION, release.artifact.version);
    }
}

#[test]
fn mf_rejects_wrong_key_or_rustdesk_signature() {
    // A chave embutida é a da MFSolution, nunca a do RustDesk.
    assert_eq!(1, TRUSTED_UPDATE_KEYS.len());
    assert_eq!(KEY_ID, TRUSTED_UPDATE_KEYS[0].key_id);
    assert_ne!(RUSTDESK_PUBLIC_KEY, TRUSTED_UPDATE_KEYS[0].public_key);
    assert_eq!(
        "apVktIoK/P3iSz8AwBwSxJm9PiyyFdayM6MP6Z45LfE=",
        STANDARD.encode(TRUSTED_UPDATE_KEYS[0].public_key)
    );
    assert_eq!(&b"MFSuporte update metadata v1\n"[..], UPDATE_METADATA_SIGNATURE_CONTEXT);

    // Assinado por uma chave de teste: a chave real embutida recusa.
    let fixture = valid_fixture();
    assert!(verify_mf_update_metadata(&fixture.metadata, &fixture.signature, None, query(), 4).is_err());

    // Assinado por outra chave que não a confiável.
    let other = valid_fixture();
    let mut forged = valid_fixture();
    forged.signature = other.signature;
    assert!(verify_mf(&forged, None, 4).is_err());

    // Mesma chave, mas com o contexto de assinatura do RustDesk.
    let rustdesk_context = sign_fixture_with_context(metadata(), KEY_ID, RUSTDESK_CONTEXT);
    assert!(verify_mf(&rustdesk_context, None, 4).is_err());

    // Metadados no formato do RustDesk (id de chave, app e pacote deles).
    let mut rustdesk_metadata = metadata();
    rustdesk_metadata["app"] = json!("rustdesk");
    rustdesk_metadata["package_id"] = json!("rustdesk");
    rustdesk_metadata["signature_key_id"] = json!("2026-ed25519-main");
    let rustdesk_fixture =
        sign_fixture_with_context(rustdesk_metadata, "2026-ed25519-main", RUSTDESK_CONTEXT);
    assert!(verify_mf(&rustdesk_fixture, None, 4).is_err());
    assert!(verify_mf_update_metadata(
        &rustdesk_fixture.metadata,
        &rustdesk_fixture.signature,
        None,
        query(),
        4
    )
    .is_err());
}

#[test]
fn mf_rejects_artifact_from_other_repository_or_file() {
    for url in [
        "https://github.com/rustdesk/rustdesk/releases/download/mf-v1.5.5-r5/MFSuporte-x86_64.exe",
        "https://github.com/rustdesk/rustdesk/releases/download/v1.4.6/MFSuporte-x86_64.exe",
        "https://github.com/other/mf-suporte/releases/download/mf-v1.5.5-r5/MFSuporte-x86_64.exe",
        "https://github.com/matheusfns27/other/releases/download/mf-v1.5.5-r5/MFSuporte-x86_64.exe",
        "https://example.com/matheusfns27/mf-suporte/releases/download/mf-v1.5.5-r5/MFSuporte-x86_64.exe",
        "http://github.com/matheusfns27/mf-suporte/releases/download/mf-v1.5.5-r5/MFSuporte-x86_64.exe",
        "https://github.com/matheusfns27/mf-suporte/releases/latest/download/MFSuporte-x86_64.exe",
    ] {
        let mut invalid_metadata = metadata();
        invalid_metadata["artifacts"][0]["url"] = json!(url);
        assert!(verify_mf(&sign_fixture(invalid_metadata, KEY_ID), None, 4).is_err(), "{url}");
    }
    // Prefixo certo, mas outro arquivo (ex.: o instalador do RustDesk).
    let mut other_file = metadata();
    other_file["artifacts"][0]["file_name"] = json!("rustdesk-1.5.5-x86_64.exe");
    other_file["artifacts"][0]["url"] = json!(format!("{PREFIX}rustdesk-1.5.5-x86_64.exe"));
    assert!(verify_mf(&sign_fixture(other_file, KEY_ID), None, 4).is_err());
}

#[test]
fn mf_ignores_release_not_newer_than_installed() {
    // N igual ou menor que o instalado: assinatura válida, mas nada a instalar.
    let fixture = valid_fixture();
    assert!(verify_mf(&fixture, None, 5).expect("verified").is_none());
    assert!(verify_mf(&fixture, None, 6).expect("verified").is_none());
    let older = sign_fixture(metadata_for_release("mf-v1.5.5-r3", "1.5.5-r3"), KEY_ID);
    assert!(verify_mf(&older, None, 4).expect("verified").is_none());
    assert!(verify_mf(&older, Some("mf-v1.5.5-r3"), 4)
        .expect("verified")
        .is_none());
    // Mesmo com versão do RustDesk maior, o que manda é o N.
    let higher_base = sign_fixture(metadata_for_release("mf-v1.6.0-r4", "1.6.0-r4"), KEY_ID);
    assert!(verify_mf(&higher_base, None, 4).expect("verified").is_none());
    let newer = sign_fixture(metadata_for_release("mf-v1.5.5-r12", "1.5.5-r12"), KEY_ID);
    assert_eq!(
        12,
        verify_mf(&newer, None, 4)
            .expect("verified")
            .expect("newer")
            .release
    );
}

#[test]
fn mf_rejects_release_id_mismatch_or_invalid_tag() {
    let fixture = valid_fixture();
    // Baixado da pasta de outra tag (metadados antigos reenviados).
    assert!(verify_mf(&fixture, Some("mf-v1.5.5-r6"), 4).is_err());
    for (release_id, version) in [
        ("v1.4.6", "1.4.6"),
        ("mf-v1.5.5", "1.5.5"),
        ("mf-v1.5.5-r05", "1.5.5-r5"),
        ("mf-v1.5.5-r0", "1.5.5-r0"),
    ] {
        let invalid = sign_fixture(metadata_for_release(release_id, version), KEY_ID);
        assert!(verify_mf(&invalid, None, 0).is_err(), "{release_id}");
    }
    // Versão assinada diferente da derivada da tag.
    let mut wrong_version = metadata();
    wrong_version["version"] = json!("1.5.5-r6");
    assert!(verify_mf(&sign_fixture(wrong_version, KEY_ID), None, 4).is_err());
}

#[test]
fn mf_rejects_malformed_sha256() {
    let too_long = format!("{SHA256}0");
    for sha256 in ["", "not-a-sha256", &SHA256[..63], too_long.as_str()] {
        let mut invalid = metadata();
        invalid["artifacts"][0]["sha256"] = json!(sha256);
        assert!(verify_mf(&sign_fixture(invalid, KEY_ID), None, 4).is_err(), "{sha256}");
    }
}

#[test]
fn verifies_metadata_generated_by_python_signing_script_fixture() {
    // Gerado por ferramentas/assinar-atualizacao.py (montar_metadados + assinar) com a semente
    // de TESTE sha256("mf-suporte chave de teste dos vetores rust") e um exe de 8 bytes "MZ-teste".
    let metadata = br#"{"app":"mfsuporte","artifacts":[{"arch":"x86_64","file_name":"MFSuporte-x86_64.exe","format":"exe","platform":"windows","sha256":"9335348808c9f6a81426b67eec4c22700ea67df06e079d08fc0a09302e39ce40","size":8,"url":"https://github.com/matheusfns27/mf-suporte/releases/download/mf-v1.5.5-r5/MFSuporte-x86_64.exe"}],"package_id":"mfsuporte","published_at":"2026-12-16T00:00:00Z","release_id":"mf-v1.5.5-r5","schema_version":1,"signature_key_id":"2026-mfsuporte-ed25519","version":"1.5.5-r5"}"#;
    let signature = br#"{"algorithm":"ed25519","key_id":"2026-mfsuporte-ed25519","schema_version":1,"signature":"oz4o85e3SfKlx72hXpGrAI490bRkaQCNra2FqGrQpechforw5ibed9MrkIpq6d5XcMxCUgPFqLoIZM5H4eJeAw=="}"#;
    let trusted_keys = [key([
        8, 116, 57, 4, 195, 147, 254, 53, 156, 143, 255, 49, 181, 190, 60, 181, 97, 250, 29, 35,
        138, 213, 137, 163, 21, 58, 206, 141, 119, 248, 240, 162,
    ])];

    let release = mf::verify_mf_update_metadata_with_keys(
        metadata,
        signature,
        Some("mf-v1.5.5-r5"),
        query(),
        4,
        &trusted_keys,
    )
    .expect("Python-generated update metadata verifies")
    .expect("newer release");
    assert_eq!(EXE_URL, release.artifact.url);
    assert_eq!(8, release.artifact.size);
    assert_eq!(
        "9335348808c9f6a81426b67eec4c22700ea67df06e079d08fc0a09302e39ce40",
        release.artifact.sha256
    );

    // Um byte alterado nos metadados invalida a assinatura.
    let mut tampered = metadata.to_vec();
    let position = tampered
        .windows(8)
        .position(|window| window == b"\"size\":8")
        .expect("size field")
        + 7;
    tampered[position] = b'9';
    assert!(mf::verify_mf_update_metadata_with_keys(
        &tampered,
        signature,
        None,
        query(),
        4,
        &trusted_keys
    )
    .is_err());
}

#[cfg(target_os = "macos")]
#[path = "update_metadata/offline_tests.rs"]
mod offline_tests;
