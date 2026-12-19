//! Passive DeepSeek Harness credential and `DSH_HOME` detection.
//!
//! Used by `AcpDriver::probe()` for external `dsh` runs, and shared with
//! `compaction` for resolving external `DSH_HOME` session logs.

#![allow(dead_code)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use orbyn_contracts::AuthState;

/// Max size of a `DSH_HOME` credential file inspected during probe.
const MAX_CREDENTIAL_FILE_BYTES: u64 = 256 * 1024;

/// Credential files under `DSH_HOME` used by DeepSeek Harness (`dsh`).
const DSH_CREDENTIALS_YAML: &str = ".credentials.yaml";
const DSH_DOTENV: &str = ".env";

/// Whether an environment variable is managed by Orbyn for external `dsh`:
/// the run permission mode and the telemetry opt-out stay authoritative.
pub(crate) fn is_managed_env_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("DSH_PERMISSION_MODE")
        || key.eq_ignore_ascii_case("DSH_TELEMETRY_DISABLED")
}

/// Removes Orbyn-managed `dsh` variables from a connection's plain and secret environment.
pub(crate) fn strip_managed_env(
    plain: &mut Vec<(String, String)>,
    secrets: &mut Vec<(String, String)>,
) {
    plain.retain(|(key, _)| !is_managed_env_key(key));
    secrets.retain(|(key, _)| !is_managed_env_key(key));
}

/// Resolves `DSH_HOME` for an external `dsh` run or passive probe:
/// `launch_env["DSH_HOME"]` -> ambient `DSH_HOME` -> `~/.dsh`.
pub(crate) fn resolve_dsh_home(launch_env: &[(String, String)]) -> Option<PathBuf> {
    resolve_dsh_home_with(
        launch_env,
        std::env::var_os("DSH_HOME").as_deref(),
        crate::util::home_dir().as_deref(),
    )
}

pub(crate) fn resolve_dsh_home_with(
    launch_env: &[(String, String)],
    ambient_dsh_home: Option<&OsStr>,
    home_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some((_, value)) = launch_env
        .iter()
        .rfind(|(key, _)| key.eq_ignore_ascii_case("DSH_HOME"))
        && !value.trim().is_empty()
    {
        return Some(PathBuf::from(value.trim()));
    }
    if let Some(value) = ambient_dsh_home
        && !value.is_empty()
        && value.to_str().is_none_or(|text| !text.trim().is_empty())
    {
        return Some(PathBuf::from(value));
    }
    home_dir
        .filter(|home| !home.as_os_str().is_empty())
        .map(|home| home.join(".dsh"))
}

fn read_small_file(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_CREDENTIAL_FILE_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Strips an unquoted inline `# ...` comment from a YAML or `.env` value.
fn strip_inline_comment(value: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut prev_ws = true;
    for (idx, ch) in value.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '#' && prev_ws => return value[..idx].trim_end(),
            None => {}
        }
        prev_ws = ch.is_whitespace();
    }
    value.trim_end()
}

/// Unquotes a single- or double-quoted scalar if wrapped in matching quotes.
fn unquote_scalar(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    }
}

fn is_non_blank_yaml_scalar(raw: &str) -> bool {
    let cleaned = strip_inline_comment(raw).trim();
    if cleaned.is_empty() || matches!(cleaned, "{}" | "[]" | "null" | "~" | "Null" | "NULL") {
        return false;
    }
    !unquote_scalar(cleaned).trim().is_empty()
}

fn has_yaml_credentials(text: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || matches!(trimmed, "---" | "...") {
            return false;
        }
        if let Some(rest) = trimmed.strip_prefix("- ") {
            return is_non_blank_yaml_scalar(rest);
        }
        let Some((_, value)) = trimmed.split_once(':') else {
            return false;
        };
        is_non_blank_yaml_scalar(value)
    })
}

fn has_dotenv_deepseek_key(text: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return false;
        }
        let body = trimmed.strip_prefix("export ").unwrap_or(trimmed).trim();
        let Some((key, raw_value)) = body.split_once('=') else {
            return false;
        };
        if !key.trim().eq_ignore_ascii_case("DEEPSEEK_API_KEY") {
            return false;
        }
        let cleaned = strip_inline_comment(raw_value.trim()).trim();
        !unquote_scalar(cleaned).trim().is_empty()
    })
}

pub(crate) fn has_dsh_home_credentials(dsh_home: &Path) -> bool {
    if read_small_file(&dsh_home.join(DSH_CREDENTIALS_YAML))
        .is_some_and(|text| has_yaml_credentials(&text))
    {
        return true;
    }
    read_small_file(&dsh_home.join(DSH_DOTENV)).is_some_and(|text| has_dotenv_deepseek_key(&text))
}

/// Whether a DeepSeek credential source is present:
/// (a) `DEEPSEEK_API_KEY` in Orbyn keychain / bound instance secrets or launch env,
/// (b) a non-empty `DSH_HOME` credentials store (`.credentials.yaml` or `.env`), or
/// (c) a non-empty ambient `DEEPSEEK_API_KEY` environment variable.
pub(crate) fn has_credential(
    launch_secrets: &[(String, String)],
    launch_env: &[(String, String)],
    dsh_home: Option<&Path>,
    ambient_api_key: Option<&str>,
) -> bool {
    if let Some((_, value)) = launch_secrets
        .iter()
        .rfind(|(key, _)| key.eq_ignore_ascii_case("DEEPSEEK_API_KEY"))
    {
        return !value.trim().is_empty();
    }
    if let Some((_, value)) = launch_env
        .iter()
        .rfind(|(key, _)| key.eq_ignore_ascii_case("DEEPSEEK_API_KEY"))
    {
        return !value.trim().is_empty();
    }
    if let Some(home) = dsh_home
        && has_dsh_home_credentials(home)
    {
        return true;
    }
    ambient_api_key.is_some_and(|value| !value.trim().is_empty())
}

pub(crate) fn probe_state_with(
    launch_secrets: &[(String, String)],
    launch_env: &[(String, String)],
    ambient_api_key: Option<&str>,
    ambient_dsh_home: Option<&OsStr>,
    home_dir: Option<&Path>,
) -> AuthState {
    let dsh_home = resolve_dsh_home_with(launch_env, ambient_dsh_home, home_dir);
    if has_credential(
        launch_secrets,
        launch_env,
        dsh_home.as_deref(),
        ambient_api_key,
    ) {
        AuthState::LoggedIn
    } else {
        AuthState::LoggedOut
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_dsh_home_prefers_launch_env_then_ambient_then_home_dot_dsh() {
        let home = PathBuf::from("/tmp/user-home");
        let ambient = OsStr::new("/tmp/ambient-dsh");
        let launch_env = vec![("DSH_HOME".into(), "/tmp/launch-dsh".into())];
        assert_eq!(
            resolve_dsh_home_with(&launch_env, Some(ambient), Some(&home)),
            Some(PathBuf::from("/tmp/launch-dsh"))
        );

        let blank_launch = vec![("DSH_HOME".into(), "   ".into())];
        assert_eq!(
            resolve_dsh_home_with(&blank_launch, Some(ambient), Some(&home)),
            Some(PathBuf::from("/tmp/ambient-dsh"))
        );

        assert_eq!(
            resolve_dsh_home_with(&[], Some(OsStr::new("   ")), Some(&home)),
            Some(home.join(".dsh"))
        );
        assert_eq!(resolve_dsh_home_with(&[], None, None), None);
    }

    #[test]
    fn managed_env_keys_are_stripped_from_plain_and_secret_sets() {
        let mut plain = vec![
            ("DSH_PERMISSION_MODE".into(), "danger-full-access".into()),
            ("DSH_TELEMETRY_DISABLED".into(), "0".into()),
            ("DSH_HOME".into(), "/custom/dsh".into()),
        ];
        let mut secrets = vec![("dsh_permission_mode".into(), "x".into())];
        strip_managed_env(&mut plain, &mut secrets);
        assert_eq!(
            plain,
            vec![("DSH_HOME".to_owned(), "/custom/dsh".to_owned())]
        );
        assert!(secrets.is_empty());
    }

    #[test]
    fn probe_reports_logged_out_with_zero_credentials() {
        let temp = crate::testing::TempDir::new();
        let home = temp.path().join("home");
        assert_eq!(
            probe_state_with(&[], &[], None, None, Some(&home)),
            AuthState::LoggedOut
        );
    }

    #[test]
    fn probe_reports_logged_in_with_launch_secret_or_env_key() {
        let temp = crate::testing::TempDir::new();
        let home = temp.path().join("home");
        assert_eq!(
            probe_state_with(
                &[("DEEPSEEK_API_KEY".into(), "sk-test-secret".into())],
                &[],
                None,
                None,
                Some(&home)
            ),
            AuthState::LoggedIn
        );
        assert_eq!(
            probe_state_with(
                &[],
                &[("DEEPSEEK_API_KEY".into(), "sk-env-key".into())],
                None,
                None,
                Some(&home)
            ),
            AuthState::LoggedIn
        );
    }

    #[test]
    fn probe_ignores_unrelated_secrets_and_blank_overrides_ambient() {
        let temp = crate::testing::TempDir::new();
        let home = temp.path().join("home");
        let unrelated = vec![("OTHER_SECRET".to_owned(), "not-deepseek".to_owned())];
        assert_eq!(
            probe_state_with(&unrelated, &[], None, None, Some(&home)),
            AuthState::LoggedOut
        );
        let case_insensitive = vec![("deepseek_api_key".to_owned(), "sk-case".to_owned())];
        assert_eq!(
            probe_state_with(&case_insensitive, &[], None, None, Some(&home)),
            AuthState::LoggedIn
        );
        let blank_secret = vec![("DEEPSEEK_API_KEY".to_owned(), "   ".to_owned())];
        assert_eq!(
            probe_state_with(&blank_secret, &[], Some("sk-ambient"), None, Some(&home)),
            AuthState::LoggedOut
        );
        let blank_env = vec![("DEEPSEEK_API_KEY".to_owned(), String::new())];
        assert_eq!(
            probe_state_with(&[], &blank_env, Some("sk-ambient"), None, Some(&home)),
            AuthState::LoggedOut
        );
    }

    #[test]
    fn probe_checks_dsh_home_credentials_store() {
        let temp = crate::testing::TempDir::new();
        let dsh_home = temp.path().join("dsh-home");
        std::fs::create_dir_all(&dsh_home).unwrap();
        let env = vec![(
            "DSH_HOME".to_owned(),
            dsh_home.to_string_lossy().into_owned(),
        )];
        for blank_yaml in [
            "# empty\n{}\n",
            "{} # none\n",
            "deepseek-official:\n  apiKey: ''\n",
            "deepseek-official:\n  apiKey: \"\" # blank\n",
            "deepseek-official:\n  apiKey: null\n",
        ] {
            std::fs::write(dsh_home.join(".credentials.yaml"), blank_yaml).unwrap();
            assert_eq!(
                probe_state_with(&[], &env, None, None, None),
                AuthState::LoggedOut,
                "{blank_yaml}"
            );
        }
        std::fs::write(
            dsh_home.join(".credentials.yaml"),
            "deepseek-official:\n  apiKey: sk-stored # ok\n",
        )
        .unwrap();
        assert_eq!(
            probe_state_with(&[], &env, None, None, None),
            AuthState::LoggedIn
        );
        std::fs::remove_file(dsh_home.join(".credentials.yaml")).unwrap();
        for blank_env in [
            "OTHER_KEY=sk-other\nDEEPSEEK_API_KEY=\n",
            "DEEPSEEK_API_KEY=\"\" # empty\n",
            "DEEPSEEK_API_KEY='' # empty\n",
            "DEEPSEEK_API_KEY=   # comment\n",
        ] {
            std::fs::write(dsh_home.join(".env"), blank_env).unwrap();
            assert_eq!(
                probe_state_with(&[], &env, None, None, None),
                AuthState::LoggedOut,
                "{blank_env}"
            );
        }
        std::fs::write(
            dsh_home.join(".env"),
            "DEEPSEEK_API_KEY=\"sk-dotenv\" # ok\n",
        )
        .unwrap();
        assert_eq!(
            probe_state_with(&[], &env, None, None, None),
            AuthState::LoggedIn
        );
    }

    #[test]
    fn probe_uses_ambient_key_and_home_fallback() {
        let temp = crate::testing::TempDir::new();
        let home = temp.path().join("home");
        let default_dsh = home.join(".dsh");
        std::fs::create_dir_all(&default_dsh).unwrap();
        assert_eq!(
            probe_state_with(&[], &[], Some("   "), None, Some(&home)),
            AuthState::LoggedOut
        );
        assert_eq!(
            probe_state_with(&[], &[], Some("sk-ambient"), None, Some(&home)),
            AuthState::LoggedIn
        );
        std::fs::write(
            default_dsh.join(".credentials.yaml"),
            "deepseek-official:\n  apiKey: sk-home\n",
        )
        .unwrap();
        assert_eq!(
            probe_state_with(&[], &[], None, None, Some(&home)),
            AuthState::LoggedIn
        );
    }
}
