//! Derived status of delegated Crew work for a conversation: honest completion state and exact
//! counts, independent of the conversation's own run state and never inferred from model text.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// Bounded delegated-work status for one conversation, derived only from stored session data:
/// workers, goal board/channel tasks, background jobs and queued direct messages.
///
/// `state` is `complete` only when delegated work exists and every task is verified complete
/// (a completed goal task needs `verified`/`not_required` evidence; a non-goal task must be
/// `passed`) and every worker is settled, with no open, awaiting-verification, blocked, ready,
/// running-job or queued-direct-message work. A checklist alone is never enough. `none` means no
/// non-cancelled delegated work, `unknown` means the data cannot be trusted or is incomplete, and
/// `work_remaining` covers every other case.
pub struct SessionDelegatedWork {
    /// `complete`, `work_remaining`, `none` or `unknown`.
    pub state: String,
    /// Why the state is `unknown`: `untrusted_project`, `scratch_thread` or `data_incomplete`.
    /// Absent for every other state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    /// When this status was derived (RFC 3339).
    pub at: String,
    /// Workers currently running (executing, acquiring or compacting channel bots and running
    /// goal attempts).
    pub running_workers: u32,
    /// Workers queued, paused, failed, interrupted or waiting on a person (not running, not
    /// settled). They are open delegated work even when no shared task row names them.
    pub waiting_workers: u32,
    /// Delegated tasks not completed and not cancelled: goal shared tasks in `in_progress`,
    /// `needs_person`, `blocked` or `pending`, plus non-goal channel tasks not `passed` or
    /// `cancelled`. Includes `blocked_tasks` and `ready_tasks`.
    pub open_tasks: u32,
    /// Tasks whose work finished but whose verification is missing, pending, failed, stale or
    /// unknown (completed goal tasks not `verified`/`not_required`, and non-goal tasks
    /// `verifying`). Never counted as complete; disjoint from `open_tasks`.
    pub awaiting_verification: u32,
    /// Goal shared tasks blocked by an unfinished dependency (a subset of `open_tasks`).
    pub blocked_tasks: u32,
    /// Goal shared tasks ready and unclaimed: no live attempt and no unfinished dependency (a
    /// subset of `open_tasks`).
    pub ready_tasks: u32,
    /// Background jobs whose latest state is `running`.
    pub running_jobs: u32,
    /// Direct bot messages still queued or accepted for this conversation (waiting delivery).
    pub queued_direct_messages: u32,
}
}
