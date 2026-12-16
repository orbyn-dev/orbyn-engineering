//! Thread-scoped session view: environment, workers, shared tasks, background jobs and
//! monitoring notices for one parent conversation. All fields are derived from stored state;
//! reading the view launches nothing and writes nothing.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::crew::profile::CrewBotRole;

wire! {
/// One thread-scoped session view. Sections are independent lists; counts are never summed across
/// them. Absent sections are empty.
pub struct ThreadSessionView {
    pub thread_id: String,
    pub project_id: String,
    pub generated_at: String,
    pub environment: SessionEnvironment,
    pub workers: Vec<SessionWorker>,
    pub shared_tasks: Vec<SessionTask>,
    pub background_jobs: Vec<SessionJob>,
    pub notices: Vec<SessionNotice>,
}
}

wire! {
/// The checkout and project facts the panel shows beside the work.
pub struct SessionEnvironment {
    pub project_name: String,
    pub trusted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub baseline_head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub goal_state: Option<String>,
}
}

wire! {
/// One worker under this thread: a delegated bot session or a goal attempt.
pub struct SessionWorker {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub worker_thread_id: Option<String>,
    /// The attempt/task id that owns this worker's current or latest work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub task_id: Option<String>,
    pub bot_id: String,
    pub bot_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub role: Option<CrewBotRole>,
    /// `attention` | `running` | `waiting` | `settled` — attention first, then running, waiting, settled.
    pub group: String,
    pub status_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub last_activity_at: Option<String>,
    pub queue_depth: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub context_percent: Option<u8>,
    /// The worker session's cumulative tokens, never one attempt's cost or the parent's total.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub cumulative_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub mode: Option<String>,
    /// `channel` | `goal`.
    pub source: String,
}
}

wire! {
/// One row of the shared team task board (the goal's durable steps).
pub struct SessionTask {
    pub id: String,
    pub title: String,
    pub kind: String,
    /// `completed` | `in_progress` | `blocked` | `pending`.
    pub state: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Prerequisites that have not passed yet; empty when none block the step.
    #[serde(default)]
    pub blocked_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub owner_bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub owner_bot_name: Option<String>,
    /// `verified` | `pending` | `stale` | `failed` | `unknown` | `not_required`.
    pub verification: String,
    #[serde(default)]
    pub attempts: Vec<SessionAttempt>,
}
}

wire! {
/// One recorded attempt of a shared step. Attempts are history, including superseded and failed ones.
pub struct SessionAttempt {
    pub task_id: String,
    pub bot_id: String,
    pub bot_name: String,
    pub state: String,
    /// The worker that executed it, when a run is linked to the task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub worker_thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub ended_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub evidence: Option<String>,
    pub superseded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub writer_head: Option<String>,
}
}

wire! {
/// One background job reported on this thread or one of its worker threads.
pub struct SessionJob {
    pub task_id: String,
    /// `shell` | `agent` | `workflow`.
    pub kind: String,
    pub title: String,
    /// `running` | `finished` | `failed` | `stopped`.
    pub state: String,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub ended_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub elapsed_secs: Option<u64>,
    pub stoppable: bool,
    /// The worker thread that reported the job. Absent for jobs reported on the selected thread;
    /// jobs are never attached to a worker by matching their text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub worker_thread_id: Option<String>,
}
}

wire! {
/// One monitoring notice for this thread, coalesced by goal/task/attempt and reason.
pub struct SessionNotice {
    /// `repeat_calls` | `stuck_quiet` | `possible_stall` | `verification_pending` |
    /// `verification_unknown` | `write_overlap` | `redistributable_work` | `worker_plan_lost`.
    pub code: String,
    /// `neutral` | `warning` | `error`.
    pub tone: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub attempt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub worker_thread_id: Option<String>,
}
}
