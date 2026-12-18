//! Thread-scoped session view: environment, workers, shared tasks, background jobs and
//! monitoring notices for one parent conversation. All fields are derived from stored state;
//! reading the view launches nothing and writes nothing.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::session_context::SessionContext;
use super::session_context_restore::SessionContextRestore;

mod delegated;
pub use self::delegated::SessionDelegatedWork;
use super::session_monitoring::SessionMonitoringRecord;
use super::session_plan_recovery::SessionPlanRecovery;
use super::session_skill_inventory::SessionSkillInventory;
use super::session_stats::{SessionDurableProgress, SessionStats};
use crate::crew::profile::{CrewBotRole, CrewPolicyRead};

wire! {
/// One thread-scoped session view. Sections are independent lists; counts are never summed across
/// them. Absent sections are empty.
pub struct ThreadSessionView {
    pub thread_id: String,
    pub project_id: String,
    pub generated_at: String,
    pub environment: SessionEnvironment,
    /// The approved goal's plan-level acceptance text, when a goal exists. Steps carry no
    /// per-step acceptance today; `SessionTask::acceptance_checks` lists configured check commands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub goal_acceptance: Option<String>,
    /// Live status of delegated Crew work for this conversation, derived from stored workers,
    /// tasks, background jobs and queued direct messages. Independent of the conversation's own
    /// run state; never inferred from model text. Backend returns it on every session view;
    /// optional in the wire type so older mocks/payloads stay valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub delegated_work: Option<SessionDelegatedWork>,
    /// The selected thread's own latest context-injection record, when it made one. Workers carry
    /// their own attempt's record; the two are never merged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub context: Option<SessionContext>,
    /// Engine question/answer outline rows recorded on the selected thread or its workers, oldest
    /// first. Only recorded question requests count; free-text and secret answers are never shown.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<SessionQuestion>>")]
    pub questions: Vec<SessionQuestion>,
    /// Explicitly selected final files for this parent conversation, oldest selection first (capped).
    /// A selected file is never verified without recorded evidence for its producing attempt and
    /// revision; the read model derives verified/presented/changed/missing/moved from stored facts
    /// plus the workspace file, and writes nothing.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<SessionDeliverable>>")]
    pub deliverables: Vec<SessionDeliverable>,
    pub workers: Vec<SessionWorker>,
    pub shared_tasks: Vec<SessionTask>,
    pub background_jobs: Vec<SessionJob>,
    pub notices: Vec<SessionNotice>,
    /// Chief monitoring notice delivery and clearance records from service-written `crew.monitoring`
    /// events on this thread, oldest first (bounded). Empty for threads that never delivered one;
    /// this is the Chief-visible record of what reached its run context and what later resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub monitoring: Option<Vec<SessionMonitoringRecord>>,
    /// The selected thread's latest valid service-written `skill.inventory` change, metadata only:
    /// `origin:name` identities, omitted counts and completeness; never a skill body or description.
    /// Workers keep their own pins and normally have no such event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub skill_inventory: Option<SessionSkillInventory>,
    /// The selected thread's own recorded session stats: usage-derived counts/rates and the
    /// effective model/effort from its latest `engine.selection`. Readings stay absent when
    /// unknown; this never borrows a worker's or parent's numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub stats: Option<SessionStats>,
    /// Read-only project policy projection (saved/effective/fallback/turn limit/wake ceiling).
    /// Absent when the project profile could not be read; never inferred from a worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub policy: Option<CrewPolicyRead>,
}
}

wire_enum! {
/// Closed stop/pause causes the read model can honestly distinguish. Unknown is represented by
/// `None`, never a fabricated human stop or generic code.
pub enum CrewStopCode {
    TurnBudget,
    RepeatedFailure,
    UnacknowledgedStall,
    WriteOutcomeUnknown,
    Stalled,
    StoppedByYou,
    RestartInterrupted,
    /// Reserved for a later checkpoint-status read; P0 never emits it (unknown stays `None`).
    PausedForOwner,
    Failed,
    Stopped,
    WakeCeilingReached,
    NoProgressAfterCorrectiveTurn,
    InvalidPlan,
    AttemptBudgetExhausted,
    StaleWait,
    MissingWakeCondition,
}
}

wire! {
/// Read-only goal state with closed pause/stop codes where the stored facts distinguish them.
/// The free-text `CrewGoal.summary`/attempt evidence remains the authoritative detail; a code is
/// `None` when the read cannot classify it honestly.
pub struct CrewGoalStatusRead {
    /// The stored goal state (`planning` | `plan_failed` | `exhausted` | `active` | `paused`
    /// | `stopped` | `completed`).
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub pause_code: Option<CrewStopCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub stop_code: Option<CrewStopCode>,
}
}

wire! {
/// The checkout, host and runtime facts the panel shows beside the work.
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
    /// `local_service` for the service on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub execution_host: Option<String>,
    /// The host OS family: `macos`, `windows`, `linux` or another `std::env::consts::OS` value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub execution_host_os: Option<String>,
    /// The engine wire id the thread runs on, and its last known identity/version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub runtime_engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub runtime_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub runtime_version: Option<String>,
    /// `native`, `acp`, `agui` or `terminal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub runtime_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub runtime_installed: Option<bool>,
    /// `native` or `acp`; the panel's engine-profile kind. Absent when the engine is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub profile_kind: Option<String>,
}
}

wire! {
/// One item of a worker's own local to-do list, as its engine last reported it. This is not the
/// Chief's plan and not the shared board.
pub struct SessionPlanItem {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub status: Option<String>,
}
}

wire! {
/// One explicitly selected final file (design frame `crew-deliverables`). A row names the bot,
/// attempt and candidate revision that produced it; its state is derived at read time.
pub struct SessionDeliverable {
    /// Workspace-relative path, as presented (relative to the parent conversation's checkout).
    pub path: String,
    pub task_id: String,
    pub attempt_id: String,
    pub producing_bot_id: String,
    /// The producing bot's display name when a goal attempt or roster entry names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub producing_bot_name: Option<String>,
    /// The candidate revision (writer head / checked commit) the presented bytes were checked against.
    pub revision: String,
    /// sha256 hex of the bytes at presentation time; never file contents.
    pub digest: String,
    /// Size in bytes at presentation time.
    pub size: u64,
    /// `verified` (digest matches AND recorded positive verification for this attempt/revision),
    /// `presented` (digest matches, no positive verification yet), `changed` (current digest
    /// differs), `missing` (path gone), `moved` (path gone but a matching digest exists at another
    /// observed path of the task, named by `moved_to`).
    pub state: String,
    /// The observed path now holding the recorded digest, for `moved`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub moved_to: Option<String>,
    /// The current sha256 when the path exists but differs from the recorded digest (`changed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub current_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub current_size: Option<u64>,
    /// The recorded positive verification label(s) for this task and revision, e.g. a check step
    /// title or configured check description. Present only when `state` is `verified`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub evidence: Option<String>,
    /// `person` for the local Person route, or the agent surface that presented it (e.g. `chief`).
    pub selected_by: String,
    pub selected_at: String,
    /// Last recorded time the file was known at the presented digest (presentation time), for
    /// `missing` and `moved`. Reads never update it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub last_seen_at: Option<String>,
}
}

wire! {
/// Presents one selected final file for a Crew task in this conversation's session view.
pub struct PresentDeliverableRequest {
    /// The Crew attempt task whose work produced the file.
    pub task_id: String,
    /// Workspace-relative path (no leading slash, no `..`, no glob): observed changed file or
    /// inside the task's write scope.
    pub path: String,
}
}

wire! {
/// Removes one presented file from this conversation's session view; idempotent by path.
pub struct RemoveDeliverableRequest {
    /// Workspace-relative path as presented.
    pub path: String,
}
}
wire! {
/// One prompt inside a recorded engine question request.
pub struct SessionQuestionPrompt {
    pub header: String,
    pub question: String,
    /// Advertised option labels, in order. No free-text answer appears.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub options: Vec<String>,
    pub multi_select: bool,
    pub allow_other: bool,
    /// The answer input is masked; no answer value or choice is surfaced for it.
    pub secret: bool,
}
}

wire! {
/// One row of the question/answer outline. A row exists only for a recorded `QuestionRequest`
/// (`question_requests` / its `ActivitySnapshot` `question` event): injected context, retries and
/// tool output are never treated as questions. `answer_option_labels` carries only labels that
/// match an advertised option for a non-secret prompt; typed free text and secret answers never
/// leave the store through this view.
pub struct SessionQuestion {
    pub id: String,
    /// The thread the question was asked on: the selected thread or one of its workers.
    pub thread_id: String,
    /// Set when the question was asked on a worker thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub worker_thread_id: Option<String>,
    /// The Crew attempt/task linked to that worker, when one is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub task_id: Option<String>,
    /// `pending` | `answered` | `dismissed` | `expired`.
    pub state: String,
    pub asked_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub decided_at: Option<String>,
    /// Advertised option labels chosen for non-secret prompts, deduplicated in prompt order.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub answer_option_labels: Vec<String>,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<SessionQuestionPrompt>>")]
    pub prompts: Vec<SessionQuestionPrompt>,
}
}
wire! {
/// The Chief's latest checkpoint request for one worker attempt and whether the worker answered.
pub struct SessionCheckpoint {
    /// `requested` while no worker answer has been observed; `acknowledged` only after a real
    /// worker report or meaningful progress after the request.
    pub state: String,
    /// RFC 3339 time the Chief asked for the checkpoint.
    pub requested_at: String,
    /// The quiet/stall episode at request time: `stuck_quiet` | `possible_stall`.
    pub episode: String,
    /// RFC 3339 worker answer time; absent while the request is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub acknowledged_at: Option<String>,
    /// What confirmed the answer: `report` | `progress`; absent while pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub acknowledged_by: Option<String>,
    /// Bounded, secret-scanned Chief note; absent when none was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub note: Option<String>,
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
    /// The attempt/task id (same value as `task_id`, named for motion ids).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub attempt_id: Option<String>,
    /// Which attempt of its step this is (1-based), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub attempt_number: Option<u32>,
    /// Elapsed seconds for a running attempt (started to now) or a finished one (started to ended).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub elapsed_secs: Option<u64>,
    /// The worker's own last reported plan items, in source order. Empty when unavailable.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<SessionPlanItem>>")]
    pub plan: Vec<SessionPlanItem>,
    /// How many plan snapshots the worker reported (absent when it reported none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub plan_revision: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub plan_updated_at: Option<String>,
    /// The last known activity time, kept when a worker is offline or disconnected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub last_known_at: Option<String>,
    /// A pending engine approval on this worker's thread, when one holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub approval_id: Option<String>,
    /// A pending engine question on this worker's thread, when one holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub question_id: Option<String>,
    /// A stable id for the latest recorded failure event of this worker (`{thread}:{seq}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub failure_event_id: Option<String>,
    /// Whether a check/review attempt passed for the current candidate revision; false when a goal
    /// worker is not verified, absent for a channel worker with no goal attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub verified_result: Option<bool>,
    /// The candidate revision the verified result covers (latest writer head, or the goal baseline).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub candidate_revision: Option<String>,
    /// The worker thread's latest context-injection record, when it made one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub context: Option<SessionContext>,
    /// The Chief's latest checkpoint request for this worker's attempt, when one was made.
    /// Pending requests stay `requested`; an acknowledgement is never inferred from elapsed time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub checkpoint: Option<SessionCheckpoint>,
    /// F5 restore-once state for this worker's latest compaction episode, when a restore was requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub plan_recovery: Option<SessionPlanRecovery>,
    /// The latest persisted durable progress for this worker's linked task (resume/hold audit
    /// row), when one was recorded; absent otherwise, never synthesized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub progress: Option<SessionDurableProgress>,
    /// This worker's own thread's recorded stats; absent when the worker has no thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub stats: Option<SessionStats>,
    /// K9-a: the worker's latest person-selected context restore for its current compaction episode;
    /// absent until a selection exists. Metadata only (never restored text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub context_restore: Option<SessionContextRestore>,
}
}

wire! {
/// One row of the shared team task board (the goal's durable steps).
pub struct SessionTask {
    pub id: String,
    pub title: String,
    pub kind: String,
    /// `completed` | `in_progress` | `needs_person` | `blocked` | `pending`.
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
    /// The latest attempt's brief outcome, when the step has a task with a brief.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub brief: Option<String>,
    /// Declared write paths from the latest attempt's brief or granted write lease.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub write_scope: Vec<String>,
    /// The role the step kind expects; the actual owner is `owner_bot_id`/`owner_bot_name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub planned_role: Option<String>,
    /// A recorded planned owner. Goal steps do not persist one today: absent, never guessed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub planned_owner: Option<String>,
    /// The board's last change time, used to detect concurrent edits. This is not a Git revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub task_revision: Option<String>,
    /// The latest writer head recorded for this step's current attempts, when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub candidate_revision: Option<String>,
    /// The configured project checks a check step runs; empty for other kinds and when unconfigured.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub acceptance_checks: Vec<String>,
    #[serde(default)]
    pub attempts: Vec<SessionAttempt>,
    /// The latest persisted durable progress for this task (resume/hold audit row), when one
    /// was recorded; absent otherwise, never synthesized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub progress: Option<SessionDurableProgress>,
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
    /// The Chief's latest checkpoint request for this attempt, when one was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub checkpoint: Option<SessionCheckpoint>,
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
    /// The process exit code the provider reported, when it reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub exit_code: Option<i64>,
    /// The provider's failure reason, redacted and shortened; never raw output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub failure_reason: Option<String>,
    /// Whether any output preview or log reference was recorded; false means unavailable, not empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub output_available: Option<bool>,
    /// A redacted, shortened output tail for the row preview; opening the full log is on demand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub output_tail: Option<String>,
}
}

wire! {
/// One monitoring notice for this thread, coalesced by goal/task/attempt and reason.
pub struct SessionNotice {
    /// `repeat_calls` | `stuck_quiet` | `possible_stall` | `checkpoint_requested` |
    /// `checkpoint_acknowledged` | `verification_pending` | `verification_unknown` |
    /// `write_overlap` | `redistributable_work` | `worker_plan_lost`.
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
    /// The Chief's checkpoint request this notice is about, when the notice is a checkpoint notice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub checkpoint: Option<SessionCheckpoint>,
}
}

wire! {
/// One bounded, redacted poll of a recorded background job's log. Only a log path recorded by a
/// `background.task.*` event of the selected thread or its known worker threads is ever read;
/// the request names a job, never a path.
pub struct CrewJobLog {
    /// Redacted UTF-8 text: the delta since the request's cursor, or the tail window on a first
    /// poll (or on a reset when the cursor is behind the window or beyond the file).
    pub text: String,
    /// Raw byte offset in the log file to pass as `?cursor=` on the next poll.
    #[ts(type = "number")]
    pub next_cursor: u64,
    /// True when earlier bytes were skipped (first poll of a log over 64 KiB, a cursor behind the
    /// 64 KiB window, or a reset); replace the shown buffer with `text` instead of appending.
    pub truncated: bool,
    /// True when a `background.task.ended` event for this job was recorded, even when its log is
    /// unavailable.
    pub ended: bool,
    /// False when no log path was recorded or the file is missing, a symlink, not regular or
    /// unreadable; then `text` is empty and `next_cursor` is 0.
    pub available: bool,
}
}
