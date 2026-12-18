//! Managed Antigravity (`agy`) CLI resolution, manifest verification, SHA-512 download,
//! pure-Rust single-file archive extraction, ACP initialize verification, and atomic activation.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::process::Command;

use super::profile::is_symlink;
#[allow(unused_imports)]
pub(crate) use super::runtime_install::activate_staged_release;
pub use super::runtime_install::{
    download_verified_asset, extract_single_regular_file, fetch_latest_manifest, install_asset,
    remove_managed, verify_sha512_bytes, verify_sha512_file,
};
pub use super::{validate_acp_executable, validate_initialize_response};
use crate::error::{CoreError, Result};

pub const ANTIGRAVITY_CLI_MANIFEST_BASE: &str =
    "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests";
pub const ANTIGRAVITY_ASSET_URL_PREFIX: &str =
    "https://storage.googleapis.com/antigravity-public/antigravity-cli/";
pub const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_EXECUTABLE_BYTES: u64 = 512 * 1024 * 1024;
pub const MIN_ANTIGRAVITY_VERSION: (u64, u64, u64) = (1, 5, 1);

pub(super) const RELEASE_RECORD: &str = ".install-complete.json";
pub(super) const ACTIVE_FILE: &str = "active.json";
const RECORD_MAX_BYTES: u64 = 8 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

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
pub(super) struct ActiveRelease {
    pub(super) release_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct InstalledRelease {
    pub(super) release_id: String,
    pub(super) version: String,
    pub(super) executable: InstalledExecutable,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct InstalledExecutable {
    pub(super) name: String,
    pub(super) bytes: u64,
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
        || rest[slash_idx..] != *expected_suffix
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

pub(super) fn is_release_id(value: &str) -> bool {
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
    probe_version_blocking_with_timeout(executable, PROBE_TIMEOUT)
}

pub(crate) fn probe_version_blocking_with_timeout(
    executable: &Path,
    timeout: Duration,
) -> Option<String> {
    let mut cmd = std::process::Command::new(executable);
    crate::host::child_env::for_engine(&mut cmd);
    cmd.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut limited = std::io::Read::take(&mut stdout, 8 * 1024);
        let _ = std::io::Read::read_to_end(&mut limited, &mut buf);
        buf
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let output = reader.join().ok()?;
    status
        .success()
        .then(|| format_version_stdout(&output))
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
