//! Environment sanitization for child processes spawned by the desktop shell.

use std::ffi::{OsStr, OsString};
use std::process::Command;

const ACCOUNT_PREFIXES: &[&str] = &["ORBYN_ACCOUNT_", "ORBYN_DEVICE_", "ORBYN_KEYSTORE_"];

const ACCOUNT_NAMES: &[&str] = &[
    "ORBYN_VAULT_KEY",
    "ORBYN_SESSION_TOKEN",
    "ORBYN_SERVICE_TOKEN",
    "ORBYN_PASSWORD",
    "ORBYN_AUTH_SETUP",
];

const ENGINE_MARKER_NAMES: &[&str] = &[
    "CLAUDECODE",
    "USE_LOCAL_OAUTH",
    "USE_STAGING_OAUTH",
    "CODEX_SANDBOX",
    "CODEX_SANDBOX_NETWORK_DISABLED",
    "CODEX_THREAD_ID",
    "APPDIR",
    "APPIMAGE",
    "ARGV0",
    "OWD",
    "PYTHONHOME",
    "GDK_PIXBUF_MODULE_FILE",
];

/// Filters `vars` down to the minimal OS and locale variables a system tool needs.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn safe_tool_vars(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    const SAFE_TOOL_VARS: &[&str] = &[
        "HOME",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "PATH",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "__CF_USER_TEXT_ENCODING",
    ];
    vars.into_iter()
        .filter(|(name, _)| {
            name.to_str()
                .is_some_and(|key| SAFE_TOOL_VARS.contains(&key))
        })
        .collect()
}

/// Clears ambient environment variables and preserves only minimal OS/locale variables for tools.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn for_tool(command: &mut Command) {
    command.env_clear();
    for (name, value) in safe_tool_vars(std::env::vars_os()) {
        command.env(name, value);
    }
}

fn is_reserved_account_name(upper: &str, allow_dev_account: bool) -> bool {
    if allow_dev_account && upper == "ORBYN_ACCOUNT_DEV" {
        return false;
    }
    ACCOUNT_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
        || ACCOUNT_NAMES.contains(&upper)
}

fn should_remove_engine_var(name: &OsStr, allow_dev_account: bool) -> bool {
    let spelled = name.to_string_lossy();
    let upper = spelled.to_ascii_uppercase();
    if is_reserved_account_name(&upper, allow_dev_account) {
        return true;
    }
    let compared = if cfg!(windows) {
        upper.as_str()
    } else {
        spelled.as_ref()
    };
    ENGINE_MARKER_NAMES.contains(&compared)
}

fn scrubbed_engine_removals_with(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    allow_dev_account: bool,
) -> Vec<OsString> {
    vars.into_iter()
        .filter_map(|(name, _)| should_remove_engine_var(&name, allow_dev_account).then_some(name))
        .collect()
}

/// Returns the ambient variable names that must be removed before spawning `orbynd`.
pub(crate) fn scrubbed_engine_removals(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<OsString> {
    scrubbed_engine_removals_with(vars, cfg!(debug_assertions))
}

/// Scrubs reserved account secrets, coding-agent session/OAuth markers, and AppImage mount markers
/// before launching `orbynd`, while preserving `PATH`, OS vars, and config `ORBYN_*` variables.
pub(crate) fn for_engine(command: &mut Command) {
    for name in scrubbed_engine_removals(std::env::vars_os()) {
        command.env_remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(names: &[&str]) -> Vec<(OsString, OsString)> {
        names
            .iter()
            .map(|n| (OsString::from(n), OsString::from("v")))
            .collect()
    }

    fn names(list: Vec<OsString>) -> Vec<String> {
        list.into_iter()
            .map(|k| k.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn for_tool_keeps_only_safe_os_and_locale_vars() {
        let allowed = [
            "HOME",
            "USER",
            "LOGNAME",
            "TMPDIR",
            "PATH",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "__CF_USER_TEXT_ENCODING",
        ];
        let mut input = allowed.to_vec();
        input.extend([
            "ORBYN_VAULT_KEY",
            "ORBYN_ACCOUNT_TOKEN",
            "ANTHROPIC_API_KEY",
            "CLAUDECODE",
            "LD_PRELOAD",
            "HOME_EXTRA",
        ]);
        let kept: Vec<_> = safe_tool_vars(pairs(&input))
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(names(kept), allowed);
    }

    #[test]
    fn for_engine_removes_reserved_and_marker_vars_and_preserves_runtime_config() {
        let kept = [
            "PATH",
            "HOME",
            "USER",
            "TMPDIR",
            "ORBYN_DATA_DIR",
            "ORBYN_ENGINE_URL",
            "ORBYN_OFFLINE",
        ];
        let scrubbed = [
            "ORBYN_ACCOUNT_SECRET",
            "orbyn_account_token",
            "Orbyn_Device_Key",
            "ORBYN_KEYSTORE_PASS",
            "orbyn_vault_key",
            "ORBYN_SESSION_TOKEN",
            "ORBYN_SERVICE_TOKEN",
            "ORBYN_PASSWORD",
            "ORBYN_AUTH_SETUP",
            "CLAUDECODE",
            "USE_LOCAL_OAUTH",
            "USE_STAGING_OAUTH",
            "CODEX_SANDBOX",
            "CODEX_SANDBOX_NETWORK_DISABLED",
            "CODEX_THREAD_ID",
            "APPDIR",
            "APPIMAGE",
            "ARGV0",
            "OWD",
            "PYTHONHOME",
            "GDK_PIXBUF_MODULE_FILE",
        ];
        let input: Vec<&str> = kept.iter().chain(&scrubbed).copied().collect();
        assert_eq!(names(scrubbed_engine_removals(pairs(&input))), scrubbed);
    }

    #[test]
    fn orbyn_account_dev_is_allowed_only_in_debug_mode() {
        let input = pairs(&[
            "ORBYN_ACCOUNT_DEV",
            "ORBYN_ACCOUNT_KEY",
            "ORBYN_ACCOUNT_DEV_EXTRA",
        ]);
        assert_eq!(
            names(scrubbed_engine_removals_with(input.clone(), true)),
            ["ORBYN_ACCOUNT_KEY", "ORBYN_ACCOUNT_DEV_EXTRA"]
        );
        assert_eq!(
            names(scrubbed_engine_removals_with(input.clone(), false)),
            [
                "ORBYN_ACCOUNT_DEV",
                "ORBYN_ACCOUNT_KEY",
                "ORBYN_ACCOUNT_DEV_EXTRA"
            ]
        );
        let expected: &[&str] = if cfg!(debug_assertions) {
            &["ORBYN_ACCOUNT_KEY", "ORBYN_ACCOUNT_DEV_EXTRA"]
        } else {
            &[
                "ORBYN_ACCOUNT_DEV",
                "ORBYN_ACCOUNT_KEY",
                "ORBYN_ACCOUNT_DEV_EXTRA",
            ]
        };
        assert_eq!(names(scrubbed_engine_removals(input)), expected);
    }
}
