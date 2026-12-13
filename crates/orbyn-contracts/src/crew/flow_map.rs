//! The Crew Map, message labels and board facts over HTTP (Preview). Every type is a view the core builds; none can hold a bus
//! message's text, a fact's value, a thread id, a path on this machine, the answer key, a repro or evidence text (H1). Messages are
//! shown by author, addressee, kind, time and delivery, with a label the core wrote for the kind. Free text is redacted and capped.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::flow_board::FlowWorking;
use super::message::MessageKind;

wire_enum! {
pub enum FlowRole {
    Lead,
    Worker,
}
}

wire_enum! {
/// How long a running worker has been silent: quiet after 5 minutes, may be stuck after 15.
pub enum FlowQuiet {
    Active,
    Quiet,
    MayBeStuck,
}
}

wire_enum! {
/// What the engine registry knows of an engine, without reading its models.
pub enum FlowEngineStatus {
    Ready,
    NotInstalled,
    SignedOut,
    SignInUnconfirmed,
    Broken,
}
}

wire_enum! {
/// Whether the engine reports its own subagents. Depth is one: a worker's parent is the lead.
pub enum FlowSubagents {
    Reported,
    NotReported,
}
}

wire_enum! {
/// Where a worker's helper came from: the engine's native subagent events, an Orbyn Crew bot delegation, or an ordinary linked child thread.
pub enum FlowSubagentSource {
    Native,
    Crew,
    Linked,
}
}

wire_enum! {
/// Attribution boundary of a helper row: exact to the worker's current run attempt, or only linked at the worker session/thread level.
pub enum FlowSubagentScope {
    Attempt,
    Session,
}
}

wire_enum! {
/// How a message reached a recipient. An engine that cannot be steered mid-turn is never `live`. `tool_result` is a held message that
/// went out with the recipient's next bus tool result.
pub enum FlowDeliveryMode {
    Live,
    NextTurn,
    ToolResult,
    Held,
    Failed,
}
}

wire! {
/// Cumulative token usage reported across a worker's runs.
pub struct FlowNodeTokens {
    #[ts(type = "number")]
    pub input: u64,
    #[ts(type = "number")]
    pub output: u64,
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub cached: Option<u64>,
    /// Total tokens reported (covers total-only fallback engines without an input/output split).
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub total: Option<u64>,
    /// Always `"tokens"`.
    pub unit: String,
}
}

wire! {
/// One subagent thread spawned by a worker (depth one below the worker). Never holds a thread id.
pub struct FlowSubagentRow {
    pub title: String,
    pub engine: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub state: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tokens: Option<FlowNodeTokens>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub source: Option<FlowSubagentSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub scope: Option<FlowSubagentScope>,
}
}

wire! {
pub struct FlowNode {
    pub member: String,
    pub role: FlowRole,
    /// The work behind the node; absent for the lead.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub task: Option<String>,
    pub engine: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub effort: Option<String>,
    /// The task's state; absent for the lead.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub state: Option<String>,
    pub quiet: FlowQuiet,
    /// The branch the worker's run published, as its newest result names it; `null` before it published one, and for the lead.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub branch: Option<String>,
    /// Why the worker owns live work now (KC3), from the one `working` function; `null` when it owns none or is the lead.
    /// Quiet and Working are separate words: a silent worker is still working.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub working: Option<FlowWorking>,
    pub engine_status: FlowEngineStatus,
    pub subagents: FlowSubagents,
    /// The brief's outcome, in place of a live step.
    pub outcome: String,
    /// The files the worker may change, as patterns, at most three.
    pub lease: Vec<String>,
    pub read_only: bool,
    /// Messages waiting for this member's next turn.
    pub unread: u32,
    /// The lead, for a worker.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub started_by: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub created_at: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub updated_at: Option<String>,
    /// Cumulative token usage reported across the worker's runs; `null` when unknown or for the lead.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tokens: Option<FlowNodeTokens>,
    /// Subagent threads spawned by this worker, oldest first; omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<FlowSubagentRow>>")]
    pub subagent_rows: Vec<FlowSubagentRow>,
    /// How a message reaches this worker (`live` for Codex/steerable native, `next_turn` for ACP); `null` for the lead.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub message_delivery: Option<FlowDeliveryMode>,
}
}

wire! {
/// Who has written to whom, by kind: a count and how the newest one was delivered.
pub struct FlowEdge {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub label: String,
    pub count: u32,
    /// How the newest message was delivered, only when every recipient's newest delivery agrees.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub delivery: Option<FlowDeliveryMode>,
}
}

wire! {
pub struct FlowEngineRow {
    pub engine: String,
    pub status: FlowEngineStatus,
}
}

wire! {
pub struct FlowMap {
    pub crew: String,
    /// Nothing waits and nothing is working (M23): the crew has run work, none of it owns live work now (the one
    /// `working` function) and the one needs-you field names nothing for it. A crew that never ran a task is not idle,
    /// it has no workers yet. A crew-level state: a worker's own word stays Working, Quiet or its task state.
    #[serde(default)]
    pub idle: bool,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
    pub engines: Vec<FlowEngineRow>,
    /// A list was cut at its cap, or the crew's newest-message or newest-delivery window cut older traffic, so an edge's count and a
    /// node's unread cover recent traffic only.
    pub truncated: bool,
}
}

wire! {
/// One bus message by its labels only. The text is never in it.
pub struct FlowMessage {
    pub id: String,
    pub at: String,
    pub from: String,
    pub to: String,
    pub kind: String,
    /// What the core calls a message of this kind, such as "a question".
    pub label: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub in_reply_to: Option<String>,
    /// Only when every recipient's newest delivery says the same; a message to `all` that went differently has none.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub delivery: Option<FlowDeliveryMode>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub delivered_at: Option<String>,
}
}

wire! {
pub struct FlowMessageList {
    pub messages: Vec<FlowMessage>,
    pub total: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub next_offset: Option<u32>,
}
}

wire! {
/// One board fact by its labels only. The value is never in it.
pub struct FlowFact {
    pub key: String,
    pub class: String,
    pub author: String,
    pub rev: u32,
    pub at: String,
    /// The fact names evidence.
    pub verified: bool,
}
}

wire! {
pub struct FlowFactList {
    pub facts: Vec<FlowFact>,
    pub total: u32,
    pub truncated: bool,
}
}

wire! {
/// Body of `POST /api/crew/flow/messages/send`: a person's message to one worker of a crew.
#[serde(deny_unknown_fields)]
pub struct FlowSendMessageBody {
    pub crew: String,
    pub to: String,
    pub body: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub kind: Option<MessageKind>,
}
}

wire! {
/// Answer from `POST /api/crew/flow/messages/send`.
pub struct FlowSendMessageResult {
    pub id: String,
    pub to: String,
    pub delivery: FlowDeliveryMode,
    pub expected_delivery: FlowDeliveryMode,
    pub label: String,
}
}
