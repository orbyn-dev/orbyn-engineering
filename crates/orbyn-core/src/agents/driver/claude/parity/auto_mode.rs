//! Checks Claude Code settings sources (managed, remote, user, project, local)
//! for `disableAutoMode == "disable"` or `permissions.disableAutoMode == "disable"`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde_json::Value;

const CONFIG_ENV: &str = "CLAUDE_CONFIG_DIR";
const MAX_SETTINGS_BYTES: u64 = 256 * 1024;

/// Returns `true` when any managed, remote, user, project, or local Claude settings
/// file disables auto mode (`disableAutoMode == "disable"` or
/// `permissions.disableAutoMode == "disable"`).
pub(crate) fn is_auto_mode_disabled(cwd: &Path, config_dir: Option<&Path>) -> bool {
    let resolved_config = resolve_config_dir(config_dir, cwd);
    let managed = managed_settings_path();
    is_auto_mode_disabled_in(cwd, resolved_config.as_deref(), managed.as_deref())
}

fn is_auto_mode_disabled_in(
    cwd: &Path,
    config_dir: Option<&Path>,
    managed_path: Option<&Path>,
) -> bool {
    let mut candidates: Vec<PathBuf> = Vec::with_capacity(5);
    if let Some(managed) = managed_path {
        candidates.push(managed.to_path_buf());
    }
    if let Some(config) = config_dir {
        candidates.push(config.join("remote-settings.json"));
        candidates.push(config.join("settings.json"));
    }
    candidates.push(cwd.join(".claude").join("settings.json"));
    candidates.push(cwd.join(".claude").join("settings.local.json"));

    candidates.iter().any(|path| file_disables_auto_mode(path))
}

fn file_disables_auto_mode(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() > MAX_SETTINGS_BYTES {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    value_disables_auto_mode(&value)
}

fn value_disables_auto_mode(value: &Value) -> bool {
    let top_level = value
        .get("disableAutoMode")
        .and_then(Value::as_str)
        .is_some_and(|v| v == "disable");
    let nested = value
        .get("permissions")
        .and_then(|p| p.get("disableAutoMode"))
        .and_then(Value::as_str)
        .is_some_and(|v| v == "disable");
    top_level || nested
}

fn resolve_config_dir(explicit: Option<&Path>, cwd: &Path) -> Option<PathBuf> {
    if let Some(dir) = explicit {
        return Some(dir.to_path_buf());
    }
    let env_dir = std::env::var_os(CONFIG_ENV);
    resolve_config_dir_from(env_dir.as_deref(), cwd)
}

fn resolve_config_dir_from(env_value: Option<&OsStr>, cwd: &Path) -> Option<PathBuf> {
    if let Some(value) = env_value.filter(|v| !v.is_empty()) {
        let path = PathBuf::from(value);
        return Some(if path.is_absolute() {
            path
        } else {
            cwd.join(path)
        });
    }
    crate::util::home_dir()
        .filter(|h| !h.as_os_str().is_empty())
        .map(|h| h.join(".claude"))
}

fn managed_settings_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        Some(PathBuf::from(
            "/Library/Application Support/ClaudeCode/managed-settings.json",
        ))
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("ProgramData")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        Some(base.join("ClaudeCode").join("managed-settings.json"))
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        Some(PathBuf::from("/etc/claude-code/managed-settings.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enabled_when_no_settings_files_exist() {
        let dir = crate::testing::TempDir::new();
        let cwd = dir.path().join("project");
        let cfg = dir.path().join("claude-home");
        let managed = dir.path().join("managed-settings.json");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&cfg).unwrap();
        assert!(!is_auto_mode_disabled_in(&cwd, Some(&cfg), Some(&managed)));
    }

    #[test]
    fn disabled_by_top_level_in_user_project_local_or_managed() {
        let dir = crate::testing::TempDir::new();
        let cwd = dir.path().join("project");
        let cfg = dir.path().join("claude-home");
        let managed = dir.path().join("managed-settings.json");
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        std::fs::create_dir_all(&cfg).unwrap();

        // Managed
        std::fs::write(&managed, r#"{"disableAutoMode":"disable"}"#).unwrap();
        assert!(is_auto_mode_disabled_in(&cwd, Some(&cfg), Some(&managed)));
        std::fs::remove_file(&managed).unwrap();

        // Remote managed
        std::fs::write(
            cfg.join("remote-settings.json"),
            r#"{"permissions":{"disableAutoMode":"disable"}}"#,
        )
        .unwrap();
        assert!(is_auto_mode_disabled_in(&cwd, Some(&cfg), Some(&managed)));
        std::fs::remove_file(cfg.join("remote-settings.json")).unwrap();

        // User
        std::fs::write(
            cfg.join("settings.json"),
            r#"{"permissions":{"disableAutoMode":"disable"}}"#,
        )
        .unwrap();
        assert!(is_auto_mode_disabled_in(&cwd, Some(&cfg), Some(&managed)));
        std::fs::remove_file(cfg.join("settings.json")).unwrap();

        // Project
        std::fs::write(
            cwd.join(".claude/settings.json"),
            r#"{"disableAutoMode":"disable"}"#,
        )
        .unwrap();
        assert!(is_auto_mode_disabled_in(&cwd, Some(&cfg), Some(&managed)));
        std::fs::remove_file(cwd.join(".claude/settings.json")).unwrap();

        // Local
        std::fs::write(
            cwd.join(".claude/settings.local.json"),
            r#"{"permissions":{"disableAutoMode":"disable"}}"#,
        )
        .unwrap();
        assert!(is_auto_mode_disabled_in(&cwd, Some(&cfg), Some(&managed)));
    }

    #[test]
    fn false_or_invalid_json_does_not_disable() {
        let dir = crate::testing::TempDir::new();
        let cwd = dir.path().join("project");
        let cfg = dir.path().join("claude-home");
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        std::fs::create_dir_all(&cfg).unwrap();

        std::fs::write(
            cfg.join("settings.json"),
            r#"{"disableAutoMode":false,"permissions":{"disableAutoMode":false}}"#,
        )
        .unwrap();
        std::fs::write(cwd.join(".claude/settings.json"), "{not json").unwrap();

        assert!(!is_auto_mode_disabled_in(&cwd, Some(&cfg), None));
    }
}
