//! Findings, repair ownership, person decisions and the project view.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::comparison::CounterexampleComparisonView;
use super::run::{
    Confidence, CounterexampleRun, CounterexampleSample, ReducedFailure, ViolationKind,
};
use super::runner::RunnerCapabilities;
use super::scenario::CounterexampleScenario;

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FindingState {
    /// Reproducible failure; no repair owner assigned yet.
    Open,
    /// One repair owner and a different independent verifier are assigned; the Person `verify` route
    /// records a verdict from a passing run of the same scenario version finished after the assignment.
    Assigned,
    /// The repair was delivered and is being verified.
    Verifying,
    Verified,
    /// The failure was already on the base; it is labelled, not attributed to a bot.
    PreExisting,
    /// Repeated repairs did not resolve it, or the difference is a product decision for the person.
    Escalated,
    Dismissed,
    /// A relevant input changed; the finding must be replayed before it can be trusted again.
    Stale,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepairAssignment {
    /// The one bot responsible for the repair.
    pub owner_bot_id: String,
    /// A different bot or lane that verifies independently; never the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub verifier_bot_id: Option<String>,
    /// The Crew task created for the repair, when one was linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub task_id: Option<String>,
    /// The independent verifier task queued for the current repair cycle, when one was dispatched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub verifier_task_id: Option<String>,
    /// True once the automated verification run for the current verifier task was claimed, so a
    /// repeated task-settled signal cannot start a second check.
    #[serde(default)]
    pub verification_started: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
    pub assigned_at: String,
}
}

wire! {
/// The independent verifier's recorded check of one repair cycle. A passing verdict needs a
/// passing run of the same scenario version and a passing run of an unseen timing variation,
/// both finished after the repair was assigned.
#[serde(rename_all = "camelCase")]
pub struct FindingVerification {
    /// The independent verifier bot that owned this check.
    pub verifier_bot_id: String,
    /// The verifier bot task that was dispatched for this check, when one was queued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub task_id: Option<String>,
    /// The run of the unchanged scenario version, when one finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub run_id: Option<String>,
    /// The run of the unseen timing variation over the same scenario version, when one finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub variation_run_id: Option<String>,
    pub passed: bool,
    pub recorded_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleFinding {
    pub id: String,
    pub project_id: String,
    pub scenario_id: String,
    pub scenario_version: u32,
    /// The scenario digest the finding's run was admitted for.
    pub scenario_digest: String,
    pub run_id: String,
    /// Stable identity digest of this finding (project, scenario version and scenario digest, not a
    /// run); a person's decision or verification names it so a conflicting action is refused.
    pub digest: String,
    pub title: String,
    pub state: FindingState,
    pub confidence: Confidence,
    pub violation: ViolationKind,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub earliest: Option<CounterexampleSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reduced: Option<ReducedFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub assignment: Option<RepairAssignment>,
    /// The latest independent verification check recorded for this finding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub verification: Option<FindingVerification>,
    /// Failed repair cycles observed for this finding; the loop guard escalates at the configured limit.
    pub attempts: u32,
    pub source_revision: String,
    /// The Chief thread that shows the finding inline, when the run belonged to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssignRepairRequest {
    pub owner_bot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub verifier_bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindingDecision {
    /// Digest of the finding version the person acted on.
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindingVerdict {
    /// Digest of the finding version checked.
    pub digest: String,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub run_id: Option<String>,
    /// Optional unseen-variation run that also passed (or failed); validated when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub variation_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleRunnerStatus {
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub capabilities: Option<RunnerCapabilities>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleProject {
    pub enabled: bool,
    pub runner: CounterexampleRunnerStatus,
    pub scenarios: Vec<CounterexampleScenario>,
    pub runs: Vec<CounterexampleRun>,
    pub findings: Vec<CounterexampleFinding>,
    /// Newest first. Each carries its current freshness and what the person may do now.
    #[serde(default)]
    pub comparisons: Vec<CounterexampleComparisonView>,
}
}
