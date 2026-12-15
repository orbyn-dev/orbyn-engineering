//! Autopilot log, second-engine notices, tripwires, guards, digest, and held items.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use super::{AutopilotAreaChanged, AutopilotFailingCheck, AutopilotMode, AutopilotRisk};

wire! {
/// A lead's or a second key's answer to a request.
pub struct AutopilotAnswer {
    pub approve: bool,
    pub reason: String,
}
}

wire! {
pub struct AutopilotSecondKey {
    pub engine: String,
    pub approve: bool,
    pub reason: String,
}
}

wire! {
/// One row of the approval ledger, redacted when it was written and again when it is read.
pub struct AutopilotLogRow {
    #[ts(type = "number")]
    pub id: i64,
    pub task_id: String,
    pub crew_id: String,
    /// `allowed`, `denied`, `person`, `disagreement`, `tripwire`, `merge_queued`, `merge_waiting`, `merged`,
    /// `merge_rejected`, `main_broken`, `reverted`, `person_told`, `held`, `approved_once`, `denied_by_person`,
    /// `dismissed_by_person`, `hold_used`, `hold_ended` or `command_exit`.
    pub kind: String,
    pub at: String,
    /// `hard_rule`, `tier`, `lead`, `two_keys`, `person` and so on, when the row says.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub decided_by: Option<String>,
    /// Who decided, when a person or a local caller did: `user` is the person, confirmed in the desktop app; `local_caller` is a
    /// local API caller of the service (a deny, a dismiss or a merge reject), with no proof of who. Absent on rows the core or an engine decided.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub actor: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tier: Option<String>,
    /// The always-denied rule, such as `N5`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub rule: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub mode: Option<String>,
    /// The task's title as it stood when the row was written (the lead thread's title), so the person reads
    /// which work the row was for rather than an id alone. Absent when the title could not be read then.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub title: Option<String>,
    /// The engine of the run that asked, when a run asked: the answer is the same one the gate decided on.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub asker_engine: Option<String>,
    /// The model the asking run's thread was on, when the store knows one. Absent for a run with no model
    /// recorded and for rows no run asked for.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub asker_model: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub action_kind: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub target: Option<String>,
    pub paths: Vec<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lead: Option<AutopilotAnswer>,
    /// The second key's answer, when the action needed two.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub second: Option<AutopilotSecondKey>,
    /// The second key was missing, so the person is told to sign in to a second engine.
    pub needs_second_engine: bool,
    /// Set on a `main_broken` row when the watch observed the failing run; absent otherwise.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub failing_check: Option<AutopilotFailingCheck>,
    /// How many secret values were hidden in this row when written or masked on read. Absent when none were hidden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hidden_count: Option<u32>,
    /// The row as stored, cleaned.
    pub body: Value,
}
}

wire! {
pub struct AutopilotSecondEngineNotice {
    #[ts(type = "number")]
    pub id: i64,
    pub task_id: String,
    pub at: String,
    pub target: String,
    pub lead_engine: Option<String>,
    pub lead_family: Option<String>,
}
}

wire! {
/// Pending notices; continue before next_before's immutable ledger id, even if this page resolved items.
pub struct AutopilotSecondEngineNotices {
    pub items: Vec<AutopilotSecondEngineNotice>,
    #[ts(type = "number | null")]
    pub next_before: Option<i64>,
}
}

wire! {
pub struct AutopilotLog {
    pub rows: Vec<AutopilotLogRow>,
    pub total: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub next_offset: Option<u32>,
}
}

wire! {
/// A running task and how close it is to a trip wire.
pub struct AutopilotTripwireTask {
    pub task_id: String,
    pub crew_id: String,
    pub state: String,
    pub in_a_row: u32,
    pub in_a_run: u32,
}
}

wire! {
pub struct AutopilotTripwires {
    pub in_a_row_limit: u32,
    pub in_a_run_limit: u32,
    pub running: Vec<AutopilotTripwireTask>,
    /// The latest wires that fired, newest first.
    pub recent: Vec<AutopilotLogRow>,
}
}

wire! {
pub struct AutopilotRule {
    pub id: String,
    pub rule: String,
}
}

wire! {
pub struct AutopilotReviewWindow {
    pub risk: AutopilotRisk,
    /// `None`: batched, no deadline.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub hours: Option<u32>,
}
}

wire! {
/// The limits Autopilot works within. All are fixed in code; a person cannot raise them from here.
pub struct AutopilotGuards {
    pub always_denied: Vec<AutopilotRule>,
    pub in_a_row_limit: u32,
    pub in_a_run_limit: u32,
    pub review_windows: Vec<AutopilotReviewWindow>,
    pub large_files: u32,
    pub large_lines: u32,
    pub high_revert_permille: u32,
    pub min_sample: u32,
    pub window_days: u32,
    pub default_mode: AutopilotMode,
    /// The engine that answers for the lead, when one is wired.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lead_engine: Option<String>,
    /// Engines that may be a second key.
    pub second_key_engines: Vec<String>,
}
}

wire! {
pub struct AutopilotDigestMerge {
    pub task_id: String,
    pub risk: AutopilotRisk,
    pub merge_commit: String,
    #[ts(type = "number")]
    pub merged_unix: i64,
}
}

wire! {
/// What merged, what waits for review and what was reverted in a window.
pub struct AutopilotDigest {
    #[ts(type = "number")]
    pub since_unix: i64,
    #[ts(type = "number")]
    pub until_unix: i64,
    pub merged: Vec<AutopilotDigestMerge>,
    pub merged_count: u32,
    pub reverted: Vec<AutopilotDigestMerge>,
    pub reverted_count: u32,
    /// Merges waiting for the person right now, whenever they merged.
    pub waiting_review: u32,
    pub overdue: u32,
    pub needs_person: u32,
    /// Requests denied and wires fired in the window.
    pub denied: u32,
    pub tripwires: u32,
    /// Areas whose mode changed in the window: lowered, returned, or a person's override set or cleared. Newest first.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<AutopilotAreaChanged>>")]
    pub areas_changed: Vec<AutopilotAreaChanged>,
    /// Things that needed the person and were announced since the digest was last claimed (or, before the first claim, in
    /// the window): the "3 things waited" of the device notification (KC10).
    #[serde(default)]
    pub waited: u32,
    /// Of those, the ones that still wait right now: the "2 are still open".
    #[serde(default)]
    pub still_open: u32,
    /// Nothing happened, so no notification is due.
    pub quiet: bool,
}
}

wire! {
/// A window's claim of today's digest for a device notification (KC10). `claimed` is true for the first window to ask on a
/// local day once the stored send time has passed and there is something to say; the digest comes with it. Otherwise
/// `claimed` is false and there is no digest.
pub struct AutopilotDigestClaim {
    pub claimed: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub digest: Option<AutopilotDigest>,
}
}

wire! {
/// The daily digest's send time, as Settings › Crew stores it: `HH:MM` in the offset the person saved it in.
/// `17:00` is the default. `utc_offset_minutes` is minutes east of UTC (`660` for UTC+11) and is `null`
/// until a person first saves, because nothing knows the local time before then.
pub struct AutopilotDigestSchedule {
    pub time: String,
    #[ts(type = "number | null")]
    pub utc_offset_minutes: Option<i32>,
}
}

wire! {
/// `POST /api/crew/autopilot/digest/schedule/set`: a person's save. Both fields, so the send time always
/// resolves in their local time; `utc_offset_minutes` is `-new Date().getTimezoneOffset()` in the page.
#[serde(deny_unknown_fields)]
pub struct AutopilotDigestScheduleInput {
    pub time: String,
    pub utc_offset_minutes: i32,
}
}

wire_enum! {
/// Where a held command stands. A held command is decided once: `approved`, `denied` or `dismissed`. An approval is then
/// `used` by the one retry it covers, or ends unused as `expired`.
pub enum AutopilotHeldState {
    Held,
    Approved,
    Denied,
    Dismissed,
    Used,
    Expired,
}
}

wire! {
/// A command Autopilot held for the person. `command` is redacted, with the answer key's text withheld, and is what the person
/// reads before approving; when it was too long to show whole, `readable` is false and approving once is refused. The hold is
/// bound to the exact command, its arguments and the worker's thread, which this view does not carry.
pub struct AutopilotHeld {
    pub id: String,
    pub task_id: String,
    pub crew_id: String,
    pub kind: String,
    pub command: String,
    pub reason: String,
    pub state: AutopilotHeldState,
    pub readable: bool,
    /// Seconds since it was held.
    pub age_secs: u32,
    /// Seconds left to decide it (`held`), or to use the approval (`approved`); 0 once it ended.
    pub expires_in_secs: u32,
}
}

wire! {
/// The held commands that are still open or were decided lately, newest first.
pub struct AutopilotHeldList {
    pub items: Vec<AutopilotHeld>,
    /// How long a hold waits for a decision, and how long an approval lasts, in seconds.
    pub hold_secs: u32,
    pub approval_secs: u32,
}
}
