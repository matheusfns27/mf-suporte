use crate::{
    common::{
        mf_latest_update_metadata_url, mf_release_download_prefix, release_id_from_update_url,
        MF_GITHUB_OWNER, MF_GITHUB_REPO, MF_RELEASE, MF_UPDATE_METADATA_FILE,
    },
    hbbs_http::create_http_client_with_url_strict,
    update_metadata::{MfVerifiedRelease, UpdateArtifactQuery, VerifiedUpdateArtifact},
};
use super::{FalhaAtualizacao, TipoFalha};
use hbb_common::{anyhow::anyhow, bail, ResultType};
use std::{
    io::Read,
    path::{Component, Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

const UPDATE_SIDECAR_HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const UPDATE_METADATA_SIDECAR_MAX_BYTES: u64 = 1024 * 1024;

lazy_static::lazy_static! {
    static ref VERIFIED_UPDATE_ARTIFACT: Mutex<Option<VerifiedUpdateArtifact>> = Mutex::new(None);
}

pub(crate) fn current_update_platform() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "windows"
    }
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::env::consts::OS
    }
}

pub(crate) fn current_update_arch() -> &'static str {
    #[cfg(all(target_os = "windows", not(feature = "flutter")))]
    {
        "x86"
    }
    #[cfg(not(all(target_os = "windows", not(feature = "flutter"))))]
    {
        std::env::consts::ARCH
    }
}

pub(crate) fn current_update_format(update_msi: bool) -> &'static str {
    #[cfg(any(
        not(target_os = "windows"),
        all(target_os = "windows", not(feature = "flutter"))
    ))]
    let _ = update_msi;
    #[cfg(all(target_os = "windows", feature = "flutter"))]
    {
        if update_msi {
            return "msi";
        }
        "exe"
    }
    #[cfg(all(target_os = "windows", not(feature = "flutter")))]
    {
        "exe"
    }
    #[cfg(target_os = "macos")]
    {
        "dmg"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "unknown"
    }
}

pub fn current_update_artifact_query(update_msi: bool) -> UpdateArtifactQuery<'static> {
    UpdateArtifactQuery {
        platform: current_update_platform(),
        arch: current_update_arch(),
        format: current_update_format(update_msi),
    }
}

pub fn verified_update_artifact_for_release_page_url(
    release_page_url: &str,
    query: UpdateArtifactQuery<'_>,
) -> ResultType<VerifiedUpdateArtifact> {
    let artifact = verified_update_artifact_from_release_page_url(release_page_url, &query)?;
    *VERIFIED_UPDATE_ARTIFACT.lock().unwrap() = Some(artifact.clone());
    Ok(artifact)
}

pub fn verified_update_artifact_for_download_url(
    download_url: &str,
) -> ResultType<VerifiedUpdateArtifact> {
    VERIFIED_UPDATE_ARTIFACT
        .lock()
        .unwrap()
        .as_ref()
        .filter(|artifact| artifact.url == download_url)
        .cloned()
        .ok_or_else(|| hbb_common::anyhow::anyhow!("update artifact was not verified"))
}

// MF Suporte: `update_url` é a página da release do fork (ver common::mf_release_page_url).
// Baixa os metadados assinados da pasta daquela tag e exige que a tag assinada seja a mesma
// e mais nova que a instalada.
pub(super) fn verified_update_artifact_from_release_page_url(
    update_url: &str,
    query: &UpdateArtifactQuery<'_>,
) -> ResultType<VerifiedUpdateArtifact> {
    let release_id = release_id_from_update_url(update_url)?;
    let metadata_url = format!(
        "{}{}",
        mf_release_download_prefix(&release_id),
        MF_UPDATE_METADATA_FILE
    );
    let signature_url = format!("{metadata_url}.sig");
    let metadata_bytes = fetch_update_sidecar_bytes(&metadata_url)?;
    let signature_bytes = fetch_update_sidecar_bytes(&signature_url)?;
    match crate::update_metadata::verify_mf_update_metadata(
        &metadata_bytes,
        &signature_bytes,
        Some(release_id.as_str()),
        *query,
        MF_RELEASE,
    )
    .map_err(|e| FalhaAtualizacao::nova(TipoFalha::Assinatura, e))?
    {
        Some(release) => Ok(release.artifact),
        None => bail!(
            "Signed release {} is not newer than the installed release r{}",
            release_id,
            MF_RELEASE
        ),
    }
}

// MF Suporte: consulta a release mais recente do fork ("latest", sem prerelease nem rascunho).
// Ok(None) = metadados válidos, mas a versão assinada não é mais nova que a instalada.
pub(crate) fn latest_verified_mf_release() -> ResultType<Option<MfVerifiedRelease>> {
    let update_format = current_update_format(false);
    if update_format == "unknown" {
        return Ok(None);
    }
    let query = UpdateArtifactQuery {
        platform: current_update_platform(),
        arch: current_update_arch(),
        format: update_format,
    };
    let metadata_url = mf_latest_update_metadata_url();
    let signature_url = format!("{metadata_url}.sig");
    let metadata_bytes = fetch_update_sidecar_bytes(&metadata_url)?;
    let signature_bytes = fetch_update_sidecar_bytes(&signature_url)?;
    crate::update_metadata::verify_mf_update_metadata(
        &metadata_bytes,
        &signature_bytes,
        None,
        query,
        MF_RELEASE,
    )
    .map_err(|e| FalhaAtualizacao::nova(TipoFalha::Assinatura, e))
}

fn fetch_update_sidecar_bytes(url: &str) -> ResultType<Vec<u8>> {
    let client = create_http_client_with_url_strict(url)?;
    let mut response = client
        .get(url)
        .timeout(UPDATE_SIDECAR_HTTP_REQUEST_TIMEOUT)
        .send()?;
    if !response.status().is_success() {
        return Err(FalhaAtualizacao::nova(
            TipoFalha::Http(response.status().as_u16()),
            anyhow!(
                "Failed to download update metadata sidecar: {}",
                response.status()
            ),
        ));
    }
    read_limited_response_bytes(
        &mut response,
        UPDATE_METADATA_SIDECAR_MAX_BYTES,
        "Update metadata sidecar",
    )
}

fn read_limited_response_bytes<R: Read>(
    reader: &mut R,
    limit: u64,
    what: &str,
) -> ResultType<Vec<u8>> {
    let mut limited_reader = reader.take(limit.saturating_add(1));
    let mut bytes = Vec::new();
    limited_reader.read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        bail!("{what} exceeds maximum allowed size of {limit} bytes");
    }
    Ok(bytes)
}

pub fn get_update_download_file_from_url(url: &str) -> Option<PathBuf> {
    let parsed = url::Url::parse(url).ok()?;
    // Check the raw prefix before Url normalizes default ports.
    if !url.starts_with("https://github.com/")
        || parsed.scheme() != "https"
        || parsed.host_str() != Some("github.com")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }

    let mut segments = parsed.path_segments()?;
    let owner = segments.next()?;
    let repo = segments.next()?;
    let releases = segments.next()?;
    let download = segments.next()?;
    let tag = segments.next()?;
    let filename = segments.next()?;

    // MF Suporte: só arquivos das releases do fork.
    if owner != MF_GITHUB_OWNER
        || repo != MF_GITHUB_REPO
        || releases != "releases"
        || download != "download"
        || tag.is_empty()
        || segments.next().is_some()
        || !is_plain_update_filename(filename)
    {
        return None;
    }

    Some(std::env::temp_dir().join(filename))
}

fn is_plain_update_filename(filename: &str) -> bool {
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains(':')
    {
        return false;
    }

    let mut components = Path::new(filename).components();
    matches!(
        components.next(),
        Some(Component::Normal(name)) if name.to_str() == Some(filename)
    ) && components.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_download_file_accepts_expected_github_asset_urls() {
        let file = get_update_download_file_from_url(
            "https://github.com/matheusfns27/mf-suporte/releases/download/mf-v1.5.5-r5/MFSuporte-x86_64.exe",
        )
        .expect("valid GitHub release asset URL");

        assert_eq!(
            file.file_name().and_then(|name| name.to_str()),
            Some("MFSuporte-x86_64.exe")
        );
    }

    #[test]
    fn update_download_file_rejects_untrusted_or_malformed_urls() {
        for url in [
            // Repositório do RustDesk: nunca aceito no MF Suporte.
            "https://github.com/rustdesk/rustdesk/releases/download/1.4.0/rustdesk-1.4.0-x86_64.exe",
            "https://github.com/matheusfns27/other/releases/download/1/MFSuporte-x86_64.exe",
            "https://github.com/matheusfns27/mf-suporte/releases/latest/download/MFSuporte-x86_64.exe/x",
            "http://github.com/matheusfns27/mf-suporte/releases/download/1/MFSuporte.exe",
            "https://example.com/rustdesk.exe",
            "https://github.com/other/project/releases/download/1/rustdesk.exe",
            "https://github.com/matheusfns27/mf-suporte/releases/download/1/",
            "https://github.com/matheusfns27/mf-suporte/releases/download/1/nested/rustdesk.exe",
            "https://github.com/matheusfns27/mf-suporte/releases/download/1/C:rustdesk.exe",
            "https://user@github.com/matheusfns27/mf-suporte/releases/download/1/rustdesk.exe",
            "https://github.com:443/matheusfns27/mf-suporte/releases/download/1/rustdesk.exe",
            "https://github.com/matheusfns27/mf-suporte/releases/download/1/rustdesk.exe?download=1",
            "https://github.com/matheusfns27/mf-suporte/releases/download/1/rustdesk.exe#download",
            "not a url",
        ] {
            assert!(get_update_download_file_from_url(url).is_none(), "{url}");
        }
    }
}
