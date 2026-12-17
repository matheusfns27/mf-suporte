// MF Suporte: verificação dos metadados assinados de uma release do fork.
//
// Os metadados (mfsuporte-update.json) e a assinatura (.sig) vêm do GitHub do fork. Nada aqui
// é confiável antes da assinatura: o cabeçalho lido sem verificar só serve para montar as
// exigências que a verificação completa confere em seguida (release_id, versão, prefixo da URL).
use super::{
    verify_update_metadata_with_options, ArtifactUrlPolicy, MetadataRequirements,
    TrustedUpdateKey, UpdateArtifactQuery, VerificationOptions, VerifiedUpdateArtifact,
    PUBLIC_UPDATE_PACKAGE_ID, TRUSTED_UPDATE_KEYS,
};
use crate::common::{
    mf_release_download_prefix, mf_release_from_release_id, MF_UPDATE_ARTIFACT_FILE,
};
use hbb_common::{anyhow::Context, bail, ResultType};
use serde_derive::Deserialize;

/// Release verificada e mais nova que a instalada.
#[derive(Clone)]
pub(crate) struct MfVerifiedRelease {
    /// Tag assinada, ex.: "mf-v1.5.5-r5".
    pub release_id: String,
    /// Número N da tag assinada.
    pub release: u32,
    pub artifact: VerifiedUpdateArtifact,
}

#[derive(Deserialize)]
struct MfMetadataHeader {
    release_id: String,
}

/// Verifica os metadados de uma release do MF Suporte com a chave embutida.
///
/// - `expected_release_id`: `Some(tag)` quando os arquivos foram baixados da pasta daquela tag
///   (a tag assinada tem de ser a mesma); `None` para o endereço "latest".
/// - `current_release`: MF_RELEASE do executável em execução.
///
/// Devolve `Ok(None)` quando tudo confere mas a release assinada não é mais nova
/// (N menor ou igual ao instalado): proteção contra downgrade e reenvio de metadados antigos.
pub(crate) fn verify_mf_update_metadata(
    metadata_bytes: &[u8],
    signature_bytes: &[u8],
    expected_release_id: Option<&str>,
    artifact: UpdateArtifactQuery<'_>,
    current_release: u32,
) -> ResultType<Option<MfVerifiedRelease>> {
    verify_mf_update_metadata_with_keys(
        metadata_bytes,
        signature_bytes,
        expected_release_id,
        artifact,
        current_release,
        TRUSTED_UPDATE_KEYS,
    )
}

pub(super) fn verify_mf_update_metadata_with_keys(
    metadata_bytes: &[u8],
    signature_bytes: &[u8],
    expected_release_id: Option<&str>,
    artifact: UpdateArtifactQuery<'_>,
    current_release: u32,
    trusted_keys: &[TrustedUpdateKey],
) -> ResultType<Option<MfVerifiedRelease>> {
    // Cabeçalho ainda não verificado: só define o que a assinatura precisa confirmar.
    let header: MfMetadataHeader =
        serde_json::from_slice(metadata_bytes).context("invalid update metadata JSON")?;
    if let Some(expected) = expected_release_id {
        if header.release_id != expected {
            bail!("update metadata release id mismatch");
        }
    }
    let (expected_version, release) = mf_release_from_release_id(&header.release_id)?;
    let prefix = mf_release_download_prefix(&header.release_id);
    // Assinatura (chave e contexto do MF Suporte), schema, app, pacote, versão, tag,
    // artefato da plataforma, sha256 bem formado e URL exatamente com o prefixo da tag.
    let verified = verify_update_metadata_with_options(
        metadata_bytes,
        signature_bytes,
        VerificationOptions {
            requirements: MetadataRequirements {
                expected_version: expected_version.as_str(),
                expected_release_id: header.release_id.as_str(),
                artifact,
            },
            expected_package_id: PUBLIC_UPDATE_PACKAGE_ID,
            artifact_url_policy: ArtifactUrlPolicy::ExactPrefix(prefix.as_str()),
            trusted_keys,
        },
    )?;
    if verified.url != format!("{prefix}{MF_UPDATE_ARTIFACT_FILE}") {
        bail!("update artifact is not {}", MF_UPDATE_ARTIFACT_FILE);
    }
    if release <= current_release {
        return Ok(None);
    }
    Ok(Some(MfVerifiedRelease {
        release_id: header.release_id,
        release,
        artifact: verified,
    }))
}
