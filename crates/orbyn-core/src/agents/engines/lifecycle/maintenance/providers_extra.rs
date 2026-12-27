//! Provider-specific maintenance resolvers for fx, Pi (bun-binary fallback),
//! and Muse (launcher + sync update env + channel).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use orbyn_contracts::InstallerKind;
use serde_json::Value;

use super::ownership::{
    HomebrewKind, LatestVersionSource, MiseToolSpec, ResolvedMaintenance, current_env,
    homebrew_ownership_from_path, read_wrapper_script, resolve_macports_owner, resolve_mise,
};
use super::providers::current_platform;
use super::{
    InstallRoots, PackageSpec, install_roots, is_nix_store_path, normalize, plan_from_paths,
    tool_answer, under, volta_home,
};
use crate::agents::driver::{EngineProbe, UpdatePlan};
use crate::agents::engines::lifecycle::probe::real_path;

const MUSE_LAUNCHER_MAX_BYTES: u64 = 128 * 1024;
const PI_NPM_PACKAGE: &str = "@earendil-works/pi-coding-agent";

// ---------------------------------------------------------------------------
// 4. fx (`fx`)
// ---------------------------------------------------------------------------

pub fn resolve_fx_from(
    real: &Path,
    command: &Path,
    platform: &str,
    darwin_kernel_major: Option<u32>,
    is_mise: bool,
    macports_owner: Option<&str>,
    brew_root: Option<&str>,
) -> ResolvedMaintenance {
    if platform == "darwin" && darwin_kernel_major.is_some_and(|major| major < 24) {
        return ResolvedMaintenance::manual(None);
    }
    if is_mise {
        return ResolvedMaintenance::manual(Some(LatestVersionSource::FxReleases));
    }
    let real_str = real.to_string_lossy();
    let cmd_str = command.to_string_lossy();
    if is_nix_store_path(&cmd_str) || is_nix_store_path(&real_str) {
        return ResolvedMaintenance::manual(None);
    }
    if let Some(port) = macports_owner {
        let mut res = ResolvedMaintenance::manual(None);
        if !port.is_empty() {
            res.manual_hint = Some(format!("sudo port upgrade {port}"));
        }
        return res;
    }
    if let Some(hb) = homebrew_ownership_from_path(&real_str) {
        if hb.kind != HomebrewKind::Formula || hb.name != "fx-agent" {
            return ResolvedMaintenance::manual(None);
        }
        if under(&normalize(&real_str), brew_root) {
            return ResolvedMaintenance::from_plan(
                InstallerKind::Homebrew,
                Some(UpdatePlan {
                    installer: InstallerKind::Homebrew,
                    program: "brew".into(),
                    args: vec!["upgrade".into(), "fx-agent".into()],
                    lock_key: "homebrew".into(),
                }),
                Some(LatestVersionSource::FxReleases),
            );
        }
        return ResolvedMaintenance::manual(None);
    }
    ResolvedMaintenance::from_plan(
        InstallerKind::SelfManaged,
        Some(UpdatePlan {
            installer: InstallerKind::SelfManaged,
            program: cmd_str.into_owned(),
            args: vec!["upgrade".into()],
            lock_key: format!("fx:{}", real.display()),
        }),
        Some(LatestVersionSource::FxReleases),
    )
}

async fn darwin_kernel_major() -> Option<u32> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let release = tool_answer("uname", &["-r"]).await?;
    release.split('.').next()?.parse().ok()
}

pub(super) async fn resolve_fx(probe: &EngineProbe) -> ResolvedMaintenance {
    let Some(command) = &probe.path else {
        return ResolvedMaintenance::manual(None);
    };
    let real = real_path(command);
    let env = current_env();
    let kernel_major = darwin_kernel_major().await;
    let is_mise = resolve_mise(command, &real, None, &env, None)
        .await
        .is_some();
    let macports = resolve_macports_owner(command, &real, cfg!(windows)).await;
    let brew_root = if homebrew_ownership_from_path(&real.to_string_lossy()).is_some() {
        tool_answer("brew", &["--prefix"]).await
    } else {
        None
    };
    resolve_fx_from(
        &real,
        command,
        current_platform(),
        kernel_major,
        is_mise,
        macports.as_deref(),
        brew_root.as_deref(),
    )
}

// ---------------------------------------------------------------------------
// 5. Pi (`pi`)
// ---------------------------------------------------------------------------

const PI_SPEC: PackageSpec = PackageSpec {
    npm_package: PI_NPM_PACKAGE,
    brew_names: &[],
    winget_ids: &[],
    native_owner: |_| false,
};

pub(super) fn extract_exec_target(script: &str) -> Option<&str> {
    use std::path::{Component, Prefix};

    for line in script.lines() {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let Some(after_exec) = trimmed.strip_prefix("exec") else {
            continue;
        };
        if !after_exec.starts_with([' ', '\t']) {
            continue;
        }
        let arg = after_exec.trim_start_matches([' ', '\t']);
        let target = if let Some(quote @ ('"' | '\'')) = arg.chars().next() {
            let Some((target, _)) = arg[1..].split_once(quote) else {
                continue;
            };
            target
        } else {
            arg.split_whitespace().next()?
        };
        // Extend Unix wrappers to drive paths without adding network or device probes.
        let path = Path::new(target);
        let local = match path.components().next() {
            Some(Component::Prefix(prefix)) => {
                matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
                    && path.is_absolute()
            }
            // Windows also parses forward-slash UNC paths as prefixes.
            _ => target.starts_with('/'),
        };
        if local {
            return Some(target);
        }
    }
    None
}

/// Pi's standalone bun-binary release ships `export-html/` beside the executable.
pub fn is_pi_bun_binary_release(command: &Path) -> bool {
    let has_export_html = |binary: &Path| {
        real_path(binary)
            .parent()
            .is_some_and(|dir| dir.join("export-html").exists())
    };
    if has_export_html(command) {
        return true;
    }
    let script = read_wrapper_script(command);
    if !script.starts_with("#!") {
        return false;
    }
    extract_exec_target(&script).is_some_and(|target| has_export_html(Path::new(target)))
}

pub fn has_pi_self_update_command(env: &HashMap<String, String>, home: Option<&Path>) -> bool {
    if env
        .get("PI_SELF_UPDATE_COMMAND")
        .is_some_and(|v| !v.trim().is_empty())
    {
        return true;
    }
    let agent_dir = if let Some(dir) = env.get("PI_CODING_AGENT_DIR").filter(|s| !s.is_empty()) {
        if let Some(rest) = dir.strip_prefix("~/") {
            home.map(|h| h.join(rest))
        } else if dir == "~" {
            home.map(Path::to_path_buf)
        } else {
            Some(PathBuf::from(dir))
        }
    } else {
        home.map(|h| h.join(".pi").join("agent"))
    };
    let Some(agent_dir) = agent_dir else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(agent_dir.join("settings.json")) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    value
        .get("selfUpdateCommand")
        .and_then(Value::as_array)
        .is_some_and(|arr| !arr.is_empty() && arr.iter().all(Value::is_string))
}

pub fn resolve_pi_from(
    real: &Path,
    command: &Path,
    roots: &InstallRoots,
    env: &HashMap<String, String>,
    home: Option<&Path>,
) -> ResolvedMaintenance {
    let latest = Some(LatestVersionSource::Npm(PI_NPM_PACKAGE.to_owned()));
    if is_nix_store_path(&real.to_string_lossy()) || is_nix_store_path(&command.to_string_lossy()) {
        return ResolvedMaintenance::manual(latest);
    }
    let (installer, plan) = plan_from_paths(real, command, &PI_SPEC, roots);
    if plan.is_some() {
        return ResolvedMaintenance::from_plan(installer, plan, latest);
    }
    if is_pi_bun_binary_release(command) && !has_pi_self_update_command(env, home) {
        return ResolvedMaintenance::manual(latest);
    }
    ResolvedMaintenance::from_plan(
        InstallerKind::SelfManaged,
        Some(UpdatePlan {
            installer: InstallerKind::SelfManaged,
            program: command.to_string_lossy().into_owned(),
            args: vec!["update".into(), "--self".into()],
            lock_key: format!("pi:native:{}", command.display()),
        }),
        latest,
    )
}

pub(super) async fn resolve_pi(probe: &EngineProbe) -> ResolvedMaintenance {
    let latest = Some(LatestVersionSource::Npm(PI_NPM_PACKAGE.to_owned()));
    let Some(command) = &probe.path else {
        return ResolvedMaintenance::manual(latest);
    };
    let real = real_path(command);
    let env = current_env();
    if let Some(mise) = resolve_mise(
        command,
        &real,
        Some(MiseToolSpec {
            tool: "pi",
            upgrade: true,
        }),
        &env,
        latest.clone(),
    )
    .await
    {
        return mise;
    }
    if let Some(res) = super::providers::resolve_macports_manual(command, &real, latest).await {
        return res;
    }
    let mut roots = install_roots(&normalize(&real.to_string_lossy())).await;
    roots.volta = volta_home(&real, command, &PI_SPEC);
    let home = crate::util::home_dir();
    resolve_pi_from(&real, command, &roots, &env, home.as_deref())
}

// ---------------------------------------------------------------------------
// 6. Muse (`muse`)
// ---------------------------------------------------------------------------

pub fn muse_channel(env: &HashMap<String, String>) -> Option<String> {
    let channel = env
        .get("MUSE_CHANNEL")
        .filter(|s| !s.is_empty())
        .map(String::as_str)
        .unwrap_or("muse-stable");
    matches!(channel, "muse-stable" | "muse-canary").then(|| channel.to_owned())
}

pub fn is_muse_launcher(real: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(real) else {
        return false;
    };
    if !meta.is_file() || meta.len() > MUSE_LAUNCHER_MAX_BYTES {
        return false;
    }
    let Ok(bytes) = std::fs::read(real) else {
        return false;
    };
    let text = String::from_utf8_lossy(&bytes);
    text.contains("muse-code/launcher-") && text.contains("MUSE_SYNC_UPDATE")
}

pub fn resolve_muse_from(
    real: &Path,
    command: &Path,
    is_windows: bool,
    env: &HashMap<String, String>,
) -> ResolvedMaintenance {
    let latest = muse_channel(env).map(LatestVersionSource::MuseChannel);
    if is_windows || !is_muse_launcher(real) {
        return ResolvedMaintenance::manual(latest);
    }
    let mut env_overrides = Vec::new();
    if let Some(ch) = env.get("MUSE_CHANNEL").filter(|s| !s.is_empty()) {
        env_overrides.push(("MUSE_CHANNEL".into(), Some(ch.clone())));
    }
    env_overrides.push(("MUSE_NO_AUTO_UPDATE".into(), Some("0".into())));
    env_overrides.push(("MUSE_SYNC_UPDATE".into(), Some("1".into())));
    env_overrides.push(("MUSE_UPDATE_INTERVAL_SECONDS".into(), Some("0".into())));
    ResolvedMaintenance {
        installer: InstallerKind::SelfManaged,
        plan: Some(UpdatePlan {
            installer: InstallerKind::SelfManaged,
            program: command.to_string_lossy().into_owned(),
            args: vec!["--version".into()],
            lock_key: format!("muse:{}", real.display()),
        }),
        env_overrides,
        manual_hint: None,
        latest_source: latest,
    }
}

pub(super) async fn resolve_muse(probe: &EngineProbe) -> ResolvedMaintenance {
    let env = current_env();
    let latest = muse_channel(&env).map(LatestVersionSource::MuseChannel);
    let Some(command) = &probe.path else {
        return ResolvedMaintenance::manual(latest);
    };
    if cfg!(windows) {
        return ResolvedMaintenance::manual(latest);
    }
    let real = real_path(command);
    if let Some(mise) = resolve_mise(
        command,
        &real,
        Some(MiseToolSpec {
            tool: "muse",
            upgrade: true,
        }),
        &env,
        latest.clone(),
    )
    .await
    {
        return mise;
    }
    resolve_muse_from(&real, command, false, &env)
}
