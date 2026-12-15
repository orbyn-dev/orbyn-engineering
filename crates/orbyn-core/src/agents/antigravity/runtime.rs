//! Managed Antigravity (`agy`) CLI resolution, manifest verification, SHA-512 download,
//! pure-Rust single-file archive extraction, ACP initialize verification, and atomic activation.

use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use flate2::read::GzDecoder;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha512};
use tar::{Archive, EntryType};
use tokio::process::Command;

use super::profile::{ScopedDir, is_symlink, set_dir_owner_only, set_unix_mode, unlock_tree};
pub use super::{validate_acp_executable, validate_initialize_response};
use crate::error::{CoreError, Result};

pub const ANTIGRAVITY_CLI_MANIFEST_BASE: &str =
    "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests";
pub const ANTIGRAVITY_ASSET_URL_PREFIX: &str =
    "https://storage.googleapis.com/antigravity-public/antigravity-cli/";
pub const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_EXECUTABLE_BYTES: u64 = 512 * 1024 * 1024;
pub const MIN_ANTIGRAVITY_VERSION: (u64, u64, u64) = (1, 5, 1);

const RELEASE_RECORD: &str = ".install-complete.json";
const ACTIVE_FILE: &str = "active.json";
const RECORD_MAX_BYTES: u64 = 8 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetFormat {
    #[serde(rename = "tar.gz")]
    TarGz,
    #[serde(rename = "executable")]
    Executable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AntigravityCliReleaseAsset {
    pub version: String,
    pub url: String,
    pub sha512: String,
    pub executable_name: String,
    pub format: AssetFormat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutableSource {
    Override,
    Path,
    Managed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AntigravityExecutable {
    pub executable_path: PathBuf,
    pub source: ExecutableSource,
    pub version: Option<String>,
    pub managed_version_dir: Option<PathBuf>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActiveRelease {
    release_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstalledRelease {
    release_id: String,
    version: String,
    executable: InstalledExecutable,
}

#[derive(Debug, Serialize, Deserialize)]
struct InstalledExecutable {
    name: String,
    bytes: u64,
}

pub fn platform_dir_name() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    format!("{os}-{arch}")
}

pub fn managed_root_dir(data_dir: &Path) -> PathBuf {
    data_dir
        .join("tools")
        .join("antigravity-acp")
        .join(platform_dir_name())
}

pub fn cli_executable_name() -> &'static str {
    if cfg!(windows) {
        "agy.exe"
    } else {
        "antigravity"
    }
}

pub fn cli_target(os: &str, arch: &str, musl: bool) -> Option<String> {
    let os_norm = match os {
        "darwin" | "macos" => "darwin",
        "linux" => "linux",
        "win32" | "windows" => "windows",
        _ => return None,
    };
    let arch_norm = match arch {
        "x64" | "x86_64" | "amd64" => "amd64",
        "arm64" | "aarch64" => "arm64",
        _ => return None,
    };
    let suffix = if os_norm == "linux" && musl {
        "_musl"
    } else {
        ""
    };
    Some(format!("{os_norm}_{arch_norm}{suffix}"))
}

/// Validates and parses a Google auto-updater manifest JSON value against the strict asset allowlist.
pub fn parse_cli_release(
    value: &Value,
    os: &str,
    arch: &str,
    musl: bool,
) -> Result<AntigravityCliReleaseAsset> {
    let invalid = || CoreError::Invalid("Invalid Antigravity CLI release manifest.".into());
    if cli_target(os, arch, musl).is_none() {
        return Err(CoreError::Unsupported(format!(
            "Google does not publish an Antigravity runtime for {os}-{arch}."
        )));
    }
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    let url = value
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    let sha512 = value
        .get("sha512")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if !is_strict_semver(version)
        || !(sha512.len() == 128 && sha512.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(invalid());
    }
    let (os_tag, os_label) = match os {
        "darwin" | "macos" => ("darwin", "mac"),
        "windows" | "win32" => ("windows", "windows"),
        "linux" => ("linux", "linux"),
        _ => return Err(invalid()),
    };
    let (cpu_folder, cpu_file) = match arch {
        "x64" | "x86_64" | "amd64" => ("x64", "x64"),
        "arm64" | "aarch64" => ("arm", "arm64"),
        _ => return Err(invalid()),
    };
    let (musl_folder, musl_file) = if os_tag == "linux" && musl {
        ("-musl", "_musl")
    } else {
        ("", "")
    };
    let is_windows = os_tag == "windows";
    let ext = if is_windows { "exe" } else { "tar.gz" };
    let expected_suffix =
        format!("/{os_tag}-{cpu_folder}{musl_folder}/cli_{os_label}_{cpu_file}{musl_file}.{ext}");
    let prefix = format!("{ANTIGRAVITY_ASSET_URL_PREFIX}{version}-");
    let rest = url.strip_prefix(&prefix).ok_or_else(invalid)?;
    let slash_idx = rest.find('/').ok_or_else(invalid)?;
    let build_id = &rest[..slash_idx];
    if build_id.is_empty()
        || !build_id.bytes().all(|b| b.is_ascii_digit())
        || &rest[slash_idx..] != expected_suffix
    {
        return Err(invalid());
    }
    Ok(AntigravityCliReleaseAsset {
        version: version.to_owned(),
        url: url.to_owned(),
        sha512: sha512.to_ascii_lowercase(),
        executable_name: if is_windows {
            "agy.exe".into()
        } else {
            "antigravity".into()
        },
        format: if is_windows {
            AssetFormat::Executable
        } else {
            AssetFormat::TarGz
        },
    })
}

fn is_strict_semver(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|ch| ch.is_ascii_digit()))
}

fn is_release_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn parse_cli_version(output: &str) -> Option<(u64, u64, u64)> {
    let trimmed = output.trim();
    let rest = trimmed
        .strip_prefix("agy_acp_server_")
        .or_else(|| trimmed.strip_prefix('v'))
        .unwrap_or(trimmed);
    let core = rest.split(['-', '+']).next()?;
    let mut nums = core.split('.');
    let triple = (
        nums.next()?.parse().ok()?,
        nums.next()?.parse().ok()?,
        nums.next()?.parse().ok()?,
    );
    nums.next().is_none().then_some(triple)
}

pub fn is_compatible_version(version: &str) -> bool {
    parse_cli_version(version).is_some_and(|v| v >= MIN_ANTIGRAVITY_VERSION)
}

fn is_executable_file(path: &Path, expected_bytes: Option<u64>) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || is_symlink(path) || expected_bytes.is_some_and(|b| meta.len() != b) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    true
}

/// Resolves the active managed runtime under `<data_dir>/tools/antigravity-acp/<os>-<arch>/`.
pub fn resolve_managed(data_dir: &Path) -> Result<Option<AntigravityExecutable>> {
    let managed_dir = managed_root_dir(data_dir);
    let active_path = managed_dir.join(ACTIVE_FILE);
    if !active_path.exists() {
        return Ok(None);
    }
    let versions_dir = managed_dir.join("versions");
    if is_symlink(&managed_dir) || is_symlink(&versions_dir) || is_symlink(&active_path) {
        return Err(CoreError::EngineUnavailable(
            "The managed Antigravity directory is a symbolic link. Remove it and reinstall.".into(),
        ));
    }
    let active: ActiveRelease = read_bounded_json(&active_path)?;
    if !is_release_id(&active.release_id) {
        return Err(CoreError::EngineUnavailable(
            "The managed Antigravity active record is invalid.".into(),
        ));
    }
    let release_dir = versions_dir.join(&active.release_id);
    let record_path = release_dir.join(RELEASE_RECORD);
    if is_symlink(&release_dir) || is_symlink(&record_path) || !record_path.is_file() {
        return Err(CoreError::EngineUnavailable(
            "The managed Antigravity runtime is incomplete. Reinstall it.".into(),
        ));
    }
    let record: InstalledRelease = read_bounded_json(&record_path)?;
    if record.release_id != active.release_id
        || record.executable.name != cli_executable_name()
        || record.executable.bytes == 0
        || !is_compatible_version(&record.version)
    {
        return Err(CoreError::EngineUnavailable(
            "The managed Antigravity runtime record is incompatible. Reinstall it.".into(),
        ));
    }
    let exe_path = release_dir.join(&record.executable.name);
    if !is_executable_file(&exe_path, Some(record.executable.bytes)) {
        return Err(CoreError::EngineUnavailable(
            "The managed Antigravity binary is missing or altered. Reinstall it.".into(),
        ));
    }
    Ok(Some(AntigravityExecutable {
        executable_path: exe_path,
        source: ExecutableSource::Managed,
        version: Some(record.version),
        managed_version_dir: Some(release_dir),
    }))
}

fn read_bounded_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() || meta.len() > RECORD_MAX_BYTES {
        return Err(CoreError::EngineUnavailable(
            "The managed runtime record is invalid.".into(),
        ));
    }
    serde_json::from_str(&std::fs::read_to_string(path)?).map_err(|_| {
        CoreError::EngineUnavailable("The managed runtime record is malformed.".into())
    })
}

fn format_version_stdout(stdout: &[u8]) -> Option<String> {
    let (a, b, c) = parse_cli_version(&String::from_utf8_lossy(stdout))?;
    Some(format!("{a}.{b}.{c}"))
}

pub async fn probe_version(executable: &Path) -> Option<String> {
    let mut cmd = Command::new(executable);
    crate::host::child_env::for_engine(cmd.as_std_mut());
    cmd.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(PROBE_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| format_version_stdout(&output.stdout))
        .flatten()
}

pub fn probe_version_blocking(executable: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new(executable);
    crate::host::child_env::for_engine(&mut cmd);
    cmd.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = cmd.output().ok()?;
    output
        .status
        .success()
        .then(|| format_version_stdout(&output.stdout))
        .flatten()
}

pub async fn resolve_executable(
    data_dir: Option<&Path>,
    custom_path: Option<&str>,
) -> Result<AntigravityExecutable> {
    if let Some(custom) = custom_path.map(str::trim).filter(|s| !s.is_empty()) {
        let resolved = crate::host::process::resolve(custom).ok_or_else(|| {
            CoreError::EngineUnavailable(
                "The custom Antigravity executable is missing or not executable.".into(),
            )
        })?;
        return Ok(AntigravityExecutable {
            executable_path: resolved.path,
            source: ExecutableSource::Override,
            version: None,
            managed_version_dir: None,
        });
    }
    let mut path_candidate = None;
    if let Some(resolved) = crate::host::process::resolve("agy") {
        let ver = probe_version(&resolved.path).await;
        let cand = AntigravityExecutable {
            executable_path: resolved.path,
            source: ExecutableSource::Path,
            version: ver.clone(),
            managed_version_dir: None,
        };
        if ver.as_deref().is_some_and(is_compatible_version) {
            return Ok(cand);
        }
        path_candidate = Some(cand);
    }
    if let Some(dir) = data_dir
        && let Some(managed) = resolve_managed(dir)?
    {
        return Ok(managed);
    }
    path_candidate.ok_or_else(|| {
        CoreError::EngineUnavailable("Antigravity ACP runtime is not installed. Install agy >= 1.5.1 or download the managed runtime.".into())
    })
}

pub fn verify_sha512_bytes(bytes: &[u8], expected_hex: &str) -> Result<()> {
    verify_sha512_reader(bytes, expected_hex)
}

pub fn verify_sha512_file(path: &Path, expected_hex: &str) -> Result<()> {
    verify_sha512_reader(BufReader::new(std::fs::File::open(path)?), expected_hex)
}

fn verify_sha512_reader(mut reader: impl Read, expected_hex: &str) -> Result<()> {
    let mut hasher = Sha512::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    if !crate::util::hex(&hasher.finalize()).eq_ignore_ascii_case(expected_hex) {
        return Err(CoreError::EngineUnavailable(
            "The Antigravity download failed its SHA-512 checksum check.".into(),
        ));
    }
    Ok(())
}

/// Extracts a `.tar.gz` archive containing exactly one regular file named `expected_name`.
pub fn extract_single_regular_file(
    archive_path: &Path,
    expected_name: &str,
    dest_exe: &Path,
) -> Result<u64> {
    let file = std::fs::File::open(archive_path)?;
    let mut archive = Archive::new(GzDecoder::new(BufReader::new(file)));
    let mut entries = archive.entries().map_err(|_| {
        CoreError::EngineUnavailable("The Antigravity archive could not be read.".into())
    })?;
    let entry = entries
        .next()
        .ok_or_else(|| CoreError::Unsupported("The Antigravity archive was empty.".into()))?
        .map_err(|_| {
            CoreError::EngineUnavailable("The Antigravity archive could not be read.".into())
        })?;
    if entry.header().entry_type() != EntryType::Regular {
        return Err(CoreError::Unsupported(
            "The Antigravity archive must contain one regular executable.".into(),
        ));
    }
    let valid_name = {
        let path_bytes = entry.path_bytes();
        let name = std::str::from_utf8(&path_bytes).map_err(|_| {
            CoreError::Unsupported("The Antigravity archive contains an invalid path.".into())
        })?;
        name == expected_name && !name.contains(['/', '\\']) && name != ".."
    };
    if !valid_name {
        return Err(CoreError::Unsupported(
            "The Antigravity archive did not contain the expected executable.".into(),
        ));
    }
    let size = entry.size();
    if size == 0 || size > MAX_EXECUTABLE_BYTES {
        return Err(CoreError::Unsupported(
            "The Antigravity executable exceeded its size limit.".into(),
        ));
    }
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest_exe)?;
    let copied = std::io::copy(&mut entry.take(MAX_EXECUTABLE_BYTES + 1), &mut out)?;
    if copied == 0 || copied > MAX_EXECUTABLE_BYTES {
        return Err(CoreError::Unsupported(
            "The Antigravity executable exceeded its size limit.".into(),
        ));
    }
    out.sync_all()?;
    if entries.next().is_some() {
        return Err(CoreError::Unsupported(
            "The Antigravity archive must contain exactly one regular executable.".into(),
        ));
    }
    set_unix_mode(dest_exe, 0o755)?;
    Ok(copied)
}

pub async fn fetch_latest_manifest(http: &reqwest::Client) -> Result<AntigravityCliReleaseAsset> {
    let musl = cfg!(target_os = "linux")
        && (Path::new("/lib/libc.musl-aarch64.so.1").exists()
            || Path::new("/lib/libc.musl-x86_64.so.1").exists());
    let target =
        cli_target(std::env::consts::OS, std::env::consts::ARCH, musl).ok_or_else(|| {
            CoreError::Unsupported(
                "Antigravity managed runtime is unsupported on this platform.".into(),
            )
        })?;
    let url = format!("{ANTIGRAVITY_CLI_MANIFEST_BASE}/{target}.json");
    let resp = tokio::time::timeout(MANIFEST_TIMEOUT, http.get(&url).send())
        .await
        .map_err(|_| CoreError::EngineUnavailable("Antigravity manifest lookup timed out.".into()))?
        .map_err(|err| {
            CoreError::EngineUnavailable(format!("Could not fetch Antigravity manifest: {err}"))
        })?;
    if !resp.status().is_success() {
        return Err(CoreError::EngineUnavailable(format!(
            "Antigravity manifest endpoint returned {}.",
            resp.status()
        )));
    }
    let body: Value = resp.json().await.map_err(|err| {
        CoreError::EngineUnavailable(format!("Invalid Antigravity manifest JSON: {err}"))
    })?;
    parse_cli_release(&body, std::env::consts::OS, std::env::consts::ARCH, musl)
}

pub async fn download_verified_asset(
    http: &reqwest::Client,
    asset: &AntigravityCliReleaseAsset,
    dest: &Path,
) -> Result<u64> {
    let resp = http
        .get(&asset.url)
        .send()
        .await
        .map_err(|err| CoreError::EngineUnavailable(format!("Download failed: {err}")))?;
    if !resp.status().is_success() {
        return Err(CoreError::EngineUnavailable(format!(
            "Antigravity download returned {}.",
            resp.status()
        )));
    }
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_DOWNLOAD_BYTES)
    {
        return Err(CoreError::EngineUnavailable(
            "The Antigravity download exceeded its 512 MiB size limit.".into(),
        ));
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)?;
    let mut hasher = Sha512::new();
    let mut total: u64 = 0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res
            .map_err(|err| CoreError::EngineUnavailable(format!("Download stream error: {err}")))?;
        total = total.saturating_add(chunk.len() as u64);
        if total > MAX_DOWNLOAD_BYTES {
            return Err(CoreError::EngineUnavailable(
                "The Antigravity download exceeded its 512 MiB size limit.".into(),
            ));
        }
        hasher.update(&chunk);
        file.write_all(&chunk)?;
    }
    file.sync_all()?;
    if !crate::util::hex(&hasher.finalize()).eq_ignore_ascii_case(&asset.sha512) {
        return Err(CoreError::EngineUnavailable(
            "The Antigravity download failed its SHA-512 checksum check.".into(),
        ));
    }
    Ok(total)
}

pub async fn install_asset(
    data_dir: &Path,
    http: &reqwest::Client,
    asset: &AntigravityCliReleaseAsset,
) -> Result<AntigravityExecutable> {
    let managed_dir = managed_root_dir(data_dir);
    let versions_dir = managed_dir.join("versions");
    if is_symlink(&managed_dir) || is_symlink(&versions_dir) {
        return Err(CoreError::EngineUnavailable(
            "The managed Antigravity directory is a symbolic link.".into(),
        ));
    }
    std::fs::create_dir_all(&versions_dir)?;
    set_dir_owner_only(&managed_dir)?;
    let release_id = asset.sha512[..64].to_owned();
    if versions_dir.join(&release_id).exists()
        && let Some(existing) = resolve_managed(data_dir).ok().flatten()
        && existing.version.as_deref() == Some(asset.version.as_str())
    {
        return Ok(existing);
    }
    let staging = ScopedDir::create_in(&versions_dir, ".install-")?;
    let archive_path = staging.0.join("download");
    download_verified_asset(http, asset, &archive_path).await?;
    let runtime_dir = staging.0.join("runtime");
    std::fs::create_dir_all(&runtime_dir)?;
    let exe_path = runtime_dir.join(&asset.executable_name);
    let bytes = match asset.format {
        AssetFormat::Executable => {
            let copied = std::fs::copy(&archive_path, &exe_path)?;
            set_unix_mode(&exe_path, 0o755)?;
            copied
        }
        AssetFormat::TarGz => {
            extract_single_regular_file(&archive_path, &asset.executable_name, &exe_path)?
        }
    };
    let _ = std::fs::remove_file(&archive_path);
    validate_acp_executable(&exe_path, &asset.version).await?;
    activate_staged_release(
        &managed_dir,
        &versions_dir,
        &runtime_dir,
        &release_id,
        &asset.version,
        &asset.executable_name,
        bytes,
    )
}

pub(crate) fn activate_staged_release(
    managed_dir: &Path,
    versions_dir: &Path,
    staged_runtime_dir: &Path,
    release_id: &str,
    version: &str,
    exe_name: &str,
    bytes: u64,
) -> Result<AntigravityExecutable> {
    if !is_release_id(release_id) {
        return Err(CoreError::Invalid("Invalid Antigravity release id.".into()));
    }
    let destination = versions_dir.join(release_id);
    if destination.exists() {
        unlock_tree(&destination);
        let _ = std::fs::remove_dir_all(&destination);
    }
    let record = InstalledRelease {
        release_id: release_id.to_owned(),
        version: version.to_owned(),
        executable: InstalledExecutable {
            name: exe_name.to_owned(),
            bytes,
        },
    };
    let record_json = serde_json::to_string(&record)
        .map_err(|e| CoreError::Internal(format!("serialize record: {e}")))?;
    let staged_record = staged_runtime_dir.join(RELEASE_RECORD);
    crate::util::write_private(&staged_record, record_json.as_bytes())?;
    set_unix_mode(&staged_runtime_dir.join(exe_name), 0o555)?;
    set_unix_mode(&staged_record, 0o400)?;
    std::fs::rename(staged_runtime_dir, &destination)?;
    set_unix_mode(&destination, 0o500)?;
    let active_json = serde_json::to_string(&ActiveRelease {
        release_id: release_id.to_owned(),
    })
    .map_err(|e| CoreError::Internal(format!("serialize active: {e}")))?;
    crate::util::write_private_atomic(&managed_dir.join(ACTIVE_FILE), active_json.as_bytes())?;
    prune_inactive_releases(versions_dir, release_id);
    Ok(AntigravityExecutable {
        executable_path: destination.join(exe_name),
        source: ExecutableSource::Managed,
        version: Some(version.to_owned()),
        managed_version_dir: Some(destination),
    })
}

fn prune_inactive_releases(versions_dir: &Path, active_id: &str) {
    let Ok(entries) = std::fs::read_dir(versions_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str != active_id && is_release_id(&name_str) {
            unlock_tree(&entry.path());
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

pub fn remove_managed(data_dir: &Path) -> Result<()> {
    let managed_dir = managed_root_dir(data_dir);
    if is_symlink(&managed_dir) {
        std::fs::remove_file(&managed_dir)?;
        return Ok(());
    }
    if managed_dir.exists() {
        unlock_tree(&managed_dir);
        std::fs::remove_dir_all(&managed_dir)?;
    }
    Ok(())
}
