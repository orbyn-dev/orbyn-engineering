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

/// Candidate credential files under `DSH_HOME` that indicate a stored DeepSeek Harness credential.
const DSH_CREDENTIAL_FILES: &[&str] = &[
    "credentials.json",
    "auth.json",
    "profiles/acp/credentials.json",
    "profiles/acp/auth.json",
];

fn has_dsh_home_credentials(dsh_home: &Path) -> bool {
    for rel in DSH_CREDENTIAL_FILES {
        let path = dsh_home.join(rel);
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_CREDENTIAL_FILE_BYTES {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
            let non_empty = match value {
                serde_json::Value::Object(map) => !map.is_empty(),
                serde_json::Value::Array(arr) => !arr.is_empty(),
                serde_json::Value::String(s) => !s.trim().is_empty(),
                serde_json::Value::Null => false,
                serde_json::Value::Bool(b) => b,
                serde_json::Value::Number(_) => true,
            };
            if non_empty {
                return true;
            }
        } else {
            return true;
        }
    }
    false
}

impl AcpDriver {
    /// Uses the bundled runtime state instead of resolving the engine target. The
    /// bundled runtime is the only program this driver may start for DeepSeek.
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
    /// (a) Orbyn keychain / bound instance secret or `DEEPSEEK_API_KEY` in launch env,
    /// (b) a non-empty `DSH_HOME` credentials store, or
    /// (c) a non-empty ambient `DEEPSEEK_API_KEY` environment variable.
    pub(super) fn bundled_has_credential(&self, ambient_api_key: Option<&str>) -> bool {
        if self
            .launch_secrets
            .iter()
            .any(|(_, value)| !value.trim().is_empty())
        {
            return true;
        }
        if self
            .launch_env
            .iter()
            .any(|(key, value)| key == "DEEPSEEK_API_KEY" && !value.trim().is_empty())
        {
            return true;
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

    #[test]
    fn bundled_probe_reports_logged_out_with_zero_credentials() {
        let temp = crate::testing::TempDir::new();
        let driver = ready_driver(temp.path().join("dsh-home"));
        let probe = driver.bundled_probe_with_ambient(None).unwrap();
        assert_eq!(probe.auth, Some(AuthState::LoggedOut));
    }

    #[test]
    fn bundled_probe_reports_logged_in_with_keychain_secret() {
        let temp = crate::testing::TempDir::new();
        let driver = ready_driver(temp.path().join("dsh-home"))
            .with_launch_secrets(vec![("DEEPSEEK_API_KEY".into(), "sk-test-secret".into())]);
        let probe = driver.bundled_probe_with_ambient(None).unwrap();
        assert_eq!(probe.auth, Some(AuthState::LoggedIn));
    }

    #[test]
    fn bundled_probe_reports_logged_in_with_launch_env_key() {
        let temp = crate::testing::TempDir::new();
        let driver = ready_driver(temp.path().join("dsh-home"))
            .with_launch_env(vec![("DEEPSEEK_API_KEY".into(), "sk-env-key".into())]);
        let probe = driver.bundled_probe_with_ambient(None).unwrap();
        assert_eq!(probe.auth, Some(AuthState::LoggedIn));
    }

    #[test]
    fn bundled_probe_checks_dsh_home_credentials_store() {
        let temp = crate::testing::TempDir::new();
        let dsh_home = temp.path().join("dsh-home");
        std::fs::create_dir_all(&dsh_home).unwrap();
        // Empty JSON object is not a valid credential.
        std::fs::write(dsh_home.join("credentials.json"), "{}").unwrap();
        let driver = ready_driver(dsh_home.clone());
        assert_eq!(
            driver.bundled_probe_with_ambient(None).unwrap().auth,
            Some(AuthState::LoggedOut)
        );
        // Populated credentials file counts as logged in.
        std::fs::write(
            dsh_home.join("credentials.json"),
            r#"{"deepseek-official":{"apiKey":"sk-stored"}}"#,
        )
        .unwrap();
        assert_eq!(
            driver.bundled_probe_with_ambient(None).unwrap().auth,
            Some(AuthState::LoggedIn)
        );
    }

    #[test]
    fn bundled_probe_reports_logged_in_with_ambient_api_key() {
        let temp = crate::testing::TempDir::new();
        let driver = ready_driver(temp.path().join("dsh-home"));
        assert_eq!(
            driver.bundled_probe_with_ambient(Some("   ")).unwrap().auth,
            Some(AuthState::LoggedOut)
        );
        assert_eq!(
            driver
                .bundled_probe_with_ambient(Some("sk-ambient"))
                .unwrap()
                .auth,
            Some(AuthState::LoggedIn)
        );
    }
}
