//! Shared ownership detection (Nix, Homebrew, MacPorts, mise) and maintenance
//! plan types used across provider-specific resolvers.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use orbyn_contracts::InstallerKind;
use serde::Deserialize;

use super::{ROOT_TIMEOUT, tool_answer};
use crate::agents::driver::UpdatePlan;
use crate::agents::engines::lifecycle::probe::{capture, real_path};
use crate::host::process::resolve;

pub(super) const WRAPPER_SCRIPT_MAX_BYTES: u64 = 16 * 1024;

/// Where to fetch the latest version when not supplied directly by the driver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LatestVersionSource {
    /// npm registry package (`https://registry.npmjs.org/{pkg}/latest`).
    Npm(String),
    /// Claude native release channel (`https://downloads.claude.ai/claude-code-releases/{channel}`).
    ClaudeChannel(String),
    /// `fx` latest release text file (`https://releases.fx.sh/latest.txt`).
    FxReleases,
    /// Muse channel manifest (`https://api.meta.ai/muse-code/channels/{channel}`).
    MuseChannel(String),
}

/// Resolved maintenance plan for a provider binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedMaintenance {
    pub installer: InstallerKind,
    pub plan: Option<UpdatePlan>,
    /// Environment overrides applied when running `plan`:
    /// `Some(val)` sets the variable; `None` removes it from the child env.
    pub env_overrides: Vec<(String, Option<String>)>,
    /// Provider-specific manual update hint when `plan` is `None`.
    pub manual_hint: Option<String>,
    /// Optional custom latest-version source.
    pub latest_source: Option<LatestVersionSource>,
}

impl ResolvedMaintenance {
    pub fn manual(latest_source: Option<LatestVersionSource>) -> Self {
        Self {
            installer: InstallerKind::Unknown,
            plan: None,
            env_overrides: Vec::new(),
            manual_hint: None,
            latest_source,
        }
    }

    pub fn from_plan(
        installer: InstallerKind,
        plan: Option<UpdatePlan>,
        latest_source: Option<LatestVersionSource>,
    ) -> Self {
        Self {
            installer,
            plan,
            env_overrides: Vec::new(),
            manual_hint: None,
            latest_source,
        }
    }
}

/// Homebrew formula vs cask ownership extracted from a resolved path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HomebrewKind {
    Formula,
    Cask,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomebrewOwnership {
    pub kind: HomebrewKind,
    pub name: String,
    pub prefix: String,
}

pub fn homebrew_ownership_from_path(real_path: &str) -> Option<HomebrewOwnership> {
    let slashed = real_path.replace('\\', "/");
    let lower = slashed.to_lowercase();
    let (prefix_end, kind, after) = if let Some(idx) = lower.find("/cellar/") {
        (
            idx,
            HomebrewKind::Formula,
            &slashed[idx + "/cellar/".len()..],
        )
    } else {
        let idx = lower.find("/caskroom/")?;
        (
            idx,
            HomebrewKind::Cask,
            &slashed[idx + "/caskroom/".len()..],
        )
    };
    let name = after.split('/').next().filter(|part| !part.is_empty())?;
    Some(HomebrewOwnership {
        kind,
        name: name.to_owned(),
        prefix: slashed[..prefix_end].to_owned(),
    })
}

/// Mise registry tool mapping for a provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MiseToolSpec {
    pub tool: &'static str,
    /// When `false`, mise still claims installs of this tool, but leaves them manual-only.
    pub upgrade: bool,
}

#[derive(Debug, Deserialize)]
pub struct MiseInstallRecord {
    pub install_path: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub requested_version: Option<String>,
}

pub fn normalize_lower(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

pub(super) fn current_env() -> HashMap<String, String> {
    std::env::vars().collect()
}

pub(super) fn read_wrapper_script(path: &Path) -> String {
    let Ok(meta) = std::fs::metadata(path) else {
        return String::new();
    };
    if !meta.is_file() || meta.len() > WRAPPER_SCRIPT_MAX_BYTES {
        return String::new();
    }
    std::fs::read(path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

/// A mise shim or command wrapper is a link to `mise` itself.
pub fn is_mise_executable_path(path: &str) -> bool {
    let lower = normalize_lower(path);
    let base = lower.rsplit('/').next().unwrap_or("");
    base == "mise" || base == "mise.exe"
}

/// Paths mise owns. npm globals under mise's own Node belong to npm, not mise.
pub fn is_mise_command_path(path: &str, env: &HashMap<String, String>) -> bool {
    let lower = normalize_lower(path);
    let join_root = |root: Option<&String>, seg: Option<&str>| -> Option<String> {
        let root = root.filter(|s| !s.is_empty())?;
        let base = normalize_lower(root).trim_end_matches('/').to_owned();
        Some(match seg {
            Some(s) => format!("{base}/{s}"),
            None => base,
        })
    };
    let under_dir = |dir: Option<&str>| -> bool {
        dir.is_some_and(|d| lower.starts_with(&format!("{}/", d.trim_end_matches('/'))))
    };
    let install_roots = [
        join_root(env.get("MISE_DATA_DIR"), Some("installs")),
        join_root(env.get("MISE_DATA_DIR"), Some("i")),
        join_root(env.get("MISE_SYSTEM_DATA_DIR"), Some("installs")),
        join_root(env.get("MISE_INSTALLS_DIR"), None),
        join_root(env.get("MISE_INSTALL_STORE_DIR"), None),
        join_root(env.get("MISE_SYSTEM_INSTALLS_DIR"), None),
    ];
    let other_roots = [
        join_root(env.get("MISE_DATA_DIR"), Some("shims")),
        join_root(env.get("MISE_DATA_DIR"), Some("command-wrappers")),
        join_root(env.get("MISE_SYSTEM_DATA_DIR"), Some("shims")),
    ];
    (lower.contains("/mise/installs/") && !lower.contains("/mise/installs/node/"))
        || lower.contains("/mise/shims/")
        || lower.contains("/mise/command-wrappers/")
        || install_roots.iter().flatten().any(|root| {
            let node_dir = format!("{root}/node");
            under_dir(Some(root.as_str())) && !under_dir(Some(node_dir.as_str()))
        })
        || other_roots
            .iter()
            .flatten()
            .any(|root| under_dir(Some(root.as_str())))
}

pub fn is_mise_wrapper_script(real: &Path) -> bool {
    let script = read_wrapper_script(real);
    if !script.starts_with("#!") {
        return false;
    }
    let bytes = script.as_bytes();
    for (idx, _) in script.match_indices("mise") {
        let before_ok =
            idx == 0 || (!bytes[idx - 1].is_ascii_alphanumeric() && bytes[idx - 1] != b'_');
        if !before_ok {
            continue;
        }
        let rest = &script[idx + 4..];
        let trimmed = rest.trim_start_matches([' ', '\t']);
        let word_end = |s: &str, len: usize| {
            s.as_bytes()
                .get(len)
                .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_')
        };
        if trimmed.len() < rest.len()
            && ((trimmed.starts_with('x') && word_end(trimmed, 1))
                || (trimmed.starts_with("exec") && word_end(trimmed, 4)))
        {
            return true;
        }
    }
    false
}

/// Pure decision helper for mise ownership given `mise ls --json --installed <tool>` records.
pub fn resolve_mise_from_records(
    command: &Path,
    real: &Path,
    mise_program: &str,
    spec: MiseToolSpec,
    which_real: Option<&Path>,
    records: &[MiseInstallRecord],
    configured_tool: Option<&str>,
) -> Option<ResolvedMaintenance> {
    let is_shim = is_mise_executable_path(&real.to_string_lossy());
    let binary = if is_shim { which_real? } else { real };
    let binary_norm = normalize_lower(&binary.to_string_lossy());
    let runs_binary =
        which_real.is_some_and(|w| normalize_lower(&w.to_string_lossy()) == binary_norm);
    let owning: Vec<&MiseInstallRecord> = records
        .iter()
        .filter(|rec| {
            let root = normalize_lower(&rec.install_path);
            binary_norm.starts_with(&format!("{}/", root.trim_end_matches('/')))
        })
        .collect();
    if owning.is_empty() {
        return None;
    }
    if !runs_binary {
        return Some(ResolvedMaintenance::manual(None));
    }
    let Some(install) = owning
        .iter()
        .find(|rec| rec.active && rec.requested_version.as_deref() == Some("latest"))
    else {
        return Some(ResolvedMaintenance::manual(None));
    };
    if !spec.upgrade {
        return Some(ResolvedMaintenance::manual(None));
    }
    if !is_shim {
        let tool_dir = install
            .install_path
            .replace('\\', "/")
            .trim_end_matches('/')
            .rsplit_once('/')
            .map(|(dir, _)| dir.to_owned())
            .unwrap_or_default();
        let latest_dir = format!(
            "{}/latest/",
            normalize_lower(&tool_dir).trim_end_matches('/')
        );
        if !normalize_lower(&command.to_string_lossy()).starts_with(&latest_dir) {
            return Some(ResolvedMaintenance::manual(None));
        }
    }
    let target_tool = configured_tool.unwrap_or(spec.tool);
    Some(ResolvedMaintenance::from_plan(
        InstallerKind::SelfManaged,
        Some(UpdatePlan {
            installer: InstallerKind::SelfManaged,
            program: mise_program.to_owned(),
            args: vec!["upgrade".into(), target_tool.to_owned()],
            lock_key: "mise".into(),
        }),
        None,
    ))
}

pub(super) async fn resolve_mise(
    command: &Path,
    real: &Path,
    spec: Option<MiseToolSpec>,
    env: &HashMap<String, String>,
    latest_source: Option<LatestVersionSource>,
) -> Option<ResolvedMaintenance> {
    let real_str = real.to_string_lossy();
    let cmd_str = command.to_string_lossy();
    let is_shim = is_mise_executable_path(&real_str);
    let looks_mise = is_shim
        || is_mise_command_path(&cmd_str, env)
        || is_mise_command_path(&real_str, env)
        || is_mise_wrapper_script(real);
    let Some(spec) = spec else {
        return looks_mise.then(|| ResolvedMaintenance::manual(latest_source));
    };
    let cmd_stem = normalize_lower(&cmd_str)
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim_end_matches(".exe")
        .trim_end_matches(".cmd")
        .trim_end_matches(".bat")
        .trim_end_matches(".ps1")
        .to_owned();
    if is_shim && cmd_stem != spec.tool {
        return Some(ResolvedMaintenance::manual(latest_source));
    }
    if !looks_mise {
        return None;
    }
    let mise_program = resolve("mise")
        .map(|resolved| resolved.program.to_string_lossy().into_owned())
        .or_else(|| is_shim.then(|| real_str.into_owned()));
    let Some(mise_program) = mise_program else {
        return Some(ResolvedMaintenance::manual(latest_source));
    };
    let which = tool_answer(&mise_program, &["which", spec.tool])
        .await
        .map(|p| real_path(Path::new(&p)));
    let listing = tool_answer(&mise_program, &["ls", "--json", "--installed", spec.tool]).await;
    let records: Vec<MiseInstallRecord> = listing
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    let configured_tool = if records.is_empty() {
        None
    } else {
        tool_answer(&mise_program, &["ls", "--json", "--installed"])
            .await
            .and_then(|all| {
                serde_json::from_str::<HashMap<String, Vec<MiseInstallRecord>>>(&all).ok()
            })
            .and_then(|map| {
                let target_paths: HashSet<&str> =
                    records.iter().map(|r| r.install_path.as_str()).collect();
                map.into_iter().find_map(|(name, installs)| {
                    installs
                        .iter()
                        .any(|i| target_paths.contains(i.install_path.as_str()))
                        .then_some(name)
                })
            })
    };
    match resolve_mise_from_records(
        command,
        real,
        &mise_program,
        spec,
        which.as_deref(),
        &records,
        configured_tool.as_deref(),
    ) {
        Some(mut resolved) => {
            resolved.latest_source = latest_source;
            Some(resolved)
        }
        None => Some(ResolvedMaintenance::manual(latest_source)),
    }
}

/// Parses `port provides <path>` stdout for the owning port name.
pub fn parse_macports_provides(output: &str) -> Option<String> {
    let (_, after) = output.split_once(" is provided by: ")?;
    let name = after.split_whitespace().next()?;
    let valid = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'));
    Some(if valid {
        name.to_owned()
    } else {
        String::new()
    })
}

pub(super) async fn resolve_macports_owner(
    command: &Path,
    real: &Path,
    is_windows: bool,
) -> Option<String> {
    if is_windows {
        return None;
    }
    let mut unique_paths = Vec::new();
    for p in [command, real] {
        if !unique_paths.contains(&p) {
            unique_paths.push(p);
        }
    }
    let mut port_bins = HashSet::new();
    for p in &unique_paths {
        let mut dir = p.parent();
        while let Some(current) = dir {
            port_bins.insert(current.join("bin").join("port"));
            dir = current.parent();
        }
    }
    for port_bin in port_bins {
        if !port_bin.is_file() {
            continue;
        }
        let Some(prefix_dir) = port_bin.parent().and_then(Path::parent) else {
            continue;
        };
        let prefix = format!(
            "{}/",
            normalize_lower(&prefix_dir.to_string_lossy()).trim_end_matches('/')
        );
        let owned: Vec<String> = unique_paths
            .iter()
            .filter(|p| normalize_lower(&p.to_string_lossy()).starts_with(&prefix))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if owned.is_empty() {
            continue;
        }
        let Some(resolved) = resolve(&port_bin.to_string_lossy()) else {
            return Some(String::new());
        };
        let mut args = vec!["provides"];
        args.extend(owned.iter().map(String::as_str));
        let Some(captured) = capture(&resolved, &args, ROOT_TIMEOUT).await else {
            return Some(String::new());
        };
        if captured.status != 0 {
            return Some(String::new());
        }
        if let Some(name) = parse_macports_provides(&captured.stdout) {
            return Some(name);
        }
    }
    None
}
