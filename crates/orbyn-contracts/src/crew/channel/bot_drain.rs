//! Bot execution session & FIFO drain queue wire types (Regions C & D).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::crew::profile::BotEffort;

wire_enum! {
/// Region D execution session state for one `(thread_id, bot_id)` pair.
#[derive(Default)]
pub enum BotSessionState {
    #[default]
    Dormant,
    Queued,
    Acquiring,
    Executing,
    Compacting,
    Paused,
    Retired,
}
}

wire_enum! {
/// Region C delegated task lifecycle state.
#[derive(Default)]
pub enum DelegatedTaskState {
    #[default]
    Open,
    Running,
    WaitingApproval,
    Stopped,
    Failed,
    Completed,
}
}

wire! {
/// Who initiated a channel bot task so the runtime can distinguish human `@mention` / drawer
/// replies from Chief-of-Staff `crew_delegate` batches and bounded sub-bot delegations.
#[derive(Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DelegationOrigin {
    #[default]
    Human,
    ChiefOfStaff,
    Bot {
        bot_id: String,
    },
}
}

wire! {
/// One task queued in a `(thread_id, bot_id)` FIFO drain queue.
pub struct BotQueueItem {
    pub task_id: String,
    pub thread_id: String,
    pub project_id: String,
    pub bot_id: String,
    pub prompt: String,
    pub cursor: u64,
    #[serde(default)]
    pub owned_paths: Vec<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub is_writer: bool,
    /// Recursion depth (`0` = Task Lead bot, `1` = bounded sub-worker).
    #[serde(default)]
    pub depth: u8,
    /// Who initiated this queued bot task.
    #[serde(default)]
    pub origin: DelegationOrigin,
    /// Parent run ID that spawned this delegation batch (present for Chief-of-Staff `crew_delegate`).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub batch_run_id: Option<String>,
    /// Provider assigned to this execution (sub-workers inherit parent Crew Bot's provider unless overridden).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub provider: Option<String>,
    /// Model assigned to this execution (sub-workers inherit parent Crew Bot's model unless overridden).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    /// Effort level assigned to this execution (sub-workers inherit parent Crew Bot's effort unless overridden).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub effort: Option<BotEffort>,
    pub enqueued_at: String,
}
}

wire! {
/// Observable snapshot of one `(thread_id, bot_id)` session and its FIFO queue.
pub struct BotDrainSnapshot {
    pub thread_id: String,
    pub project_id: String,
    pub bot_id: String,
    pub state: BotSessionState,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub active_task_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub active_task_state: Option<DelegatedTaskState>,
    pub queue_depth: u32,
    #[serde(default)]
    pub queued_task_ids: Vec<String>,
    #[serde(default)]
    pub owned_paths: Vec<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub worktree_path: Option<String>,
    pub is_writer: bool,
    pub depth: u8,
}
}
