//! Durable restart progress and per-session worker stats for the Crew session view.
//!
//! Both are read-only projections of stored facts. Absent values mean the store has nothing
//! durable or the provider reported nothing; nothing here is inferred, and zero appears only
//! when it was measured.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// The durable progress an interrupted task recorded when a restart resumed or held it.
/// Read from the latest persisted `crew.task.resumed` / `crew.task.restart_stopped` audit row
/// that carries `last_progress`; never synthesized, and absent when no such row exists.
pub struct SessionDurableProgress {
    /// RFC 3339 time the resume/hold row recorded this durable snapshot.
    pub at: String,
    /// Which persisted row carries it: `crew.task.resumed` or `crew.task.restart_stopped`.
    pub source: String,
    /// Task state at the interruption (`running`, `changed_approach`, `needs_person`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub state: Option<String>,
    /// Task attempts recorded at the interruption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub attempts: Option<u32>,
    /// RFC 3339 time of the newest task event observed before the interruption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub last_event_at: Option<String>,
    /// Latest worker report at the interruption, redacted and reduced to one line (<= 160 chars) when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub summary: Option<String>,
    /// Latest Chief checkpoint request at the interruption, when one was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub checkpoint: Option<SessionProgressCheckpoint>,
    /// Hold reason for `crew.task.restart_stopped` (`uncertain_tool_effects`, `already_resumed`, ...); absent for a resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    /// Whether unknown in-flight writes held the task; only a hold row records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub unknown_writes: Option<bool>,
}
}

wire! {
/// The checkpoint facts stored inside a durable progress record at interruption.
pub struct SessionProgressCheckpoint {
    /// `requested` while no worker answer was observed; `acknowledged` only after a real answer.
    pub state: String,
    /// RFC 3339 time the Chief asked for the checkpoint.
    pub requested_at: String,
    /// RFC 3339 worker answer time; absent while pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub acknowledged_at: Option<String>,
    /// What confirmed the answer: `report` or `progress`; absent while pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub acknowledged_by: Option<String>,
}
}

wire! {
/// Per-thread session stats: usage-derived counts and rates plus the recorded effective
/// model/effort. The same shape serves `SessionWorker.stats` (that worker's own thread) and
/// `ThreadSessionView.stats` (the selected thread); a parent and child never borrow each
/// other's readings.
pub struct SessionStats {
    /// Distinct runs with recorded billable request rows; absent when runs exist without
    /// request-level usage (unknown), never a guessed count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub turns: Option<u32>,
    /// Completed steps: one per effective billable request row (the same definition as
    /// `/api/usage/sessions`); absent when unknown. Not plan items; no total denominator is invented.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub steps_completed: Option<u32>,
    /// Cache-hit percentage 0..100: cache reads / (uncached input + cache reads + cache writes)
    /// x 100 over known rows; absent when the provider reported no cache split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub cache_hit_percent: Option<f64>,
    /// Known cache reads across the thread's effective billable rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub cache_read_tokens: Option<u64>,
    /// Known cache writes across the thread's effective billable rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub cache_write_tokens: Option<u64>,
    /// Timed output tokens / matching decode seconds from the first and last cumulative
    /// snapshot of runs; absent when no run carries timing evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub tokens_per_second: Option<f64>,
    /// Effective model from the thread's latest recorded `engine.selection` (the sent value);
    /// absent when no selection was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub effective_model: Option<String>,
    /// Effective effort from the same latest `engine.selection`; absent when none was recorded
    /// (usage rows carry no effort).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub effective_effort: Option<String>,
    /// True when the thread is known but has no recorded runs/usage: turns and completed steps
    /// are measured zero, not missing; cache and speed stay absent.
    pub measured_zero: bool,
    /// True when the thread has runs but no billable request rows: counts and rates are
    /// unknown, never zero.
    pub unknown: bool,
}
}
