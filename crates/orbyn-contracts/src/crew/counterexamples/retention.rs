//! Person-owned retention sweep for the bounded Counterexamples tables. Each requested cap keeps
//! the newest rows; only terminal rows are removed, and a dry run reports counts without writing.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// Per-list row caps for a retention sweep. An omitted cap leaves that list untouched.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CounterexampleRetentionRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scenarios: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub runs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub findings: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub comparisons: Option<u32>,
    /// Report what would be removed without deleting rows or writing audit rows.
    #[serde(default)]
    pub dry_run: bool,
}
}

wire! {
/// Rows a retention sweep removed (or would remove on a dry run), per bounded list.
#[derive(Default)]
#[serde(rename_all = "camelCase")]
pub struct CounterexampleRetentionReport {
    pub dry_run: bool,
    pub removed_scenarios: u32,
    pub removed_runs: u32,
    pub removed_findings: u32,
    pub removed_comparisons: u32,
}
}
