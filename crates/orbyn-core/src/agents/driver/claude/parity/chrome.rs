//! Detects whether the Claude in Chrome browser extension is installed on this
//! machine and whether Claude Code's global config has not opted out.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The Chrome Web Store id of Claude in Chrome, the extension Claude Code connects to.
pub(crate) const CLAUDE_IN_CHROME_EXTENSION_ID: &str = "fcoeoabgfenejglbffodgkkbkcdhcgfn";
const MAX_ACCOUNT_CONFIG_BYTES: u64 = 1024 * 1024;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    MacOs,
    Windows,
    Linux,
    Other,
}

impl Platform {
    fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(target_os = "linux")]
        {
            Self::Linux
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            Self::Other
        }
    }
}

/// Returns `true` when the Claude in Chrome extension is present in a Chromium-family
/// browser profile on this host AND `<config_dir>/.claude.json` (or `~/.claude.json`)
/// does not set `claudeInChromeDefaultEnabled: false`.
pub(crate) fn is_chrome_enabled(config_dir: Option<&Path>) -> bool {
    if std::env::var_os("CLAUDE_CODE_ENABLE_CFC").is_some() {
        return false;
    }
    let Some(home) = crate::util::home_dir().filter(|h| !h.as_os_str().is_empty()) else {
        return false;
    };
    let account_config = account_config_path(
        config_dir,
        std::env::var_os("CLAUDE_CONFIG_DIR").as_deref(),
        &home,
    );
    let local_app_data = std::env::var_os("LOCALAPPDATA");
    let app_data = std::env::var_os("APPDATA");
    let xdg_config = std::env::var_os("XDG_CONFIG_HOME");
    is_chrome_enabled_with(
        Platform::current(),
        &home,
        local_app_data.as_deref(),
        app_data.as_deref(),
        xdg_config.as_deref(),
        &account_config,
    )
}

fn account_config_path(
    explicit_config_dir: Option<&Path>,
    env_config_dir: Option<&OsStr>,
    home: &Path,
) -> PathBuf {
    if let Some(dir) = explicit_config_dir {
        return dir.join(".claude.json");
    }
    if let Some(env_dir) = env_config_dir.filter(|v| !v.is_empty()) {
        return PathBuf::from(env_dir).join(".claude.json");
    }
    home.join(".claude.json")
}

fn is_chrome_enabled_with(
    platform: Platform,
    home: &Path,
    local_app_data: Option<&OsStr>,
    app_data: Option<&OsStr>,
    xdg_config: Option<&OsStr>,
    account_config: &Path,
) -> bool {
    let roots = browser_data_roots(platform, home, local_app_data, app_data, xdg_config);
    if !has_extension_in_roots(&roots) {
        return false;
    }
    read_chrome_default_enabled(account_config) != Some(false)
}

fn browser_data_roots(
    platform: Platform,
    home: &Path,
    local_app_data: Option<&OsStr>,
    app_data: Option<&OsStr>,
    xdg_config: Option<&OsStr>,
) -> Vec<PathBuf> {
    match platform {
        Platform::MacOs => {
            let support = home.join("Library").join("Application Support");
            [
                "Google/Chrome",
                "Google/Chrome Beta",
                "Google/Chrome Canary",
                "Chromium",
                "Microsoft Edge",
                "BraveSoftware/Brave-Browser",
                "Arc/User Data",
                "Vivaldi",
                "com.operasoftware.Opera",
            ]
            .into_iter()
            .map(|rel| support.join(rel))
            .collect()
        }
        Platform::Windows => {
            let local = local_app_data
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join("AppData").join("Local"));
            let roaming = app_data
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join("AppData").join("Roaming"));
            let mut roots: Vec<PathBuf> = [
                "Google/Chrome/User Data",
                "Google/Chrome Beta/User Data",
                "Google/Chrome SxS/User Data",
                "Chromium/User Data",
                "Microsoft/Edge/User Data",
                "BraveSoftware/Brave-Browser/User Data",
                "Vivaldi/User Data",
            ]
            .into_iter()
            .map(|rel| local.join(rel))
            .collect();
            roots.push(roaming.join("Opera Software").join("Opera Stable"));
            roots
        }
        Platform::Linux => {
            // The XDG spec ignores an empty or relative XDG_CONFIG_HOME.
            let config = xdg_config
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(".config"));
            [
                "google-chrome",
                "google-chrome-beta",
                "google-chrome-unstable",
                "chromium",
                "microsoft-edge",
                "BraveSoftware/Brave-Browser",
                "vivaldi",
                "opera",
            ]
            .into_iter()
            .map(|rel| config.join(rel))
            .collect()
        }
        Platform::Other => Vec::new(),
    }
}

fn is_profile_folder(name: &str) -> bool {
    if name == "Default" {
        return true;
    }
    name.strip_prefix("Profile ")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn has_extension_in_roots(roots: &[PathBuf]) -> bool {
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        // Opera keeps its one profile in the data folder itself.
        if root
            .join("Extensions")
            .join(CLAUDE_IN_CHROME_EXTENSION_ID)
            .exists()
        {
            return true;
        }
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if is_profile_folder(name_str)
                && entry
                    .path()
                    .join("Extensions")
                    .join(CLAUDE_IN_CHROME_EXTENSION_ID)
                    .exists()
            {
                return true;
            }
        }
    }
    false
}

/// Reads `claudeInChromeDefaultEnabled` from Claude's global `.claude.json`.
/// - Missing file -> `None` (not opted out).
/// - Unreadable or malformed file -> `Some(false)` (never turn Chrome on over a broken/unreadable opt-out).
/// - Boolean value -> `Some(value)`.
/// - Missing or non-boolean key -> `None`.
fn read_chrome_default_enabled(path: &Path) -> Option<bool> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(false),
    };
    if !meta.is_file() || meta.len() > MAX_ACCOUNT_CONFIG_BYTES {
        return Some(false);
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return Some(false);
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Some(false);
    };
    value
        .get("claudeInChromeDefaultEnabled")
        .and_then(Value::as_bool)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_extension_in_macos_default_and_numbered_profiles_and_opera_root() {
        // Default profile on macOS
        let dir = crate::testing::TempDir::new();
        let ext = dir
            .path()
            .join("Library/Application Support/Google/Chrome/Default/Extensions")
            .join(CLAUDE_IN_CHROME_EXTENSION_ID);
        std::fs::create_dir_all(&ext).unwrap();
        let cfg = dir.path().join(".claude.json");
        assert!(is_chrome_enabled_with(
            Platform::MacOs,
            dir.path(),
            None,
            None,
            None,
            &cfg,
        ));

        // Profile 12 on Linux with XDG_CONFIG_HOME
        let linux_dir = crate::testing::TempDir::new();
        let xdg = linux_dir.path().join("xdg");
        let linux_ext = xdg
            .join("chromium/Profile 12/Extensions")
            .join(CLAUDE_IN_CHROME_EXTENSION_ID);
        std::fs::create_dir_all(&linux_ext).unwrap();
        assert!(is_chrome_enabled_with(
            Platform::Linux,
            linux_dir.path(),
            None,
            None,
            Some(xdg.as_os_str()),
            &linux_dir.path().join(".claude.json"),
        ));

        // Opera root on Windows (APPDATA)
        let win_dir = crate::testing::TempDir::new();
        let roaming = win_dir.path().join("roaming");
        let opera_ext = roaming
            .join("Opera Software/Opera Stable/Extensions")
            .join(CLAUDE_IN_CHROME_EXTENSION_ID);
        std::fs::create_dir_all(&opera_ext).unwrap();
        assert!(is_chrome_enabled_with(
            Platform::Windows,
            win_dir.path(),
            None,
            Some(roaming.as_os_str()),
            None,
            &win_dir.path().join(".claude.json"),
        ));
    }

    #[test]
    fn ignores_non_profile_folders_and_respects_account_opt_out() {
        let dir = crate::testing::TempDir::new();
        let bad_ext = dir
            .path()
            .join("Library/Application Support/Google/Chrome/Profile abc/Extensions")
            .join(CLAUDE_IN_CHROME_EXTENSION_ID);
        std::fs::create_dir_all(&bad_ext).unwrap();
        let cfg = dir.path().join(".claude.json");
        assert!(!is_chrome_enabled_with(
            Platform::MacOs,
            dir.path(),
            None,
            None,
            None,
            &cfg,
        ));

        // Now add valid Default profile, then opt out in .claude.json
        let good_ext = dir
            .path()
            .join("Library/Application Support/Google/Chrome/Default/Extensions")
            .join(CLAUDE_IN_CHROME_EXTENSION_ID);
        std::fs::create_dir_all(&good_ext).unwrap();
        std::fs::write(&cfg, r#"{"claudeInChromeDefaultEnabled":false}"#).unwrap();
        assert!(!is_chrome_enabled_with(
            Platform::MacOs,
            dir.path(),
            None,
            None,
            None,
            &cfg,
        ));

        // Corrupted .claude.json also counts as off
        std::fs::write(&cfg, "{corrupt").unwrap();
        assert!(!is_chrome_enabled_with(
            Platform::MacOs,
            dir.path(),
            None,
            None,
            None,
            &cfg,
        ));

        // Explicit true re-enables
        std::fs::write(&cfg, r#"{"claudeInChromeDefaultEnabled":true}"#).unwrap();
        assert!(is_chrome_enabled_with(
            Platform::MacOs,
            dir.path(),
            None,
            None,
            None,
            &cfg,
        ));
    }
}
