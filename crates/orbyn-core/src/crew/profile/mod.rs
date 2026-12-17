//! Region A — Project Crew Profile (`ProjectCrewStore` + `SetupProber`).
//!
//! Enforces explicit Region A transitions (`Unconfigured -> Probing -> Proposed -> Ready -> Stale`,
//! `Stale -> Probing`, `Ready -> Probing`), `StrictDepthOne` (`max_depth == 1`), and
//! `NoSilentModelSwap` (stale/unavailable providers transition `Ready -> Stale` with explicit
//! `stale_reasons` and never silently substitute another provider/model).

mod models;
mod prober;
pub(crate) mod protocol_selection;
mod readiness;
mod reviewer;
pub mod selection;
mod selection_service;
mod store;
mod validation;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use models::bot_effort_wire;
pub(crate) use models::{ResolvedBotModel, custom_models_for_engine, resolve_bot_model};
#[cfg(test)]
use models::{bot_effort_from_wire, resolve_proposed_bot_effort};
pub use prober::SetupProber;
pub(in crate::crew) use readiness::goal_roster_readiness;
pub use reviewer::{ReviewerSetupError, resolve_reviewer_bot};
pub use selection::{legacy_label, migrate_legacy_selection};
pub use store::ProjectCrewStore;
pub use validation::validate_profile_transition;
