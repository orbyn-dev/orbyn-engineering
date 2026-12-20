//! Runs, observed samples, reports and evidence records.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::runner::RunnerIdentity;
use super::scenario::{CounterexampleFixture, ScenarioCache, ScenarioStep};

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ScheduleOutcome {
    Pass,
    Fail,
    Inconclusive,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ViolationKind {
    /// The visible detail disagrees with the selected item outside a loading transition, or the
    /// requested item never became the visible detail and body.
    DetailMismatch,
    /// A visible body belongs to a different item than the detail heading, or appears with no heading.
    BodyMismatch,
    /// An enabled action targets another item, is enabled with no heading, or is enabled on the
    /// previous item while another row is selected.
    ActionMismatch,
    /// The requested item never appeared as the visible detail and body (an empty page fails).
    NotCompleted,
    ObserverMissing,
    FixtureError,
    TimedOut,
}
}

wire! {
/// One observed frame. `selected` is the selected row's synthetic key; `detail`, `body` and
/// `actions` identify what the visible detail heading, body and ENABLED actions belong to.
/// A loading frame may omit detail/body/actions (a blank panel), or show the previous item
/// clearly labeled with its own heading and no enabled actions; it passes only when no
/// mismatched content is shown. A blank panel must reach the requested content to pass.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CounterexampleSample {
    pub seq: u32,
    #[ts(type = "number")]
    pub t_ms: u64,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub body: Option<String>,
    #[serde(default)]
    pub actions: Vec<String>,
    pub loading: bool,
    pub completed: bool,
    /// True when the observer took this frame at a DOM-mutation boundary rather than an
    /// animation-frame boundary; persisted with the sample as evidence provenance.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub mutation_boundary: bool,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct ScheduleSummary {
    pub id: u32,
    pub label: String,
    pub cache: ScenarioCache,
    /// Item keys in the order their replies are released.
    pub reply_order: Vec<String>,
    pub steps: u32,
    pub outcome: ScheduleOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub violation: Option<ViolationKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub earliest: Option<CounterexampleSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    pub samples: u32,
    #[ts(type = "number")]
    pub duration_ms: u64,
    pub completed: bool,
}
}

wire! {
/// How strongly the evidence supports the reported failure.
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    /// The reduced sequence failed on all fresh repeats.
    Repeatable,
    /// Some fresh repeats failed and some passed; not a confirmed finding.
    Unstable,
    /// No failure or no usable observation; never a pass.
    Inconclusive,
}
}

wire! {
/// The smallest failing sequence found within the run's reduction budget.
#[serde(rename_all = "camelCase")]
pub struct ReducedFailure {
    pub steps: Vec<ScenarioStep>,
    pub reply_order: Vec<String>,
    pub cache: ScenarioCache,
    pub repeats: u32,
    pub failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub earliest: Option<CounterexampleSample>,
    /// Violation class of the same fresh repeat that produced `earliest` and `timeline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub violation: Option<ViolationKind>,
    /// The observed redacted frames of the first failing fresh repeat, bounded; the inline replay
    /// plays these recorded states rather than inventing frames.
    #[serde(default)]
    pub timeline: Vec<CounterexampleSample>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleRunReport {
    pub schedules_planned: u32,
    pub schedules_run: u32,
    pub results: Vec<ScheduleSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reduced: Option<ReducedFailure>,
    pub confidence: Confidence,
    #[ts(type = "number")]
    pub budget_ms: u64,
    #[ts(type = "number")]
    pub elapsed_ms: u64,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RunStatus {
    Proposed,
    Running,
    Passed,
    Failed,
    Inconclusive,
    Stale,
    Cancelled,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleRun {
    pub id: String,
    pub project_id: String,
    pub scenario_id: String,
    pub scenario_version: u32,
    /// The scenario digest the run was admitted for.
    pub digest: String,
    pub fixture: CounterexampleFixture,
    pub fixture_digest: String,
    /// The app revision checked when the run was admitted (`git rev-parse HEAD`, or `runner` when no checkout applies).
    pub revision: String,
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub report: Option<CounterexampleRunReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub runner: Option<RunnerIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub finished_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
}
