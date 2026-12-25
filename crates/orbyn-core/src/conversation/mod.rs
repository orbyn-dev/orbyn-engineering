//! Runs, threads, composer, questions, checkpoints, file changes, automations and search.

pub mod automations;
pub mod checkpoints;
pub mod composer;
pub mod context;
pub mod delegation;
pub mod file_changes;
pub mod photo_conversion;
pub mod questions;
pub mod renders;
pub mod runs;
pub mod scratch;
pub use crate::store::search;
pub(crate) mod plan_kernel;
mod session_plan;
pub mod threads;
pub mod transcripts;

/// Side chats are independent conversations and never coordinate project workers.
pub(crate) fn is_side_chat(thread: &orbyn_contracts::Thread) -> bool {
    thread
        .lifecycle
        .as_ref()
        .is_some_and(|life| life.relation.as_deref() == Some("side_chat"))
}
