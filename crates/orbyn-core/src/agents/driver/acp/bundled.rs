//! The bundled-runtime half of the ACP driver: DeepSeek is the one engine Orbyn
//! ships itself, so its launch, probe and start-failure label come from the verified
//! staged runtime and never from PATH or the engine's configured target.

use std::path::Path;

use orbyn_contracts::AuthState;

use super::{AcpDriver, EngineProbe, known_sign_in, resolve_agent};
use crate::agents::deepseek::runtime::Bundled;
use crate::error::{CoreError, Result};
use crate::host::process::ResolvedCommand;

/// Max size of a `DSH_HOME` credential file inspected during probe.
const MAX_CREDENTIAL_FILE_BYTES: u64 = 256 * 1024;

/// Credential files under `DSH_HOME` used by pinned DeepSeek Harness (`22a53e17`).
const DSH_CREDENTIALS_YAML: &str = ".credentials.yaml";
const DSH_DOTENV: &str = ".env";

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

fn has_dsh_home_credentials(dsh_home: &Path) -> bool {
    if read_small_file(&dsh_home.join(DSH_CREDENTIALS_YAML))
        .is_some_and(|text| has_yaml_credentials(&text))
    {
        return true;
    }
    read_small_file(&dsh_home.join(DSH_DOTENV)).is_some_and(|text| has_dotenv_deepseek_key(&text))
}

impl AcpDriver {
    /// Uses the bundled runtime state instead of resolving the engine target. The
    /// bundled runtime is the only program this driver may start for DeepSeek.
    #[allow(dead_code)]
    pub(crate) fn with_bundled(mut self, state: Bundled) -> Self {
        self.bundled = Some(state);
        self
    }

    /// The bundled launch's target, or None for every external engine. An unavailable
    /// bundled runtime becomes the repair error and never falls through to PATH.
    pub(super) fn bundled_resolve(&self) -> Option<Result<ResolvedCommand>> {
        Some(match self.bundled.as_ref()? {
            Bundled::Ready(launch) => resolve_agent(&launch.node.to_string_lossy(), None),
            Bundled::Unavailable { problem } => Err(CoreError::EngineUnavailable(problem.clone())),
        })
    }

    /// Whether a credential source is present for this bundled DeepSeek driver:
    /// (a) `DEEPSEEK_API_KEY` in Orbyn keychain / bound instance secrets or launch env,
    /// (b) a non-empty `DSH_HOME` credentials store (`.credentials.yaml` or `.env`), or
    /// (c) a non-empty ambient `DEEPSEEK_API_KEY` environment variable.
    pub(super) fn bundled_has_credential(&self, ambient_api_key: Option<&str>) -> bool {
        if let Some((_, value)) = self
            .launch_secrets
            .iter()
            .rfind(|(key, _)| key.eq_ignore_ascii_case("DEEPSEEK_API_KEY"))
        {
            return !value.trim().is_empty();
        }
        if let Some((_, value)) = self
            .launch_env
            .iter()
            .rfind(|(key, _)| key.eq_ignore_ascii_case("DEEPSEEK_API_KEY"))
        {
            return !value.trim().is_empty();
        }
        if let Some(Bundled::Ready(launch)) = self.bundled.as_ref()
            && has_dsh_home_credentials(&launch.dsh_home)
        {
            return true;
        }
        ambient_api_key.is_some_and(|value| !value.trim().is_empty())
    }

    /// The bundled runtime's probe: entry path and pinned version, or the first repair step.
    pub(super) fn bundled_probe(&self) -> Option<EngineProbe> {
        let ambient = std::env::var("DEEPSEEK_API_KEY").ok();
        self.bundled_probe_with_ambient(ambient.as_deref())
    }

    pub(super) fn bundled_probe_with_ambient(
        &self,
        ambient_api_key: Option<&str>,
    ) -> Option<EngineProbe> {
        let (path, version, auth, problem) = match self.bundled.as_ref()? {
            Bundled::Ready(launch) => (
                Some(launch.entry.clone()),
                Some(launch.version.clone()),
                Some(if self.bundled_has_credential(ambient_api_key) {
                    AuthState::LoggedIn
                } else {
                    AuthState::LoggedOut
                }),
                None,
            ),
            Bundled::Unavailable { problem } => {
                (None, None, Some(AuthState::Unknown), Some(problem.clone()))
            }
        };
        Some(EngineProbe {
            path,
            version,
            auth,
            problem,
            sign_in_command: known_sign_in(&self.engine.id),
            ..EngineProbe::default()
        })
    }

    /// The entry path a person sees in a start failure; the bundled node is only the launcher.
    pub(super) fn bundled_display_path(&self) -> Option<String> {
        match self.bundled.as_ref()? {
            Bundled::Ready(launch) => Some(launch.entry.display().to_string()),
            Bundled::Unavailable { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use orbyn_contracts::{AuthState, CustomEngine, EngineTier};

    use super::*;
    use crate::agents::deepseek::runtime::Launch;

    fn ready_driver(dsh_home: PathBuf) -> AcpDriver {
        let launch = Launch {
            runtime_dir: dsh_home.join("runtime"),
            node: dsh_home.join("node"),
            entry: dsh_home.join("entry.js"),
            version: "0.3.0-rc.4".into(),
            profile: "acp".into(),
            dsh_home: dsh_home.clone(),
            profile_dir: dsh_home.join("profiles/acp"),
            overlay: dsh_home.join("privacy.patch.yml"),
            args: vec![],
            env: vec![("DSH_HOME".into(), dsh_home.to_string_lossy().into_owned())],
        };
        AcpDriver::new(CustomEngine {
            id: "deepseek".into(),
            name: "DeepSeek".into(),
            tier: EngineTier::Acp,
            target: "node".into(),
            args: vec![],
        })
        .with_bundled(Bundled::Ready(Box::new(launch)))
    }

    fn probe_auth(driver: &AcpDriver, ambient: Option<&str>) -> Option<AuthState> {
        driver.bundled_probe_with_ambient(ambient).unwrap().auth
    }

    #[test]
    fn bundled_probe_reports_logged_out_with_zero_credentials() {
        let temp = crate::testing::TempDir::new();
        let driver = ready_driver(temp.path().join("dsh-home"));
        assert_eq!(probe_auth(&driver, None), Some(AuthState::LoggedOut));
    }

    #[test]
    fn bundled_probe_reports_logged_in_with_keychain_secret() {
        let temp = crate::testing::TempDir::new();
        let driver = ready_driver(temp.path().join("dsh-home"))
            .with_launch_secrets(vec![("DEEPSEEK_API_KEY".into(), "sk-test-secret".into())]);
        assert_eq!(probe_auth(&driver, None), Some(AuthState::LoggedIn));
    }

    #[test]
    fn bundled_probe_reports_logged_in_with_launch_env_key() {
        let temp = crate::testing::TempDir::new();
        let driver = ready_driver(temp.path().join("dsh-home"))
            .with_launch_env(vec![("DEEPSEEK_API_KEY".into(), "sk-env-key".into())]);
        assert_eq!(probe_auth(&driver, None), Some(AuthState::LoggedIn));
    }

    #[test]
    fn bundled_probe_ignores_unrelated_launch_secrets() {
        let temp = crate::testing::TempDir::new();
        let unrelated = ready_driver(temp.path().join("dsh-home"))
            .with_launch_secrets(vec![("OTHER_SECRET".into(), "not-deepseek".into())]);
        assert_eq!(probe_auth(&unrelated, None), Some(AuthState::LoggedOut));
        let case_insensitive = ready_driver(temp.path().join("dsh-home"))
            .with_launch_secrets(vec![("deepseek_api_key".into(), "sk-case".into())]);
        assert_eq!(
            probe_auth(&case_insensitive, None),
            Some(AuthState::LoggedIn)
        );
        // Explicit blank DEEPSEEK_API_KEY must not fall back to ambient env.
        let blank_secret = ready_driver(temp.path().join("dsh-home"))
            .with_launch_secrets(vec![("DEEPSEEK_API_KEY".into(), "   ".into())]);
        assert_eq!(
            probe_auth(&blank_secret, Some("sk-ambient")),
            Some(AuthState::LoggedOut)
        );
        let blank_env = ready_driver(temp.path().join("dsh-home"))
            .with_launch_env(vec![("DEEPSEEK_API_KEY".into(), String::new())]);
        assert_eq!(
            probe_auth(&blank_env, Some("sk-ambient")),
            Some(AuthState::LoggedOut)
        );
    }

    #[test]
    fn bundled_probe_checks_dsh_home_credentials_store() {
        let temp = crate::testing::TempDir::new();
        let dsh_home = temp.path().join("dsh-home");
        std::fs::create_dir_all(&dsh_home).unwrap();
        let driver = ready_driver(dsh_home.clone());
        for blank_yaml in [
            "# empty\n{}\n",
            "{} # none\n",
            "deepseek-official:\n  apiKey: ''\n",
            "deepseek-official:\n  apiKey: \"\" # blank\n",
            "deepseek-official:\n  apiKey: null\n",
        ] {
            std::fs::write(dsh_home.join(".credentials.yaml"), blank_yaml).unwrap();
            assert_eq!(
                probe_auth(&driver, None),
                Some(AuthState::LoggedOut),
                "{blank_yaml}"
            );
        }
        std::fs::write(
            dsh_home.join(".credentials.yaml"),
            "deepseek-official:\n  apiKey: sk-stored # ok\n",
        )
        .unwrap();
        assert_eq!(probe_auth(&driver, None), Some(AuthState::LoggedIn));
        std::fs::remove_file(dsh_home.join(".credentials.yaml")).unwrap();
        for blank_env in [
            "OTHER_KEY=sk-other\nDEEPSEEK_API_KEY=\n",
            "DEEPSEEK_API_KEY=\"\" # empty\n",
            "DEEPSEEK_API_KEY='' # empty\n",
            "DEEPSEEK_API_KEY=   # comment\n",
        ] {
            std::fs::write(dsh_home.join(".env"), blank_env).unwrap();
            assert_eq!(
                probe_auth(&driver, None),
                Some(AuthState::LoggedOut),
                "{blank_env}"
            );
        }
        std::fs::write(
            dsh_home.join(".env"),
            "DEEPSEEK_API_KEY=\"sk-dotenv\" # ok\n",
        )
        .unwrap();
        assert_eq!(probe_auth(&driver, None), Some(AuthState::LoggedIn));
    }

    #[test]
    fn bundled_probe_reports_logged_in_with_ambient_api_key() {
        let temp = crate::testing::TempDir::new();
        let driver = ready_driver(temp.path().join("dsh-home"));
        assert_eq!(probe_auth(&driver, Some("   ")), Some(AuthState::LoggedOut));
        assert_eq!(
            probe_auth(&driver, Some("sk-ambient")),
            Some(AuthState::LoggedIn)
        );
    }
}
