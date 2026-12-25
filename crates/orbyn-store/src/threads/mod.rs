//! Threads, lifecycle, checkpoints, file changes, transcript import, search, and repos.

pub(crate) mod changes;
pub(crate) mod checkpoints;
pub(crate) mod core;
pub(crate) mod create;
pub(crate) mod events;
pub(crate) mod import;
pub(crate) mod lifecycle;
mod lists;
pub(crate) mod native_sessions;
pub(crate) mod open_calls;
pub mod repos;
pub mod search;
#[cfg(test)]
mod tests;

pub(crate) use lifecycle::{
    apply_selection, audit, clear_limit, has_active_run, notify, validate_settings, wake_early,
};

/// Closed XML tag prefix for internal bounded Case-4 Chief comms nudges.
pub const CHIEF_NUDGE_TAG_PREFIX: &str = "<crew-chief-nudge";

/// True when a stored user prompt is an internal Chief empty-turn nudge that must stay out of
/// message search, transcript export, worker history capture, and session handoffs.
pub fn is_internal_chief_nudge_text(role: &str, text: &str) -> bool {
    role.eq_ignore_ascii_case("user") && text.trim_start().starts_with(CHIEF_NUDGE_TAG_PREFIX)
}
