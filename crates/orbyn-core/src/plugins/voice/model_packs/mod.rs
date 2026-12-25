//! On-demand SHA-256 verified voice model pack listing and downloader (`~/.orbyn/models/voice/`).

#[cfg(test)]
mod tests;

use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use orbyn_voice::models::{
    MODEL_DIR_ENV_VAR, VoiceModelFile, VoiceModelManifest, sha256_file, validate_relative_path,
};
use orbyn_voice::turn_detector::probe_active_turn_backend;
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
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

pub(crate) fn encode_hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn canonical_download_dir(fallback: &Path) -> PathBuf {
    if let Some(d) = std::env::var_os(MODEL_DIR_ENV_VAR).filter(|v| !v.is_empty()) {
        return PathBuf::from(d);
    }
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(key).filter(|v| !v.is_empty()).map_or_else(
        || fallback.to_path_buf(),
        |h| PathBuf::from(h).join(".orbyn/models/voice"),
    )
}

fn inv(msg: impl Into<String>) -> CoreError {
    CoreError::Invalid(msg.into())
}
fn fail(msg: impl Into<String>) -> CoreError {
    CoreError::UpdateFailed(msg.into())
}

pub(crate) fn validate_download_url(url: &reqwest::Url, allow_http: bool) -> Result<()> {
    let scheme = url.scheme();
    if !(scheme == "https" || (allow_http && scheme == "http")) {
        return Err(inv(format!("URL must use HTTPS (got '{scheme}').")));
    }
    if allow_http {
        return Ok(());
    }
    let host = url.host_str().ok_or_else(|| inv("URL missing host."))?;
    let t = host.trim_matches(['[', ']']).trim_end_matches('.');
    let bad = |ip: Ipv4Addr| {
        ip.is_loopback()
            || ip.is_private()
            || ip.is_link_local()
            || ip.is_unspecified()
            || ip.is_multicast()
            || ip.is_broadcast()
    };
    let blocked = match (t.parse::<Ipv4Addr>(), t.parse::<Ipv6Addr>()) {
        (Ok(ip), _) => bad(ip),
        (_, Ok(ip)) => {
            let s = ip.segments()[0];
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (s & 0xfe00) == 0xfc00
                || (s & 0xffc0) == 0xfe80
                || ip.to_ipv4_mapped().is_some_and(bad)
        }
        _ => {
            let lo = t.to_ascii_lowercase();
            lo == "localhost" || lo.ends_with(".localhost") || lo.ends_with(".local")
        }
    };
    if blocked {
        return Err(inv("URL host not allowed (loopback/private/local)."));
    }
    Ok(())
}

fn ensure_no_symlinks(base: &Path, rel: &Path) -> Result<()> {
    let mut cur = base.to_path_buf();
    for comp in std::iter::once(None).chain(rel.components().map(Some)) {
        if let Some(c) = comp {
            cur.push(c);
        }
        if std::fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(inv("Symlink inside voice models directory."));
        }
    }
    Ok(())
}

async fn download_and_verify_file(
    client: &reqwest::Client,
    dir: &Path,
    f: &VoiceModelFile,
    allow_http: bool,
) -> Result<u64> {
    let rel = Path::new(&f.relative_path);
    validate_relative_path(&f.relative_path).map_err(|e| inv(e.to_string()))?;
    let url = reqwest::Url::parse(&f.url).map_err(|e| inv(format!("URL: {e}")))?;
    validate_download_url(&url, allow_http)?;
    ensure_no_symlinks(dir, rel)?;

    let (dest, expected) = (dir.join(rel), f.sha256.to_ascii_lowercase());
    let already_ok = std::fs::symlink_metadata(&dest)
        .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink() && m.len() == f.size_bytes)
        && sha256_file(&dest).is_ok_and(|a| a == expected);
    if already_ok {
        return Ok(0);
    }
    let parent = dest.parent().unwrap_or(dir);
    tokio::fs::create_dir_all(parent).await?;
    ensure_no_symlinks(dir, rel)?;

    let temp = parent.join(format!(".{}.part", new_id()));
    let mut guard = TempFileGuard(Some(temp.clone()));
    let mut resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| fail(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(fail(format!("HTTP {}", resp.status().as_u16())));
    }
    let mut out = tokio::fs::File::create(&temp).await?;
    let (mut hasher, mut total) = (Sha256::new(), 0u64);
    while let Some(chunk) = resp.chunk().await.map_err(|e| fail(e.to_string()))? {
        total = total.saturating_add(chunk.len() as u64);
        if total > f.size_bytes {
            return Err(CoreError::PackTampered(format!(
                "'{}' exceeded size.",
                f.relative_path
            )));
        }
        hasher.update(&chunk);
        out.write_all(&chunk).await?;
    }
    out.sync_all().await?;
    drop(out);

    if total != f.size_bytes || encode_hex_lower(&hasher.finalize()) != expected {
        return Err(CoreError::PackTampered(format!(
            "Checksum mismatch for '{}'.",
            f.relative_path
        )));
    }
    ensure_no_symlinks(dir, rel)?;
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
    let id = pack_id.trim();
    if id.is_empty() {
        return Err(inv("pack_id is required."));
    }
    let pack = manifest
        .pack(id)
        .ok_or_else(|| inv(format!("Unknown pack '{id}'.")))?;
    tokio::fs::create_dir_all(target_dir).await?;
    let redirect = RedirectPolicy::custom(move |a| {
        match (
            a.previous().len() >= 5,
            validate_download_url(a.url(), allow_http).is_ok(),
        ) {
            (true, _) => a.error("too many redirects"),
            (false, true) => a.follow(),
            (false, false) => a.error("disallowed redirect target"),
        }
    });
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .redirect(redirect)
        .build()
        .map_err(|e| fail(e.to_string()))?;
    let mut downloaded = 0u64;
    for f in &pack.files {
        let n = download_and_verify_file(&client, target_dir, f, allow_http).await?;
        downloaded = downloaded.saturating_add(n);
    }
    manifest
        .verify_pack(id, target_dir)
        .map_err(|e| CoreError::PackTampered(e.to_string()))?;
    Ok(downloaded)
}

impl VoiceService {
    pub fn list_voice_model_packs(&self) -> Result<VoiceModelPacksResponse> {
        let m = VoiceModelManifest::embedded().map_err(|e| CoreError::Internal(e.to_string()))?;
        let resolver = self.model_dir_resolver();
        let packs = m
            .packs
            .iter()
            .map(|p| VoiceModelPackStatus {
                id: p.id.clone(),
                name: p.name.clone(),
                description: p.description.clone(),
                approx_size_mb: p.approx_size_mb,
                required: p.required,
                default: p.default,
                installed: m.resolve_pack(&p.id, &resolver).is_ok(),
                size_bytes: p.files.iter().map(|f| f.size_bytes).sum(),
            })
            .collect();
        let res = self.inner.app_resources_dir.as_deref();
        let dir = canonical_download_dir(&self.inner.models_dir);
        Ok(VoiceModelPacksResponse {
            packs,
            active_turn_detector: probe_active_turn_backend(&resolver, res).to_owned(),
            models_dir: dir.display().to_string(),
        })
    }

    pub async fn download_voice_model_pack(
        &self,
        pack_id: &str,
    ) -> Result<VoiceModelDownloadResponse> {
        let m = VoiceModelManifest::embedded().map_err(|e| CoreError::Internal(e.to_string()))?;
        let dir = canonical_download_dir(&self.inner.models_dir);
        let bytes_downloaded = download_pack_into_dir(&m, pack_id, &dir, false).await?;
        let st = self.list_voice_model_packs()?;
        let pack_id = pack_id.trim().to_owned();
        let installed = st.packs.iter().any(|p| p.id == pack_id && p.installed);
        Ok(VoiceModelDownloadResponse {
            ok: true,
            pack_id,
            installed,
            bytes_downloaded,
            active_turn_detector: st.active_turn_detector,
            packs: st.packs,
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
