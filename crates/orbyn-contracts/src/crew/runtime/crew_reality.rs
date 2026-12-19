//! Parallel Reality Testing wire types (Phase 5).
//! Every candidate runs against a shared frozen `base_revision`, shared `fixture_digest`,
//! and explicit evaluation criteria. Candidates stay isolated in their own branches/worktrees
//! until normal review, and are never selected merely by AI preference.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
pub enum RealityRunStatus {
    Proposed,
    Running,
    Compared,
    NoWinner,
    Inconclusive,
    Cancelled,
}
}

impl RealityRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Running => "running",
            Self::Compared => "compared",
            Self::NoWinner => "no_winner",
            Self::Inconclusive => "inconclusive",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "proposed" => Some(Self::Proposed),
            "running" => Some(Self::Running),
            "compared" => Some(Self::Compared),
            "no_winner" => Some(Self::NoWinner),
            "inconclusive" => Some(Self::Inconclusive),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

wire_enum! {
pub enum RealityCandidateStatus {
    Queued,
    Running,
    Passed,
    Failed,
    TimedOut,
    Cancelled,
}
}

impl RealityCandidateStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "queued" => Some(Self::Queued),
            "running" => Some(Self::Running),
            "passed" => Some(Self::Passed),
            "failed" => Some(Self::Failed),
            "timed_out" => Some(Self::TimedOut),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Passed | Self::Failed | Self::TimedOut | Self::Cancelled
        )
    }
}

wire! {
#[derive(Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RealityEvaluationCriteria {
    #[serde(default)]
    pub require_offline_compatible: bool,
    #[serde(default)]
    pub require_accessibility_passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub max_latency_p95_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub max_memory_peak_mb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub primary_metric: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RealityCandidateSpec {
    pub label: String,
    pub worktree_branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub worktree_path: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewRealityCandidate {
    pub id: String,
    pub run_id: String,
    pub project_id: String,
    pub label: String,
    pub worktree_branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub worktree_path: Option<String>,
    pub status: RealityCandidateStatus,
    pub functional_passed: bool,
    pub existing_tests_passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub latency_p95_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub memory_peak_mb: Option<u32>,
    pub migration_compatible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub offline_compatible: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility_passed: Option<bool>,
    pub security_passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_uri: Option<String>,
    pub metrics: BTreeMap<String, f64>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewRealityRun {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub requirement: String,
    pub base_revision: String,
    pub fixture_digest: String,
    pub criteria: RealityEvaluationCriteria,
    pub time_budget_secs: u32,
    pub spend_budget_cents: u32,
    pub status: RealityRunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub winning_candidate_id: Option<String>,
    pub trade_off_summary: String,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub candidates: Vec<CrewRealityCandidate>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartRealityRunRequest {
    pub title: String,
    pub requirement: String,
    pub base_revision: String,
    pub fixture_digest: String,
    #[serde(default)]
    pub criteria: RealityEvaluationCriteria,
    pub time_budget_secs: u32,
    pub spend_budget_cents: u32,
    pub candidates: Vec<RealityCandidateSpec>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordCandidateEvaluationRequest {
    pub candidate_id: String,
    pub base_revision: String,
    pub fixture_digest: String,
    pub status: RealityCandidateStatus,
    pub functional_passed: bool,
    pub existing_tests_passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub latency_p95_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub memory_peak_mb: Option<u32>,
    pub migration_compatible: bool,
    pub offline_compatible: bool,
    pub accessibility_passed: bool,
    pub security_passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_uri: Option<String>,
    #[serde(default)]
    pub metrics: BTreeMap<String, f64>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewRealityProject {
    pub project_id: String,
    pub runs: Vec<CrewRealityRun>,
}
}

wire! {
/// One explicit entry of the one-to-one comparison-candidate to Reality-candidate map.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RealityCandidateMap {
    pub comparison_candidate_id: String,
    pub reality_candidate_id: String,
}
}

wire! {
/// Binds a settled Counterexamples comparison to a proposed Reality run.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BindRealityComparisonRequest {
    pub comparison_id: String,
    pub candidate_map: Vec<RealityCandidateMap>,
}
}

wire! {
/// One independent gate command a person configured for the verifier. Never a shell.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GateCommand {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cwd: Option<String>,
    pub timeout_secs: u64,
}
}

wire! {
/// Optional numeric metric command for independent gates.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GateMetricsCommand {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cwd: Option<String>,
    pub timeout_secs: u64,
}
}

wire! {
/// Person-configured independent gate commands, run at each bound candidate's exact commit/tree.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GateProfile {
    pub unmetered: bool,
    pub tests: GateCommand,
    pub migration: GateCommand,
    pub security: GateCommand,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub offline: Option<GateCommand>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accessibility: Option<GateCommand>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub metrics: Option<GateMetricsCommand>,
}
}

wire! {
/// Imports a bound comparison's trusted measurements into a Reality run. An optional
/// person-configured gate profile runs the independent verifier before preparation.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportRealityMeasurementsRequest {
    pub comparison_id: String,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gate_profile: Option<GateProfile>,
}
}

wire_enum! {
/// Where a comparison-to-Reality binding stands: bound or ready for import.
pub enum RealityBindingState {
    Bound,
    Ready,
}
}

wire! {
/// The bounded binding summary a Person screen reads; raw receipts stay Core-owned.
#[serde(rename_all = "camelCase")]
pub struct RealityBindingSummary {
    pub comparison_id: String,
    pub reality_run_id: String,
    pub state: RealityBindingState,
    pub binding_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_digest: Option<String>,
    pub updated_at: String,
}
}
