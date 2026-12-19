//! Passive DeepSeek auth probe for external `dsh` runs.
//!
//! Checks launch secrets/environment, the resolved `DSH_HOME` credentials store and the
//! ambient `DEEPSEEK_API_KEY` without starting the CLI.

use super::*;

impl AcpDriver {
    /// Reads the process environment and probes for any DeepSeek credential source.
    pub(super) fn deepseek_probe(&self) -> EngineProbe {
        self.deepseek_probe_with(
            std::env::var("DEEPSEEK_API_KEY").ok().as_deref(),
            std::env::var_os("DSH_HOME").as_deref(),
            crate::util::home_dir().as_deref(),
        )
    }

    /// Testable probe with injected ambient key, ambient `DSH_HOME` and home folder.
    pub(super) fn deepseek_probe_with(
        &self,
        ambient_api_key: Option<&str>,
        ambient_dsh_home: Option<&std::ffi::OsStr>,
        home_dir: Option<&std::path::Path>,
    ) -> EngineProbe {
        let auth = crate::agents::deepseek::auth::probe_state_with(
            &self.launch_secrets,
            &self.launch_env,
            ambient_api_key,
            ambient_dsh_home,
            home_dir,
        );
        EngineProbe {
            path: resolve_agent(&self.engine.target, self.known)
                .ok()
                .map(|command| command.path),
            auth: Some(auth),
            sign_in_command: known_sign_in(&self.engine.id),
            ..EngineProbe::default()
        }
    }
}
