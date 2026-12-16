//! Versioned, isolated tool directories and install receipts for ACP Registry agents.
//!
//! Pinned `npx` (`@scope/pkg@1.2.3` or `pkg@1.2.3`) and `uvx` (`pkg==1.2.3`) packages
//! install into `<data_dir>/acp-agents/<id>/<version>/{npm|python}` so each version is
//! isolated and resolves directly to its installed executable. Every install writes a
//! `receipt.json` so background update checks know the installed version and distribution.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use super::{AGENTS_DIR, Package, safe_name, safe_package};
use crate::error::Result;
use crate::host::process::resolve;

pub(super) const RECEIPT_FILE: &str = "receipt.json";
const TOOL_INSTALL_TIMEOUT: Duration = Duration::from_secs(180);

/// A validated package specifier with an exact pinned version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedPackage {
    pub name: String,
    pub version: String,
}

/// Metadata recorded after installing an ACP Registry agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallReceipt {
    pub agent_id: String,
    pub version: String,
    pub distribution: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    pub binary_path: String,
}

/// Checks that `version` is an exact pinned version (e.g. `1.2.3`, `0.4.0-rc.1`),
/// never a range (`^`, `~`, `>=`, `*`) or moving tag (`latest`, `next`).
fn is_exact_version(version: &str) -> bool {
    if !safe_name(version) {
        return false;
    }
    let core = version.split(['-', '+']).next().unwrap_or_default();
    if !core.contains('.') {
        return false;
    }
    core.split('.')
        .all(|segment| !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()))
}

/// Parses a pinned npm package specifier (`@scope/pkg@1.2.3` or `pkg@1.2.3`).
pub fn parse_pinned_npm_package(spec: &str) -> Option<PinnedPackage> {
    if !safe_package(spec) {
        return None;
    }
    let (name, version) = if let Some(rest) = spec.strip_prefix('@') {
        let slash = rest.find('/')?;
        let after_slash = &rest[slash + 1..];
        let at = after_slash.rfind('@')?;
        let scope_and_pkg = &spec[..1 + slash + 1 + at];
        let ver = &after_slash[at + 1..];
        if slash == 0 || at == 0 {
            return None;
        }
        (scope_and_pkg, ver)
    } else {
        let (name, ver) = spec.rsplit_once('@')?;
        if name.is_empty() || name.contains('@') {
            return None;
        }
        (name, ver)
    };
    if !is_exact_version(version) {
        return None;
    }
    Some(PinnedPackage {
        name: name.to_owned(),
        version: version.to_owned(),
    })
}

/// Parses a pinned Python package specifier (`pkg==1.2.3`).
pub fn parse_pinned_python_package(spec: &str) -> Option<PinnedPackage> {
    if !safe_package(spec) {
        return None;
    }
    let (name, version) = spec.split_once("==")?;
    if name.is_empty()
        || version.contains("==")
        || name
            .bytes()
            .any(|b| matches!(b, b'<' | b'>' | b'!' | b'~' | b'=' | b','))
    {
        return None;
    }
    if !is_exact_version(version) {
        return None;
    }
    Some(PinnedPackage {
        name: name.to_owned(),
        version: version.to_owned(),
    })
}

/// Path to the active `receipt.json` for an installed ACP Registry agent.
pub fn receipt_path(data_dir: &Path, agent_id: &str) -> PathBuf {
    data_dir.join(AGENTS_DIR).join(agent_id).join(RECEIPT_FILE)
}

/// Isolated npm prefix root for a specific agent version.
pub fn npm_tool_dir(data_dir: &Path, agent_id: &str, version: &str) -> PathBuf {
    data_dir
        .join(AGENTS_DIR)
        .join(agent_id)
        .join(version)
        .join("npm")
}

/// Isolated Python `uv tool` root for a specific agent version.
pub fn python_tool_dir(data_dir: &Path, agent_id: &str, version: &str) -> PathBuf {
    data_dir
        .join(AGENTS_DIR)
        .join(agent_id)
        .join(version)
        .join("python")
}

/// Writes `receipt.json` for an installed agent.
pub fn write_receipt(data_dir: &Path, receipt: &InstallReceipt) -> Result<()> {
    let path = receipt_path(data_dir, &receipt.agent_id);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(receipt)?;
    std::fs::write(path, bytes)?;
    Ok(())
}

/// Reads the saved `receipt.json` for an installed agent, if present and valid.
pub fn read_receipt(data_dir: &Path, agent_id: &str) -> Option<InstallReceipt> {
    if !safe_name(agent_id) {
        return None;
    }
    let bytes = std::fs::read(receipt_path(data_dir, agent_id)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Lists all valid `receipt.json` files under `<data_dir>/acp-agents/*`.
pub fn list_receipts(data_dir: &Path) -> Vec<InstallReceipt> {
    let root = data_dir.join(AGENTS_DIR);
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut receipts = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if let Some(receipt) = read_receipt(data_dir, &name) {
            receipts.push(receipt);
        }
    }
    receipts
}

/// Resolves the installed executable inside an isolated npm prefix directory.
pub(super) fn resolve_npm_bin(root: &Path, package_name: &str) -> Option<PathBuf> {
    let bin_dir = if cfg!(windows) {
        root.to_path_buf()
    } else {
        root.join("bin")
    };
    let pkg_json_path = if cfg!(windows) {
        root.join("node_modules")
            .join(package_name)
            .join("package.json")
    } else {
        root.join("lib")
            .join("node_modules")
            .join(package_name)
            .join("package.json")
    };
    if let Ok(bytes) = std::fs::read(pkg_json_path)
        && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes)
    {
        if let Some(bin_map) = val.get("bin").and_then(serde_json::Value::as_object) {
            for name in bin_map.keys() {
                if let Some(found) = find_executable_in_dir(&bin_dir, name) {
                    return Some(found);
                }
            }
        } else if val.get("bin").and_then(serde_json::Value::as_str).is_some() {
            let short = package_name.rsplit('/').next().unwrap_or(package_name);
            if let Some(found) = find_executable_in_dir(&bin_dir, short) {
                return Some(found);
            }
        }
    }
    let short = package_name.rsplit('/').next().unwrap_or(package_name);
    if let Some(found) = find_executable_in_dir(&bin_dir, short) {
        return Some(found);
    }
    single_file_in_dir(&bin_dir)
}

/// Resolves the installed executable inside an isolated `uv tool` bin directory.
pub(super) fn resolve_python_bin(bin_dir: &Path, package_name: &str) -> Option<PathBuf> {
    let base = package_name
        .split('[')
        .next()
        .unwrap_or(package_name)
        .trim();
    for candidate in [
        base.to_owned(),
        base.replace('_', "-"),
        base.replace('-', "_"),
    ] {
        if let Some(found) = find_executable_in_dir(bin_dir, &candidate) {
            return Some(found);
        }
    }
    single_file_in_dir(bin_dir)
}

fn find_executable_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    if !safe_name(name) {
        return None;
    }
    let candidates: Vec<String> = if cfg!(windows) {
        vec![
            format!("{name}.cmd"),
            format!("{name}.exe"),
            name.to_owned(),
        ]
    } else {
        vec![name.to_owned()]
    };
    candidates
        .into_iter()
        .map(|candidate| dir.join(candidate))
        .find(|path| path.is_file())
}

fn single_file_in_dir(dir: &Path) -> Option<PathBuf> {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    if entries.len() == 1 {
        entries.into_iter().next()
    } else {
        None
    }
}

/// Attempts an isolated, versioned `npm install --global` for a pinned npm package.
/// Returns `Ok(None)` when the package is unpinned, `npm` is not installed, or the
/// isolated install fails so the caller can fall back to `npx -y`.
pub(super) async fn try_install_npm_pinned(
    data_dir: &Path,
    agent_id: &str,
    version: &str,
    package: &Package,
) -> Result<Option<(String, Vec<String>, InstallReceipt)>> {
    let Some(pinned) = parse_pinned_npm_package(&package.package) else {
        return Ok(None);
    };
    let Some(npm) = resolve("npm") else {
        return Ok(None);
    };
    let root = npm_tool_dir(data_dir, agent_id, version);
    std::fs::create_dir_all(&root)?;

    let mut command = Command::new(&npm.path);
    command
        .arg("install")
        .arg("--global")
        .arg(&package.package)
        .arg("--prefix")
        .arg(&root)
        .env("npm_config_prefix", &root);
    crate::host::child_env::for_tool(command.as_std_mut());
    command.kill_on_drop(true);

    let output = match tokio::time::timeout(TOOL_INSTALL_TIMEOUT, command.output()).await {
        Ok(Ok(output)) if output.status.success() => output,
        _ => {
            let _ = std::fs::remove_dir_all(&root);
            return Ok(None);
        }
    };
    let _ = output;

    let Some(bin_path) = resolve_npm_bin(&root, &pinned.name) else {
        let _ = std::fs::remove_dir_all(&root);
        return Ok(None);
    };
    let binary_path = bin_path.to_string_lossy().into_owned();
    let receipt = InstallReceipt {
        agent_id: agent_id.to_owned(),
        version: version.to_owned(),
        distribution: "npx".to_owned(),
        package: Some(package.package.clone()),
        binary_path: binary_path.clone(),
    };
    write_receipt(data_dir, &receipt)?;
    Ok(Some((binary_path, package.args.clone(), receipt)))
}

/// Attempts an isolated, versioned `uv tool install --force` for a pinned Python package.
/// Returns `Ok(None)` when the package is unpinned, `uv` is not installed, or the
/// isolated install fails so the caller can fall back to `uvx`.
pub(super) async fn try_install_uv_pinned(
    data_dir: &Path,
    agent_id: &str,
    version: &str,
    package: &Package,
) -> Result<Option<(String, Vec<String>, InstallReceipt)>> {
    let Some(pinned) = parse_pinned_python_package(&package.package) else {
        return Ok(None);
    };
    let Some(uv) = resolve("uv") else {
        return Ok(None);
    };
    let root = python_tool_dir(data_dir, agent_id, version);
    let tools_dir = root.join("tools");
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&tools_dir)?;
    std::fs::create_dir_all(&bin_dir)?;

    let mut command = Command::new(&uv.path);
    command
        .arg("tool")
        .arg("install")
        .arg("--force")
        .arg(&package.package)
        .env("UV_TOOL_DIR", &tools_dir)
        .env("UV_TOOL_BIN_DIR", &bin_dir);
    crate::host::child_env::for_tool(command.as_std_mut());
    command.kill_on_drop(true);

    let output = match tokio::time::timeout(TOOL_INSTALL_TIMEOUT, command.output()).await {
        Ok(Ok(output)) if output.status.success() => output,
        _ => {
            let _ = std::fs::remove_dir_all(&root);
            return Ok(None);
        }
    };
    let _ = output;

    let Some(bin_path) = resolve_python_bin(&bin_dir, &pinned.name) else {
        let _ = std::fs::remove_dir_all(&root);
        return Ok(None);
    };
    let binary_path = bin_path.to_string_lossy().into_owned();
    let receipt = InstallReceipt {
        agent_id: agent_id.to_owned(),
        version: version.to_owned(),
        distribution: "uvx".to_owned(),
        package: Some(package.package.clone()),
        binary_path: binary_path.clone(),
    };
    write_receipt(data_dir, &receipt)?;
    Ok(Some((binary_path, package.args.clone(), receipt)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_npm_package_validation() {
        assert_eq!(
            parse_pinned_npm_package("@scope/agent@1.2.3"),
            Some(PinnedPackage {
                name: "@scope/agent".into(),
                version: "1.2.3".into(),
            })
        );
        assert_eq!(
            parse_pinned_npm_package("my-agent@0.4.1-rc.1"),
            Some(PinnedPackage {
                name: "my-agent".into(),
                version: "0.4.1-rc.1".into(),
            })
        );
        for unpinned in [
            "my-agent",
            "@scope/agent",
            "my-agent@latest",
            "@scope/agent@^1.2.3",
            "my-agent@~1.2.3",
            "my-agent@>=1.0.0",
            "my-agent@1.x",
            "-rf@1.2.3",
            "@/pkg@1.2.3",
        ] {
            assert_eq!(parse_pinned_npm_package(unpinned), None, "{unpinned}");
        }
    }

    #[test]
    fn pinned_python_package_validation() {
        assert_eq!(
            parse_pinned_python_package("acp-agent==2.1.0"),
            Some(PinnedPackage {
                name: "acp-agent".into(),
                version: "2.1.0".into(),
            })
        );
        for unpinned in [
            "acp-agent",
            "acp-agent>=2.1.0",
            "acp-agent~=2.1.0",
            "acp-agent==latest",
            "acp-agent==1",
            "==1.2.3",
            "-r==1.2.3",
        ] {
            assert_eq!(parse_pinned_python_package(unpinned), None, "{unpinned}");
        }
    }

    #[test]
    fn receipt_round_trip_and_bin_resolution() {
        let dir = crate::testing::TempDir::new();
        let receipt = InstallReceipt {
            agent_id: "sample-agent".into(),
            version: "1.2.3".into(),
            distribution: "npx".into(),
            package: Some("@acme/sample-agent@1.2.3".into()),
            binary_path: "/tmp/sample-agent".into(),
        };
        write_receipt(dir.path(), &receipt).unwrap();
        assert_eq!(
            read_receipt(dir.path(), "sample-agent"),
            Some(receipt.clone())
        );
        assert_eq!(list_receipts(dir.path()), vec![receipt]);
        assert_eq!(read_receipt(dir.path(), "../escape"), None);

        let npm_root = npm_tool_dir(dir.path(), "sample-agent", "1.2.3");
        let npm_bin_dir = if cfg!(windows) {
            npm_root.clone()
        } else {
            npm_root.join("bin")
        };
        std::fs::create_dir_all(&npm_bin_dir).unwrap();
        let bin_name = if cfg!(windows) {
            "sample-agent.cmd"
        } else {
            "sample-agent"
        };
        let npm_bin = npm_bin_dir.join(bin_name);
        std::fs::write(&npm_bin, "#!/bin/sh\n").unwrap();
        assert_eq!(
            resolve_npm_bin(&npm_root, "@acme/sample-agent"),
            Some(npm_bin)
        );

        let py_root = python_tool_dir(dir.path(), "sample-agent", "1.2.3");
        let py_bin_dir = py_root.join("bin");
        std::fs::create_dir_all(&py_bin_dir).unwrap();
        let py_bin_name = if cfg!(windows) {
            "sample-py.exe"
        } else {
            "sample-py"
        };
        let py_bin = py_bin_dir.join(py_bin_name);
        std::fs::write(&py_bin, "#!/bin/sh\n").unwrap();
        assert_eq!(resolve_python_bin(&py_bin_dir, "sample_py"), Some(py_bin));
    }
}
