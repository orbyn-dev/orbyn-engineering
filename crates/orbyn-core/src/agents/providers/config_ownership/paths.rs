//! Where a provider's own profile files live. Production reads the person's real home
//! and the provider's documented environment variables. Tests set `provider_home` so no
//! test reads or writes the person's real configuration.

use std::path::{Component, Path, PathBuf};

/// Resolved locations for provider configuration ownership.
#[derive(Clone, Debug, Default)]
pub(crate) struct ConfigPaths {
    /// Redirects provider homes under one folder. Only a test sets this.
    pub provider_home: Option<PathBuf>,
}

/// Local admin files Codex may read for enforced requirements or legacy managed defaults.
#[derive(Clone, Debug, Default)]
pub(crate) struct CodexAdminPaths {
    pub requirements: Option<PathBuf>,
    pub legacy_managed: Option<PathBuf>,
}

impl ConfigPaths {
    /// The shared Codex home: `$CODEX_HOME`, else the person's `~/.codex`, matching the Codex driver.
    pub(crate) fn codex_home(&self) -> Option<PathBuf> {
        if let Some(home) = &self.provider_home {
            return Some(home.join(".codex"));
        }
        if let Some(dir) = std::env::var_os("CODEX_HOME").filter(|value| !value.is_empty()) {
            return Some(PathBuf::from(dir));
        }
        // The Codex driver reads the account's own home, never HOME, which a launcher can move.
        crate::util::account_home()
            .or_else(crate::util::home_dir)
            .map(|home| home.join(".codex"))
    }

    /// The local Codex admin requirements files, when the platform has documented paths.
    /// Tests set `provider_home` so this reads `<provider_home>/codex-requirements.toml` and
    /// `<provider_home>/codex-managed-config.toml`. Cloud-managed Agent Security requirements
    /// and macOS MDM (`com.openai.codex`) are not local files and are not read here.
    pub(crate) fn codex_admin_paths(&self) -> CodexAdminPaths {
        if let Some(home) = &self.provider_home {
            return CodexAdminPaths {
                requirements: Some(home.join("codex-requirements.toml")),
                legacy_managed: Some(home.join("codex-managed-config.toml")),
            };
        }
        #[cfg(target_os = "windows")]
        {
            let root = std::env::var_os("ProgramData")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
                .join("OpenAI")
                .join("Codex");
            CodexAdminPaths {
                requirements: Some(root.join("requirements.toml")),
                legacy_managed: Some(root.join("managed_config.toml")),
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let root = PathBuf::from("/etc/codex");
            CodexAdminPaths {
                requirements: Some(root.join("requirements.toml")),
                legacy_managed: Some(root.join("managed_config.toml")),
            }
        }
    }

    /// The Claude user settings file: an explicit `config_dir`, else `$CLAUDE_CONFIG_DIR`,
    /// else `~/.claude`.
    pub(crate) fn claude_settings(&self, config_dir: Option<&str>) -> Option<PathBuf> {
        if let Some(dir) = config_dir.map(str::trim).filter(|dir| !dir.is_empty()) {
            return Some(expand_tilde(dir, self.home_dir())?.join("settings.json"));
        }
        self.claude_home().map(|home| home.join("settings.json"))
    }

    fn claude_home(&self) -> Option<PathBuf> {
        if let Some(home) = &self.provider_home {
            return Some(home.join(".claude"));
        }
        if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|value| !value.is_empty()) {
            return Some(normalize(Path::new(&dir)));
        }
        crate::util::home_dir().map(|home| home.join(".claude"))
    }

    /// Claude's managed policy settings file, when the platform has a documented path.
    /// A test's `provider_home` holds one at `<provider_home>/managed-settings.json`.
    pub(crate) fn claude_managed_settings(&self) -> Option<PathBuf> {
        if let Some(home) = &self.provider_home {
            return Some(home.join("managed-settings.json"));
        }
        #[cfg(target_os = "macos")]
        {
            Some(PathBuf::from(
                "/Library/Application Support/ClaudeCode/managed-settings.json",
            ))
        }
        #[cfg(target_os = "windows")]
        {
            let root = std::env::var_os("ProgramData")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
            Some(root.join("ClaudeCode").join("managed-settings.json"))
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            Some(PathBuf::from("/etc/claude-code/managed-settings.json"))
        }
    }

    fn home_dir(&self) -> Option<PathBuf> {
        self.provider_home.clone().or_else(crate::util::home_dir)
    }
}

/// Expands a leading `~` and normalizes lexical components without touching the filesystem.
pub(crate) fn expand_tilde(raw: &str, home: Option<PathBuf>) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    if trimmed == "~" {
        return home;
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        return home.map(|home| normalize(&home.join(rest)));
    }
    Some(normalize(Path::new(trimmed)))
}

/// Removes `.` and resolves `..` lexically. Never follows a symlink.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_expansion_and_normalization_are_lexical() {
        let home = PathBuf::from("/home/person");
        assert_eq!(
            expand_tilde("~/cfg/../work", Some(home.clone())),
            Some(PathBuf::from("/home/person/work"))
        );
        assert_eq!(
            expand_tilde("/opt/./tool", Some(home.clone())),
            Some(PathBuf::from("/opt/tool"))
        );
        assert_eq!(expand_tilde("   ", Some(home.clone())), None);
        assert_eq!(expand_tilde("~", Some(home.clone())), Some(home.clone()));
        assert_eq!(expand_tilde("/x/../..", None), Some(PathBuf::from("/..")));
    }

    #[test]
    fn provider_home_keeps_both_profiles_under_one_test_folder() {
        let home = PathBuf::from("/tmp/orbyn-home");
        let paths = ConfigPaths {
            provider_home: Some(home.clone()),
        };
        assert_eq!(
            paths.codex_home().map(|home| home.join("config.toml")),
            Some(home.join(".codex/config.toml"))
        );
        assert_eq!(
            paths.claude_settings(None),
            Some(home.join(".claude/settings.json"))
        );
        assert_eq!(
            paths.claude_settings(Some("~/work-claude")),
            Some(home.join("work-claude/settings.json"))
        );
        assert_eq!(
            paths.claude_managed_settings(),
            Some(home.join("managed-settings.json"))
        );
    }
}
