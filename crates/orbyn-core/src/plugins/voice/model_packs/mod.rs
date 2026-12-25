//! On-demand SHA-256 verified voice model pack listing and downloader (`~/.orbyn/models/voice/`).

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::time::Duration;

use orbyn_voice::models::{
    MODEL_DIR_ENV_VAR, VoiceModelFile, VoiceModelManifest, sha256_file, validate_relative_path,
};
use orbyn_voice::turn_detector::HybridTurnDetector;
use reqwest::redirect::Policy as RedirectPolicy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::new_id;

use super::VoiceService;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceModelPackStatus {
    pub id: String,
    pub name: String,
    pub description: String,
    pub approx_size_mb: u32,
    pub required: bool,
    pub default: bool,
    pub installed: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceModelPacksResponse {
    pub packs: Vec<VoiceModelPackStatus>,
    pub active_turn_detector: String,
    pub models_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceModelDownloadRequest {
    pub pack_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceModelDownloadResponse {
    pub ok: bool,
    pub pack_id: String,
    pub installed: bool,
    pub bytes_downloaded: u64,
    pub active_turn_detector: String,
    pub packs: Vec<VoiceModelPackStatus>,
}

struct TempFileGuard(Option<PathBuf>);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn canonical_download_dir(fallback_dir: &Path) -> PathBuf {
    if let Some(d) = std::env::var_os(MODEL_DIR_ENV_VAR).filter(|v| !v.is_empty()) {
        return PathBuf::from(d);
    }
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE");
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME");
    home.filter(|v| !v.is_empty())
        .map(|h| PathBuf::from(h).join(".orbyn").join("models").join("voice"))
        .unwrap_or_else(|| fallback_dir.to_path_buf())
}

fn is_allowed_scheme(scheme: &str, allow_http: bool) -> bool {
    scheme == "https" || (allow_http && scheme == "http")
}

async fn download_and_verify_file(
    client: &reqwest::Client,
    models_dir: &Path,
    file: &VoiceModelFile,
    allow_http: bool,
) -> Result<u64> {
    validate_relative_path(&file.relative_path).map_err(|e| CoreError::Invalid(e.to_string()))?;
    let url = reqwest::Url::parse(&file.url)
        .map_err(|e| CoreError::Invalid(format!("Invalid manifest URL: {e}")))?;
    if !is_allowed_scheme(url.scheme(), allow_http) {
        return Err(CoreError::Invalid(format!(
            "Voice model URL must use HTTPS (got '{}').",
            url.scheme()
        )));
    }
    let dest = models_dir.join(&file.relative_path);
    if std::fs::metadata(&dest).is_ok_and(|m| m.is_file() && m.len() == file.size_bytes)
        && sha256_file(&dest).is_ok_and(|a| a == file.sha256.to_ascii_lowercase())
    {
        return Ok(0);
    }
    let parent = dest.parent().unwrap_or(models_dir);
    tokio::fs::create_dir_all(parent).await?;
    let temp = parent.join(format!(".{}.part", new_id()));
    let mut guard = TempFileGuard(Some(temp.clone()));

    let mut resp = client.get(url).send().await.map_err(|e| {
        CoreError::UpdateFailed(format!("Download '{}' failed: {e}", file.relative_path))
    })?;
    if !resp.status().is_success() {
        return Err(CoreError::UpdateFailed(format!(
            "Download '{}' returned HTTP {}.",
            file.relative_path,
            resp.status().as_u16()
        )));
    }
    let mut out = tokio::fs::File::create(&temp).await?;
    let (mut hasher, mut total) = (Sha256::new(), 0u64);
    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        CoreError::UpdateFailed(format!("Stream '{}' failed: {e}", file.relative_path))
    })? {
        total = total.saturating_add(chunk.len() as u64);
        if total > file.size_bytes {
            return Err(CoreError::PackTampered(format!(
                "'{}' exceeded {} bytes.",
                file.relative_path, file.size_bytes
            )));
        }
        hasher.update(&chunk);
        out.write_all(&chunk).await?;
    }
    out.flush().await?;
    out.sync_all().await?;
    drop(out);
    let actual_sha = encode_hex_lower(&hasher.finalize());
    if total != file.size_bytes || actual_sha != file.sha256.to_ascii_lowercase() {
        return Err(CoreError::PackTampered(format!(
            "Integrity mismatch for '{}' ({total}/{}, {actual_sha}).",
            file.relative_path, file.size_bytes
        )));
    }
    tokio::fs::rename(&temp, &dest).await?;
    guard.0 = None;
    Ok(total)
}

pub(crate) async fn download_pack_into_dir(
    manifest: &VoiceModelManifest,
    pack_id: &str,
    target_dir: &Path,
    allow_http: bool,
) -> Result<u64> {
    let trimmed = pack_id.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid("pack_id is required.".into()));
    }
    let pack = manifest
        .pack(trimmed)
        .ok_or_else(|| CoreError::Invalid(format!("Unknown voice model pack '{trimmed}'.")))?;
    tokio::fs::create_dir_all(target_dir).await?;
    let redirect = RedirectPolicy::custom(move |a| {
        if a.previous().len() >= 5 {
            a.error("too many redirects")
        } else if is_allowed_scheme(a.url().scheme(), allow_http) {
            a.follow()
        } else {
            a.error("refused non-HTTPS redirect")
        }
    });
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .redirect(redirect)
        .build()
        .map_err(|e| CoreError::UpdateFailed(format!("HTTP client error: {e}")))?;
    let mut downloaded = 0u64;
    for file in &pack.files {
        downloaded = downloaded
            .saturating_add(download_and_verify_file(&client, target_dir, file, allow_http).await?);
    }
    manifest.verify_pack(trimmed, target_dir).map_err(|e| {
        CoreError::PackTampered(format!("Pack '{trimmed}' verification failed: {e}"))
    })?;
    Ok(downloaded)
}

impl VoiceService {
    pub fn list_voice_model_packs(&self) -> Result<VoiceModelPacksResponse> {
        let manifest =
            VoiceModelManifest::embedded().map_err(|e| CoreError::Internal(e.to_string()))?;
        let resolver = self.model_dir_resolver();
        let packs = manifest
            .packs
            .iter()
            .map(|p| VoiceModelPackStatus {
                id: p.id.clone(),
                name: p.name.clone(),
                description: p.description.clone(),
                approx_size_mb: p.approx_size_mb,
                required: p.required,
                default: p.default,
                installed: manifest.resolve_pack(&p.id, &resolver).is_ok(),
                size_bytes: p.files.iter().map(|f| f.size_bytes).sum(),
            })
            .collect();
        let active_turn_detector = HybridTurnDetector::from_resolver(&resolver)
            .active_backend()
            .to_owned();
        let models_dir = canonical_download_dir(&self.inner.models_dir)
            .display()
            .to_string();
        Ok(VoiceModelPacksResponse {
            packs,
            active_turn_detector,
            models_dir,
        })
    }

    pub async fn download_voice_model_pack(
        &self,
        pack_id: &str,
    ) -> Result<VoiceModelDownloadResponse> {
        let manifest =
            VoiceModelManifest::embedded().map_err(|e| CoreError::Internal(e.to_string()))?;
        let target_dir = canonical_download_dir(&self.inner.models_dir);
        let bytes_downloaded =
            download_pack_into_dir(&manifest, pack_id, &target_dir, false).await?;
        let status = self.list_voice_model_packs()?;
        let trimmed = pack_id.trim().to_owned();
        let installed = status.packs.iter().any(|p| p.id == trimmed && p.installed);
        Ok(VoiceModelDownloadResponse {
            ok: true,
            pack_id: trimmed,
            installed,
            bytes_downloaded,
            active_turn_detector: status.active_turn_detector,
            packs: status.packs,
        })
    }
}

impl Core {
    pub fn list_voice_model_packs(&self) -> Result<VoiceModelPacksResponse> {
        self.voice.list_voice_model_packs()
    }

    pub async fn download_voice_model_pack(
        &self,
        pack_id: &str,
    ) -> Result<VoiceModelDownloadResponse> {
        self.voice.download_voice_model_pack(pack_id).await
    }
}
