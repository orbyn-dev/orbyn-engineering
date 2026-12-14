//! Autopilot area circuit-breaker state, history, thresholds, and override contracts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::AutopilotMode;

wire_enum! {
/// Where an area stands under the circuit breaker. `earning` (started on On, earning Full), `demoted` (just lowered, nothing clean yet),
/// `recovering` (lowered, the way back in progress) and `criteria_met` (the way back is met; it returns at the next merge) are read by the merge gate.
pub enum AutopilotAreaState {
    Earning,
    Follows,
    Demoted,
    Recovering,
    CriteriaMet,
    NotEnoughData,
    CeilingLower,
    Overridden,
}
}

wire! {
/// The record the breaker reads for one area: merges made in the window, how many of them were reverted, and confirmed escapes.
pub struct AutopilotAreaRecord {
    pub merges: u32,
    pub reverts: u32,
    /// Confirmed escapes in the window, when counted.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub escapes: Option<u32>,
    pub window_days: u32,
}
}

wire! {
/// Progress toward earning Full for an area that started on On.
pub struct AutopilotAreaPromotion {
    pub clean_merges: u32,
    pub merges_needed: u32,
    pub window_days: u32,
    pub total_merges: u32,
}
}

wire! {
/// What a lowered area still needs to return to its ceiling: days without a revert and merges since, none reverted.
pub struct AutopilotAreaRecovery {
    pub clean_days: u32,
    pub days_needed: u32,
    pub merges: u32,
    pub merges_needed: u32,
}
}

wire! {
/// A person's override of an area: `keep_ceiling` ignores the breaker's lowering, `off` makes every merge in the area wait.
pub struct AutopilotAreaOverride {
    /// `keep_ceiling` or `off`.
    pub choice: String,
    #[ts(type = "number")]
    pub at: i64,
}
}

wire! {
/// One area of a project: the ceiling, what the breaker would make of it now, and why, in a sentence.
pub struct AutopilotAreaRow {
    /// The first two folders of the paths merges touched, or the first one, or the file at the root, scrubbed for display.
    pub area: String,
    /// The area as stored: the name to pass as `area` to the history route.
    pub area_key: String,
    pub ceiling: AutopilotMode,
    /// The mode the merge gate reads for the area, before the crew's own mode is applied.
    pub now: AutopilotMode,
    pub state: AutopilotAreaState,
    pub line: String,
    /// When the breaker lowered the area, for `demoted`, `recovering` and `criteria_met`.
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub since: Option<i64>,
    pub record: AutopilotAreaRecord,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub recovery: Option<AutopilotAreaRecovery>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub promotion: Option<AutopilotAreaPromotion>,
    #[serde(default, rename = "override")]
    #[ts(optional = nullable)]
    pub person_override: Option<AutopilotAreaOverride>,
}
}

wire! {
/// The areas of one project under the circuit breaker (slice 4j). Read-only; the thresholds are proposed.
pub struct AutopilotAreas {
    pub project: String,
    /// The repository's mode, else the default, else `full`: the most the breaker can lower from.
    pub ceiling: AutopilotMode,
    #[ts(type = "number")]
    pub as_of: i64,
    /// True: the merge gate reads each area's mode.
    pub enforced: bool,
    pub total: u32,
    pub rows: Vec<AutopilotAreaRow>,
}
}

wire! {
/// One row of an area's trail, newest first.
pub struct AutopilotAreaEvent {
    #[ts(type = "number")]
    pub id: i64,
    /// `promoted`, `demoted`, `recovery_reset`, `restored`, `override_set` or `override_cleared`.
    pub kind: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub from_mode: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub to_mode: Option<String>,
    /// `breaker` or `person`.
    pub decided_by: String,
    /// The revert commit, `promote:<merge id>`, `escape:<id>`, `comment:<merge id>`, `restore:<recovery start>` or `person:<audit id>`.
    pub cause: String,
    pub record: AutopilotAreaRecord,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    #[ts(type = "number")]
    pub at: i64,
}
}

wire! {
/// The trail of one area.
pub struct AutopilotAreaHistory {
    pub project: String,
    pub area: String,
    pub events: Vec<AutopilotAreaEvent>,
    /// More rows exist than listed.
    pub truncated: bool,
}
}

wire! {
/// The breaker's constants, served as they are. They are Engineering's proposal, not yet confirmed.
pub struct AutopilotThresholds {
    pub window_days: u32,
    /// Merges the window needs before the breaker decides anything.
    pub min_merges: u32,
    /// Reverted merges in the window that lower an area.
    pub trip_reverts: u32,
    /// Days without a revert before a lowered area can return.
    pub recovery_days: u32,
    /// Merges since the lowering, none reverted, before it can return.
    pub recovery_merges: u32,
    /// Rolling window for earning Full from On.
    #[serde(default)]
    pub promote_window_days: u32,
    /// Consecutive clean merges in the promote window needed to earn Full.
    #[serde(default)]
    pub promote_merges: u32,
    pub proposed: bool,
}
}

wire! {
/// The record a person saw when they chose: the merges and reverts in the window and when the breaker lowered the area. A choice made
/// on an old record is refused with `stale`.
pub struct AutopilotAreaSeen {
    pub merges: u32,
    pub reverts: u32,
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub tripped_at: Option<i64>,
}
}

wire! {
/// A person's override of one area. Never raises the mode above the ceiling.
pub struct AutopilotAreaOverrideBody {
    pub project: String,
    /// The area as stored (`area_key` of the areas read).
    pub area: String,
    /// `keep_ceiling` or `off`.
    pub choice: String,
    /// Must be true: the person read what the choice does.
    pub acknowledged: bool,
    pub seen: AutopilotAreaSeen,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
}
}

wire! {
/// A person's return of one area to following the record.
pub struct AutopilotAreaFollowBody {
    pub project: String,
    pub area: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub seen: Option<AutopilotAreaSeen>,
}
}

wire! {
/// One change of an area's mode in a digest window.
pub struct AutopilotAreaChanged {
    pub project: String,
    pub area: String,
    /// `demoted`, `restored`, `override_set` or `override_cleared`.
    pub kind: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub from_mode: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub to_mode: Option<String>,
    /// `breaker` or `person`.
    pub decided_by: String,
    #[ts(type = "number")]
    pub at: i64,
}
}
