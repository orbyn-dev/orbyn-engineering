//! Structured context handoff records, historical items, and per-engine session watermarks.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// How a structured context handoff was built for the next engine session.
pub enum ContextHandoffStrategy {
    FullThreadSummary,
    DeltaSinceTargetLastSeen,
    ForkDeltaSummary,
    SideChatContext,
    OverflowRotation,
    CrewHandoff,
}
}

wire_enum! {
/// Lifecycle state of a persisted `ContextHandoff` record.
pub enum HandoffStatus {
    Ready,
    Consumed,
    Superseded,
}
}

wire_enum! {
/// Kind of historical thread item captured inside a structured handoff.
pub enum HistoricalItemKind {
    UserMessage,
    AssistantMessage,
    CommandExecution,
    FileChange,
    Error,
    ProposedPlan,
    RunInterruptResult,
    PinnedConstraint,
    ActivePlan,
}
}

wire! {
/// One normalized historical item included in a structured context handoff.
pub struct HistoricalItem {
    pub id: String,
    pub kind: HistoricalItemKind,
    pub role: Option<String>,
    pub thread_id: String,
    pub run_id: Option<String>,
    #[ts(type = "number")]
    pub seq: i64,
    pub ts: String,
    pub text: String,
    pub status: Option<String>,
    pub truncated: bool,
}
}

wire! {
/// A durable, budgeted context handoff bridging across engine sessions, rewinds, forks, or overflow rotations.
pub struct ContextHandoff {
    pub id: String,
    pub thread_id: String,
    pub source_engine: Option<String>,
    pub target_engine: Option<String>,
    pub strategy: ContextHandoffStrategy,
    pub status: HandoffStatus,
    #[ts(type = "number")]
    pub through_seq: i64,
    pub summary_text: String,
    pub included_items: Vec<HistoricalItem>,
    pub omitted_item_ids: Vec<String>,
    #[ts(type = "number")]
    pub omitted_count: u64,
    #[ts(type = "number")]
    pub estimated_tokens: u64,
    #[ts(type = "number")]
    pub token_budget: u64,
    pub created_at: String,
    pub consumed_at: Option<String>,
    pub consumed_by_run_id: Option<String>,
}
}

wire! {
/// Per-thread, per-engine session watermark tracking what an engine session has already observed.
pub struct ProviderThreadSessionWatermark {
    pub thread_id: String,
    pub engine: String,
    pub engine_session: Option<String>,
    #[ts(type = "number")]
    pub last_seen_run_ordinal: i64,
    #[ts(type = "number")]
    pub last_seen_seq: i64,
    #[ts(type = "number | null")]
    pub last_used_tokens: Option<u64>,
    #[ts(type = "number | null")]
    pub last_max_tokens: Option<u64>,
    #[ts(type = "number | null")]
    pub auto_compact_threshold: Option<u64>,
    pub updated_at: String,
}
}
