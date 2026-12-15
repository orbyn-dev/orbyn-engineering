//! Configuration and launch environment for the opt-in GPUI desktop host.

use std::fmt;
use std::path::PathBuf;

use orbyn_contracts::{IdeDockState, IdeMode};

use crate::themes::OrbynTheme;

/// Environment variable that opts `orbynd` into IDE mode coordination.
pub const ORBYN_IDE_MODE_ENV: &str = "ORBYN_IDE_MODE";
/// Environment variable naming the desktop IDE host shell.
pub const ORBYN_IDE_HOST_ENV: &str = "ORBYN_IDE_HOST";
/// Canonical host identifier reported to `orbynd` for the GPUI / RSCode host.
pub const ORBYN_IDE_HOST_VALUE: &str = "rscode-gpui";

/// Runtime configuration for the opt-in GPUI desktop host shell.
#[derive(Clone, PartialEq, Eq)]
pub struct GpuiHostConfig {
    pub orbynd_url: String,
    pub orbynd_token: String,
    /// Launch-scoped person key kept strictly in process memory and never exported to env vars.
    pub person_key: Option<String>,
    pub initial_mode: IdeMode,
    pub initial_dock: IdeDockState,
    pub theme: OrbynTheme,
    pub rscode_app_root: Option<PathBuf>,
    pub remember_mode: bool,
}

impl GpuiHostConfig {
    /// Environment variables passed when spawning `orbynd` under the GPUI host.
    ///
    /// Never includes `person_key` or bearer tokens.
    pub const fn orbynd_launch_env(&self) -> [(&'static str, &'static str); 2] {
        orbynd_launch_env()
    }
}

/// Environment variables passed when launching `orbynd` with IDE mode enabled.
///
/// Strictly limited to host capability flags; `person_key` is never placed in env vars.
pub const fn orbynd_launch_env() -> [(&'static str, &'static str); 2] {
    [
        (ORBYN_IDE_MODE_ENV, "1"),
        (ORBYN_IDE_HOST_ENV, ORBYN_IDE_HOST_VALUE),
    ]
}

impl fmt::Debug for GpuiHostConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuiHostConfig")
            .field("orbynd_url", &self.orbynd_url)
            .field("orbynd_token", &"<redacted>")
            .field(
                "person_key",
                &self.person_key.as_ref().map(|_| "<redacted>"),
            )
            .field("initial_mode", &self.initial_mode)
            .field("initial_dock", &self.initial_dock)
            .field("theme", &self.theme)
            .field("rscode_app_root", &self.rscode_app_root)
            .field("remember_mode", &self.remember_mode)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_env_sets_ide_flags_without_person_key() {
        let cfg = GpuiHostConfig {
            orbynd_url: "http://127.0.0.1:4242".to_string(),
            orbynd_token: "secret-token".to_string(),
            person_key: Some("secret-person-key".to_string()),
            initial_mode: IdeMode::Ade,
            initial_dock: IdeDockState::Docked,
            theme: OrbynTheme::Dark,
            rscode_app_root: None,
            remember_mode: true,
        };

        let env = cfg.orbynd_launch_env();
        assert_eq!(
            env,
            [("ORBYN_IDE_MODE", "1"), ("ORBYN_IDE_HOST", "rscode-gpui"),]
        );

        for (key, value) in env {
            assert!(!key.to_ascii_lowercase().contains("person"));
            assert_ne!(value, "secret-person-key");
            assert_ne!(value, "secret-token");
        }
    }

    #[test]
    fn debug_redacts_token_and_person_key() {
        let cfg = GpuiHostConfig {
            orbynd_url: "http://127.0.0.1:4242".to_string(),
            orbynd_token: "super-secret-token".to_string(),
            person_key: Some("super-secret-person-key".to_string()),
            initial_mode: IdeMode::Ide,
            initial_dock: IdeDockState::Hidden,
            theme: OrbynTheme::Dim,
            rscode_app_root: Some(PathBuf::from("/tmp/rscode")),
            remember_mode: false,
        };

        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("super-secret-token"));
        assert!(!rendered.contains("super-secret-person-key"));
        assert!(rendered.contains("<redacted>"));
    }
}
