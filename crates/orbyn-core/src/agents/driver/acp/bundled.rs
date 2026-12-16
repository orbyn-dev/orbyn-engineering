//! The bundled-runtime half of the ACP driver: DeepSeek is the one engine Orbyn
//! ships itself, so its launch, probe and start-failure label come from the verified
//! staged runtime and never from PATH or the engine's configured target.

use orbyn_contracts::AuthState;

use super::{AcpDriver, EngineProbe, known_sign_in, resolve_agent};
use crate::agents::deepseek::runtime::Bundled;
use crate::error::{CoreError, Result};
use crate::host::process::ResolvedCommand;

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

    /// The bundled runtime's probe: entry path and pinned version, or the first repair step.
    pub(super) fn bundled_probe(&self) -> Option<EngineProbe> {
        let (path, version, problem) = match self.bundled.as_ref()? {
            Bundled::Ready(launch) => (
                Some(launch.entry.clone()),
                Some(launch.version.clone()),
                None,
            ),
            Bundled::Unavailable { problem } => (None, None, Some(problem.clone())),
        };
        Some(EngineProbe {
            path,
            version,
            auth: Some(AuthState::NotApplicable),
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
