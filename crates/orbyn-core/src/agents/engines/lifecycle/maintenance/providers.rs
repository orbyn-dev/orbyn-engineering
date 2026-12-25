//! Provider-specific maintenance resolvers for Claude, Antigravity (`agy`),
//! and OpenCode (v1/v2 generation lock + native curl `HOME`), plus the
//! top-level `resolve_provider` dispatcher.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use orbyn_contracts::InstallerKind;
use serde_json::Value;

use super::ownership::{
    LatestVersionSource, MiseToolSpec, ResolvedMaintenance, current_env,
    homebrew_ownership_from_path, normalize_lower, resolve_macports_owner, resolve_mise,
};
use super::providers_extra::{resolve_fx, resolve_muse, resolve_pi};
use super::{
    CLAUDE, InstallRoots, PackageSpec, install_roots, is_nix_store_path, normalize,
    plan_from_paths, volta_home,
};
use crate::agents::driver::{EngineProbe, UpdatePlan};
use crate::agents::engines::lifecycle::probe::real_path;

// ---------------------------------------------------------------------------
// 1. Claude (`claude`)
// ---------------------------------------------------------------------------

fn read_channel_from_file(path: &Path) -> Option<&'static str> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    match value.get("autoUpdatesChannel").and_then(Value::as_str)? {
        "latest" => Some("latest"),
        "stable" => Some("stable"),
        _ => None,
    }
}

/// Reads `autoUpdatesChannel` from user `settings.json`, OS `managed-settings.json`,
/// and sorted `managed-settings.d/*.json`. Last defined valid value wins; default `"latest"`.
pub fn read_claude_update_channel_from(user_dir: &Path, managed_dir: &Path) -> &'static str {
    let mut paths = vec![
        user_dir.join("settings.json"),
        managed_dir.join("managed-settings.json"),
    ];
    let drop_in_dir = managed_dir.join("managed-settings.d");
    if let Ok(entries) = std::fs::read_dir(&drop_in_dir) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_owned();
                (name.ends_with(".json") && !name.starts_with('.')).then_some(name)
            })
            .collect();
        names.sort();
        paths.extend(names.into_iter().map(|name| drop_in_dir.join(name)));
    }
    let mut channel = "latest";
    for path in paths {
        if let Some(found) = read_channel_from_file(&path) {
            channel = found;
        }
    }
    channel
}

pub fn read_claude_update_channel(
    env: &HashMap<String, String>,
    home: Option<&Path>,
    platform: &str,
) -> &'static str {
    let user_dir = env
        .get("CLAUDE_CONFIG_DIR")
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".claude")))
        .unwrap_or_else(|| PathBuf::from(".claude"));
    let managed_dir = match platform {
        "darwin" => PathBuf::from("/Library/Application Support/ClaudeCode"),
        "win32" => {
            let pf = env
                .get("PROGRAMFILES")
                .filter(|s| !s.trim().is_empty())
                .map(String::as_str)
                .unwrap_or(r"C:\Program Files");
            PathBuf::from(pf).join("ClaudeCode")
        }
        _ => PathBuf::from("/etc/claude-code"),
    };
    read_claude_update_channel_from(&user_dir, &managed_dir)
}

pub(super) async fn resolve_macports_manual(
    command: &Path,
    real: &Path,
    latest: Option<LatestVersionSource>,
) -> Option<ResolvedMaintenance> {
    let port = resolve_macports_owner(command, real, cfg!(windows)).await?;
    let mut res = ResolvedMaintenance::manual(latest);
    if !port.is_empty() {
        res.manual_hint = Some(format!("sudo port upgrade {port}"));
    }
    Some(res)
}

async fn resolve_claude(
    probe: &EngineProbe,
    driver_plan: Option<UpdatePlan>,
) -> ResolvedMaintenance {
    let env = current_env();
    let home = crate::util::home_dir();
    let platform = current_platform();
    let npm_source = Some(LatestVersionSource::Npm(CLAUDE.npm_package.to_owned()));
    let Some(command) = &probe.path else {
        return ResolvedMaintenance::manual(npm_source);
    };
    let real = real_path(command);
    if is_nix_store_path(&command.to_string_lossy()) || is_nix_store_path(&real.to_string_lossy()) {
        return ResolvedMaintenance::manual(npm_source);
    }
    if let Some(res) = resolve_macports_manual(command, &real, npm_source.clone()).await {
        return res;
    }
    if let Some(mise) = resolve_mise(
        command,
        &real,
        Some(MiseToolSpec {
            tool: "claude",
            upgrade: true,
        }),
        &env,
        npm_source.clone(),
    )
    .await
    {
        return mise;
    }
    let installer = driver_plan
        .as_ref()
        .map_or(InstallerKind::Unknown, |p| p.installer);
    let latest_source = if installer == InstallerKind::SelfManaged {
        let channel = read_claude_update_channel(&env, home.as_deref(), platform);
        Some(LatestVersionSource::ClaudeChannel(channel.to_owned()))
    } else {
        npm_source
    };
    ResolvedMaintenance::from_plan(installer, driver_plan, latest_source)
}

// ---------------------------------------------------------------------------
// 2. Antigravity (`agy`)
// ---------------------------------------------------------------------------

pub fn is_launcher_executable(real: &Path, is_windows: bool) -> bool {
    let base = real
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        base.as_str(),
        "volta-shim" | "volta-shim.exe" | "mise" | "mise.exe" | "aqua-proxy" | "aqua-proxy.exe"
    ) {
        return true;
    }
    if is_windows {
        let ext_is_exe = real
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if !ext_is_exe {
            return true;
        }
        for ext in ["bunx", "shim"] {
            let marker = real.with_extension(ext);
            if std::fs::metadata(&marker).is_ok_and(|m| m.is_file() && m.len() > 0) {
                return true;
            }
        }
        return false;
    }
    let Ok(mut file) = std::fs::File::open(real) else {
        return false;
    };
    let mut header = [0u8; 2];
    file.read_exact(&mut header).is_ok() && header == *b"#!"
}

pub fn is_antigravity_official_standalone_path(
    real: &Path,
    is_windows: bool,
    user_home: &Path,
    real_user_home: &Path,
    local_app_data: Option<&Path>,
    real_local_app_data: Option<&Path>,
) -> bool {
    if is_windows {
        let real_norm = normalize_lower(&real.to_string_lossy());
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Some(lad) = local_app_data {
            roots.push(lad.to_path_buf());
        } else {
            roots.push(user_home.join("AppData").join("Local"));
            roots.push(real_user_home.join("AppData").join("Local"));
        }
        if let Some(rlad) = real_local_app_data {
            roots.push(rlad.to_path_buf());
        }
        return roots.iter().any(|root| {
            let expected = normalize_lower(
                &root
                    .join("agy")
                    .join("bin")
                    .join("agy.exe")
                    .to_string_lossy(),
            );
            real_norm == expected
        });
    }
    let candidates = [
        user_home.join(".local").join("bin").join("agy"),
        real_user_home.join(".local").join("bin").join("agy"),
    ];
    candidates.iter().any(|candidate| real == candidate)
}

#[cfg(unix)]
fn is_path_writable(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c_path` is a valid NUL-terminated path passed to POSIX `access(2)`.
    unsafe { libc::access(c_path.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn is_path_writable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| !meta.permissions().readonly())
}

pub fn is_writable_file_and_dir(real: &Path) -> bool {
    let Some(parent) = real.parent() else {
        return false;
    };
    is_path_writable(real) && is_path_writable(parent)
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_antigravity_from(
    real: &Path,
    command: &Path,
    is_windows: bool,
    user_home: &Path,
    real_user_home: &Path,
    local_app_data: Option<&Path>,
    real_local_app_data: Option<&Path>,
    writable_check: impl Fn(&Path) -> bool,
) -> ResolvedMaintenance {
    let real_str = real.to_string_lossy();
    let cmd_str = command.to_string_lossy();
    if is_nix_store_path(&cmd_str)
        || is_nix_store_path(&real_str)
        || homebrew_ownership_from_path(&real_str).is_some()
        || is_launcher_executable(real, is_windows)
        || !is_antigravity_official_standalone_path(
            real,
            is_windows,
            user_home,
            real_user_home,
            local_app_data,
            real_local_app_data,
        )
        || !writable_check(real)
    {
        return ResolvedMaintenance::manual(None);
    }
    ResolvedMaintenance {
        installer: InstallerKind::SelfManaged,
        plan: Some(UpdatePlan {
            installer: InstallerKind::SelfManaged,
            program: real_str.into_owned(),
            args: vec!["update".into()],
            lock_key: format!(
                "antigravity-path:{}",
                normalize_lower(&real.to_string_lossy())
            ),
        }),
        env_overrides: vec![("AGY_CLI_DISABLE_AUTO_UPDATE".into(), None)],
        manual_hint: None,
        latest_source: None,
    }
}

async fn resolve_antigravity(probe: &EngineProbe) -> ResolvedMaintenance {
    let Some(command) = &probe.path else {
        return ResolvedMaintenance::manual(None);
    };
    let Some(user_home) = crate::util::home_dir() else {
        return ResolvedMaintenance::manual(None);
    };
    let real = real_path(command);
    let real_user_home = real_path(&user_home);
    let local_app_data = if cfg!(windows) {
        std::env::var("LOCALAPPDATA")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
    } else {
        None
    };
    let real_local_app_data = local_app_data.as_deref().map(real_path);
    resolve_antigravity_from(
        &real,
        command,
        cfg!(windows),
        &user_home,
        &real_user_home,
        local_app_data.as_deref(),
        real_local_app_data.as_deref(),
        is_writable_file_and_dir,
    )
}

// ---------------------------------------------------------------------------
// 3. OpenCode (`opencode`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenCodeGeneration {
    V1,
    V2,
}

impl OpenCodeGeneration {
    /// Determines generation from the probed CLI version (`2.x+` -> `V2`, else `V1`).
    pub fn from_version(version: Option<&str>) -> Self {
        let major = version
            .map(str::trim)
            .map(|v| v.strip_prefix('v').unwrap_or(v))
            .and_then(|v| v.split('.').next())
            .and_then(|m| m.parse::<u32>().ok());
        if major.is_some_and(|m| m >= 2) {
            Self::V2
        } else {
            Self::V1
        }
    }

    pub fn npm_package(self) -> &'static str {
        match self {
            Self::V2 => "@opencode/cli",
            Self::V1 => "opencode-ai",
        }
    }
}

pub fn is_opencode_native_path(path: &str) -> bool {
    let lower = normalize_lower(path);
    lower.ends_with("/.opencode/bin/opencode") || lower.ends_with("/.opencode/bin/opencode.exe")
}

pub fn opencode_native_home(path: &str) -> Option<String> {
    let slashed = path.replace('\\', "/");
    let lower = slashed.to_lowercase();
    let suffix_len = if lower.ends_with("/.opencode/bin/opencode.exe") {
        "/.opencode/bin/opencode.exe".len()
    } else if lower.ends_with("/.opencode/bin/opencode") {
        "/.opencode/bin/opencode".len()
    } else {
        return None;
    };
    let idx = slashed.len() - suffix_len;
    Some(if idx == 0 {
        "/".to_owned()
    } else {
        slashed[..idx].to_owned()
    })
}

pub fn opencode_spec(generation: OpenCodeGeneration) -> PackageSpec {
    PackageSpec {
        npm_package: generation.npm_package(),
        brew_names: &["opencode"],
        winget_ids: &[],
        native_owner: |_| false,
    }
}

pub fn resolve_opencode_from(
    real: &Path,
    command: &Path,
    generation: OpenCodeGeneration,
    roots: &InstallRoots,
) -> ResolvedMaintenance {
    let spec = opencode_spec(generation);
    let latest = Some(LatestVersionSource::Npm(spec.npm_package.to_owned()));
    let real_str = real.to_string_lossy();
    let cmd_str = command.to_string_lossy();
    if is_nix_store_path(&real_str) || is_nix_store_path(&cmd_str) {
        return ResolvedMaintenance::manual(latest);
    }
    let (installer, plan) = plan_from_paths(real, command, &spec, roots);
    if plan.is_some() {
        return ResolvedMaintenance::from_plan(installer, plan, latest);
    }
    if is_opencode_native_path(&real_str) || is_opencode_native_path(&cmd_str) {
        let home = opencode_native_home(&real_str).or_else(|| opencode_native_home(&cmd_str));
        let env_overrides = home
            .map(|h| vec![("HOME".into(), Some(h))])
            .unwrap_or_default();
        return ResolvedMaintenance {
            installer: InstallerKind::SelfManaged,
            plan: Some(UpdatePlan {
                installer: InstallerKind::SelfManaged,
                program: cmd_str.into_owned(),
                args: vec!["upgrade".into(), "--method".into(), "curl".into()],
                lock_key: format!("opencode:native:{}", command.display()),
            }),
            env_overrides,
            manual_hint: None,
            latest_source: latest,
        };
    }
    ResolvedMaintenance::manual(latest)
}

async fn resolve_opencode(probe: &EngineProbe) -> ResolvedMaintenance {
    let generation = OpenCodeGeneration::from_version(probe.version.as_deref());
    let latest = Some(LatestVersionSource::Npm(
        generation.npm_package().to_owned(),
    ));
    let Some(command) = &probe.path else {
        return ResolvedMaintenance::manual(latest);
    };
    let real = real_path(command);
    let env = current_env();
    if let Some(mise) = resolve_mise(
        command,
        &real,
        Some(MiseToolSpec {
            tool: "opencode",
            upgrade: generation == OpenCodeGeneration::V2,
        }),
        &env,
        latest.clone(),
    )
    .await
    {
        return mise;
    }
    if let Some(res) = resolve_macports_manual(command, &real, latest.clone()).await {
        return res;
    }
    let spec = opencode_spec(generation);
    let mut roots = install_roots(&normalize(&real.to_string_lossy())).await;
    roots.volta = volta_home(&real, command, &spec);
    resolve_opencode_from(&real, command, generation, &roots)
}

pub(super) fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(windows) {
        "win32"
    } else {
        "linux"
    }
}

/// Resolves maintenance capabilities for any provider family.
pub async fn resolve_provider(
    family: &str,
    probe: &EngineProbe,
    driver_plan: Option<UpdatePlan>,
) -> ResolvedMaintenance {
    match family {
        "claude" => resolve_claude(probe, driver_plan).await,
        "antigravity" => resolve_antigravity(probe).await,
        "opencode" => resolve_opencode(probe).await,
        "fx" => resolve_fx(probe).await,
        "pi" => resolve_pi(probe).await,
        "muse" => resolve_muse(probe).await,
        _ => {
            let installer = driver_plan
                .as_ref()
                .map_or(InstallerKind::Unknown, |p| p.installer);
            ResolvedMaintenance::from_plan(installer, driver_plan, None)
        }
    }
}
