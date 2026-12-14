//! Standalone review gate history (`t-gate-log`, `GET /api/gate/history`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// What one review gate run ended with.
pub enum GateHistoryOutcome {
    Passed,
    Blocked,
    Overridden,
    Error,
}
}

wire! {
/// Totals across the history window.
pub struct GateHistoryCounts {
    pub reviews: u32,
    pub passed: u32,
    pub blocked: u32,
    pub overridden: u32,
}
}

wire! {
/// One gate decision or errored task in the review gate history table.
pub struct GateHistoryEntry {
    pub id: String,
    pub title: String,
    pub branch: String,
    /// When the gate or error occurred, Unix seconds.
    #[ts(type = "number")]
    pub created_at_unix: i64,
    pub outcome: GateHistoryOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub exit_code: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub log: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
}
}

wire! {
/// Banner shown when one or more gate runs couldn't execute.
pub struct GateHistoryErrorNotice {
    pub message: String,
    pub can_open_providers: bool,
}
}

wire! {
/// Review gate history for the last 7 days (`GET /api/gate/history`).
pub struct GateHistorySummary {
    pub period_label: String,
    pub counts: GateHistoryCounts,
    pub entries: Vec<GateHistoryEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error_notice: Option<GateHistoryErrorNotice>,
}
}

wire_enum! {
/// Automated checks only. Never a review or merge authorization.
pub enum ThreadGateStatus {
    Unknown,
    Pending,
    Passed,
    Blocked,
    Stale,
}
}

wire! {
/// Evidence for exactly one worker attempt. No checkout paths or check logs.
pub struct ThreadGateEvidence {
    pub status: ThreadGateStatus,
    pub reviewed_commit: Option<String>,
    pub current_commit: Option<String>,
    pub task_id: Option<String>,
}
}
