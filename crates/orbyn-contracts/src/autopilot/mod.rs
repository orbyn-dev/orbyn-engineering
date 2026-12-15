//! Autopilot over HTTP (Crew Preview, slice 4f): what the web screens read and the few answers
//! a person gives. Every type here is a view built by `orbyn-core` from what it already stores.
//! None carries an answer key, a secret or a check; the core scrubs each free-text field and
//! each stored JSON value before it is put in one (H1, H2). Times are Unix seconds unless the
//! name ends in `_at`, which is RFC 3339.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// How much Autopilot does: `off`, `on` or `full` (the default).
pub enum AutopilotMode {
    Off,
    On,
    Full,
}
}

wire_enum! {
/// The risk tier of a merge.
pub enum AutopilotRisk {
    Low,
    Medium,
    High,
}
}

wire_enum! {
/// Where a mode is chosen. A crew's choice beats its repository's, which beats the default.
pub enum AutopilotScopeKind {
    Default,
    Repo,
    Crew,
}
}

wire! {
/// One saved choice of mode.
pub struct AutopilotModeEntry {
    pub scope: AutopilotScopeKind,
    /// The project id for `repo`, the crew id for `crew`, absent for `default`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub id: Option<String>,
    pub mode: AutopilotMode,
    pub updated_at: String,
}
}

wire! {
/// Whether Crew Preview is on. Every Crew route answers 404 when it is off, so this is only ever read as `true`.
pub struct CrewPreviewState {
    pub enabled: bool,
}
}

wire! {
/// The modes the person has chosen, and the one that applies when none is.
pub struct AutopilotModes {
    /// The person has chosen, or kept, the default: a default mode is saved. False shows the first-run banner.
    pub confirmed: bool,
    /// What a scope with no saved choice gets: the saved default, else `full`.
    pub effective_default: AutopilotMode,
    pub entries: Vec<AutopilotModeEntry>,
    /// More choices are saved than listed.
    pub truncated: bool,
}
}

wire! {
/// The body that sets a mode. It goes through the core's own setter; nothing else changes a mode.
pub struct AutopilotModeChange {
    pub scope: AutopilotScopeKind,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub id: Option<String>,
    pub mode: AutopilotMode,
}
}

wire! {
/// Merges and reverts of one area or engine in the window, with whether the sample is big enough to count.
pub struct AutopilotRate {
    pub merges: u32,
    pub reverts: u32,
    /// Reverts per thousand merges.
    pub revert_permille: u32,
    /// `merges` has reached the minimum sample, so the risk score reads this rate.
    pub counts: bool,
}
}

wire! {
pub struct AutopilotRateRow {
    pub name: String,
    pub rate: AutopilotRate,
    /// Merges reworked (a person's post-merge comment or follow-up fix) in the window.
    #[serde(default)]
    #[ts(optional, as = "Option<u32>")]
    pub reworked: u32,
    /// Reworks per thousand merges.
    #[serde(default)]
    #[ts(optional, as = "Option<u32>")]
    pub rework_permille: u32,
}
}

wire! {
/// One reviewer lane's finding precision over the window: findings decided by `finding_check`,
/// how many were confirmed real vs left unconfirmed, and whether `findings` reached `min_sample`.
pub struct AutopilotReviewerPrecision {
    pub name: String,
    pub lane: String,
    pub engine: String,
    pub findings: u32,
    pub confirmed: u32,
    pub unconfirmed: u32,
    /// Confirmed findings per thousand checked findings.
    pub precision_permille: u32,
    /// `findings` has reached `min_sample`, so a precision rate is shown.
    pub counts: bool,
}
}

wire! {
/// Recorded summary for one side (Crew or Solo) in a task-class comparison.
pub struct AutopilotSideSummary {
    pub merges: u32,
    pub reverts: u32,
    pub reworked: u32,
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub median_cycle_secs: Option<i64>,
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub median_tokens: Option<u64>,
    /// `merges` has reached `min_sample`.
    pub counts: bool,
}
}

wire! {
/// One task-class comparison between Crew merges and recorded local non-crew merges.
pub struct AutopilotCrewVsSoloRow {
    pub task_class: String,
    pub crew: AutopilotSideSummary,
    pub solo: AutopilotSideSummary,
    pub summary: String,
}
}

wire! {
/// Solo baseline status and comparison rows over the window (issue #2744).
/// Reads only recorded local non-crew merges; requires `min_sample` (10) in the window.
pub struct AutopilotSoloBaseline {
    pub recorded_merges: u32,
    pub min_sample: u32,
    pub ready: bool,
    pub solo_total: AutopilotSideSummary,
    pub rows: Vec<AutopilotCrewVsSoloRow>,
}
}

wire! {
/// The trust record the risk score reads: revert and rework rates by area and by engine, reviewer numbers
/// and finding precision, and the crew-versus-solo baseline from recorded local non-crew merges over the window,
/// on this device.
pub struct AutopilotTrust {
    pub window_days: u32,
    pub min_sample: u32,
    pub high_revert_permille: u32,
    pub total: AutopilotRate,
    pub areas: Vec<AutopilotRateRow>,
    pub engines: Vec<AutopilotRateRow>,
    /// The reviewer numbers (slice 4g): for each engine whose review lanes read a merge, the merges it read and how many of them
    /// were reverted.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<AutopilotRateRow>>")]
    pub reviewers: Vec<AutopilotRateRow>,
    /// Per-finding reviewer precision over the window (issue #2744): findings decided by `finding_check`,
    /// confirmed vs unconfirmed, showing "too few for a rate" below `min_sample`.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<AutopilotReviewerPrecision>>")]
    pub reviewer_precision: Vec<AutopilotReviewerPrecision>,
    /// Crew-versus-solo baseline over the window (issue #2744), built only from recorded local non-crew merges.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub solo_baseline: Option<AutopilotSoloBaseline>,
    /// The circuit breaker lowers an area from Full to On, and the merge gate reads it (slice 4j). Areas start on On and earn Full after clean merges.
    pub autonomy_by_area: bool,
    pub truncated: bool,
}
}

wire! {
/// Why a merge has the risk it has, with the sample sizes the score read.
pub struct AutopilotRiskReport {
    pub task_id: String,
    /// `queued`, `blocked`, `waiting`, `merging`, `rejected` or `merged`.
    pub state: String,
    pub risk: AutopilotRisk,
    pub reasons: Vec<String>,
    pub samples: Vec<String>,
    pub areas: Vec<String>,
    pub engine: String,
    pub files: u32,
    pub lines: u32,
    pub mode: String,
    /// Why it is held or blocked, when it is.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub note: Option<String>,
    /// What the score does not measure.
    pub not_measured: Vec<String>,
    /// The mode each touched area is on, with the record behind it (slice 4j, enforcement).
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<AutopilotAreaMode>>")]
    pub area_modes: Vec<AutopilotAreaMode>,
}
}

wire! {
/// One area a merge touched and the mode it is on, with a sentence naming the record: "Area web/app is on On: 2 reverts in 14 days · 9 merges".
pub struct AutopilotAreaMode {
    /// The area, scrubbed for display.
    pub area: String,
    /// The mode the merge gate reads for the area: the lower of the ceiling and what the area's record or a person's override allows.
    pub mode: AutopilotMode,
    pub line: String,
}
}

mod areas;
mod log;
mod queue;
mod review;

pub use areas::*;
pub use log::*;
pub use queue::*;
pub use review::*;
