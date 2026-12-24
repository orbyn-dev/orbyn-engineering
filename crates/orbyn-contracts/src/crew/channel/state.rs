//! Thread & Chief of Staff channel router wire types (Region B).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::bot_drain::BotSessionState;
use super::session_view::SessionWorkspaceLease;
use crate::crew::chief_comms::{ChiefCommsDowngradeReason, ChiefCommsMode};
use crate::crew::profile::{
    BotFaceShape, BotFaceStyle, CrewBotRole, CrewGoalStatusRead, CrewPolicyRead, CrewThreadMode,
};
use crate::crew::{FlowSubagentRow, FlowSubagents};

wire_enum! {
/// Region B state of a Chief of Staff thread channel.
#[derive(Default)]
pub enum ThreadChannelState {
    #[default]
    Idle,
    SetupGate,
    Routing,
    #[serde(rename = "cos_direct")]
    CoSDirect,
    #[serde(rename = "cos_plan")]
    CoSPlan,
    Dispatched,
    Reviewing,
    Verifying,
}
}

wire! {
/// Where a posted thread message was routed.
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ThreadRouteTarget {
    DirectBot { bot_id: String },
    DirectBots { bot_ids: Vec<String> },
    Everyone { bot_ids: Vec<String> },
    ReplyToTask { task_id: String, bot_id: String },
    Continue { task_id: String, bot_id: String },
    #[serde(rename = "cos_direct")]
    CoSDirect,
    #[serde(rename = "cos_plan")]
    CoSPlan,
    SetupGate,
}
}

wire! {
/// Request body for `POST /api/crew/threads/{id}/channel/post`.
pub struct ThreadPostRequest {
    pub project_id: String,
    pub text: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub mode: Option<CrewThreadMode>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reply_to_task_id: Option<String>,
    /// Explicit user choice from `SetupGate` to run Solo once without mutating the project profile.
    #[serde(default)]
    pub run_solo_once: bool,
    /// Optional hint for small clear edit classification (`<= 2` files, no new test).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub estimated_files: Option<u32>,
    #[serde(default)]
    pub requires_new_test: bool,
    /// Optional explicit target bot id or name for direct drawer replies (steers live or enqueues without `@mention`).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub target_bot_id: Option<String>,
}
}

wire_enum! {
/// Category of an active Crew bot tool call shown in the Bot Session drawer.
#[derive(Default)]
pub enum BotToolCallKind {
    Read,
    Edit,
    #[default]
    Run,
}
}

wire! {
/// Summary of a live or recent tool call made by a delegated Crew bot.
pub struct BotToolCallSummary {
    pub id: String,
    pub kind: BotToolCallKind,
    pub label: String,
    #[serde(default)]
    pub running: bool,
}
}

wire! {
/// Nested sidebar & strip summary of one delegated bot session under its parent thread (`NoSidebarSpam`).
pub struct DelegatedBotSummary {
    pub thread_id: String,
    pub bot_id: String,
    pub bot_name: String,
    pub role: CrewBotRole,
    pub face_shape: BotFaceShape,
    #[serde(default)]
    #[ts(optional, as = "Option<BotFaceStyle>")]
    pub face_style: BotFaceStyle,
    pub face_color: String,
    pub state: BotSessionState,
    pub status_label: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub active_task_id: Option<String>,
    pub queue_depth: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub worker_thread_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub worktree: Option<String>,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub owned_paths: Vec<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub context_percent: Option<u8>,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<BotToolCallSummary>>")]
    pub active_tool_calls: Vec<BotToolCallSummary>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub last_error: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub last_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub subagents: Option<FlowSubagents>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<FlowSubagentRow>>")]
    pub helpers: Vec<FlowSubagentRow>,
    /// The active or latest attempt/task id for this delegated bot, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub attempt_id: Option<String>,
    /// 1-based attempt number of the active or latest attempt, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub attempt_number: Option<u32>,
    /// RFC 3339 start time of the active or latest attempt; absent when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub started_at: Option<String>,
    /// RFC 3339 end time of the active or latest attempt; absent while running or unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ended_at: Option<String>,
    /// Isolated workspace lease bound to this delegated bot, when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub workspace: Option<SessionWorkspaceLease>,
}
}

wire! {
/// Routing decision returned by `ThreadChannelService::post`.
pub struct ThreadPostDecision {
    pub thread_id: String,
    pub state: ThreadChannelState,
    pub target: ThreadRouteTarget,
    /// Always `0` for deterministic routes (`DeterministicFirst`).
    pub llm_routing_calls: u32,
    #[serde(default)]
    pub stale_reasons: Vec<String>,
    #[serde(default)]
    pub delegated_bots: Vec<DelegatedBotSummary>,
}
}

wire! {
/// Response for `GET /api/crew/threads/{id}/bots`.
pub struct ThreadBotsResponse {
    pub thread_id: String,
    pub state: ThreadChannelState,
    #[serde(default)]
    pub bots: Vec<DelegatedBotSummary>,
    /// Latest goal of this thread. Absent until a person asks for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub goal: Option<crate::CrewGoal>,
    /// Read-only project policy projection for this thread's project (saved/effective/fallback/
    /// turn limit/wake ceiling); absent when unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub policy: Option<CrewPolicyRead>,
    /// Closed goal pause/stop read for the latest goal, when one exists and its state is
    /// `paused`/`stopped`/`exhausted`; codes stay `None` when not honestly classifiable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub goal_status: Option<CrewGoalStatusRead>,
    /// Saved per-thread Chief communication mode override (`None` inherits project/global).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub chief_comms_mode: Option<ChiefCommsMode>,
    /// Effective Chief communication mode resolved for this thread's next turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub effective_chief_comms_mode: Option<ChiefCommsMode>,
    /// Why a requested `tool_only` mode downgraded to `standard`, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub chief_comms_downgrade_reason: Option<ChiefCommsDowngradeReason>,
}
}

wire! {
/// A direct helper request entered the recipient's queue. No engine start or acceptance is implied.
pub struct ThreadChannelHandoff {
    pub task_id: String,
    pub sender_bot_id: String,
    pub recipient_bot_id: String,
    /// The attempt/task id the handoff belongs to; passed explicitly for motion triggers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub attempt_id: Option<String>,
}
}

wire! {
/// Live SSE event emitted by `GET /api/crew/threads/{id}/channel/stream`.
pub struct ThreadChannelEvent {
    pub thread_id: String,
    pub state: ThreadChannelState,
    #[serde(default)]
    pub bots: Vec<DelegatedBotSummary>,
    pub timestamp: String,
    /// Monotonic channel event sequence for reconnect recovery; absent on older payloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub handoff: Option<ThreadChannelHandoff>,
}
}
