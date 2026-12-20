//! Pure, acyclic first-party model turn loop behind `orbyn-core`'s `EngineDriver`.

pub mod event;
pub mod loop_runner;
pub mod model;
pub mod provider;
pub mod scripted;
pub mod tools;

pub use event::{HarnessError, HarnessEvent, TurnInput, TurnLimits, TurnOutcome};
pub use loop_runner::{run_turn, run_turn_with_host};
pub use model::{ModelChunk, ModelTransport};
pub use provider::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, ProviderProfile, ProviderProtocol,
    ProviderValidationError, VerificationState, is_loopback_route, normalize_and_validate_route,
    validate_redirect_target,
};
pub use scripted::{ScriptStep, ScriptedModel};
pub use tools::{HostPort, NoToolsHost, ToolOutcome, ToolProposal, ToolResult};

#[cfg(test)]
mod provider_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tool_tests;
