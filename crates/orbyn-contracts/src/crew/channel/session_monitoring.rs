//! Chief monitoring notice delivery/clearance records for the session read model.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// One recorded Chief monitoring notice delivery/clearance; delivered notices reached the Chief's
/// run context as data and cleared notices resolved, with no cancellation, stop, retry or new run.
pub struct SessionMonitoringRecord {
    pub at: String,
    #[serde(default)]
    pub delivered: Vec<SessionMonitoringEntry>,
    #[serde(default)]
    pub cleared: Vec<SessionMonitoringEntry>,
    pub active_count: u32,
    pub no_side_effects: bool,
    pub note: String,
}
}

wire! {
/// One notice inside a monitoring delivery/clearance record.
pub struct SessionMonitoringEntry {
    pub code: String,
    /// Session-view title with bot/task labels.
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub observed_at: Option<String>,
}
}

wire! {
/// One skipped automatic CI-recheck Chief wake, from a service-written `crew.wake_suppressed`
/// event. Closed fields only: no task, thread, prompt, path or error ids.
pub struct SessionWakeSuppressed {
    pub at: String,
    pub edge: String,
    pub reason: String,
    pub recheck: u32,
    #[ts(type = "number")]
    pub next_check_secs: u64,
    pub useful_work: bool,
    pub authority_recheck: bool,
}
}
