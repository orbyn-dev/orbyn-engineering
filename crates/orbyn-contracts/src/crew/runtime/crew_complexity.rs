//! Wire types for read-only Reality complexity reduction evaluation (Part 2 of #6034).
//! Every evaluation preserves `human_adoption_required: true` and never auto-adopts candidates.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Tri-state evidence verdict for an evaluated property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum PropertyVerdict {
    Passed,
    Failed,
    Unknown,
}

/// Deterministic anti-gaming verdict for a single Reality complexity candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum RealityComplexityOutcome {
    RecommendedForHumanAdoption,
    UncertainKeepBaseline,
    InconclusiveMissingEvidence,
    Rejected,
}

/// Optional per-candidate deterministic check evidence supplied to complexity evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct RealityComplexityMeasuredCheck {
    /// Matches candidate `id`, `worktreeBranch`, or `label` on the Reality run.
    pub candidate: String,
    pub functional_passed: bool,
    pub cancellation_passed: bool,
    #[serde(default)]
    pub checks_disagreed: bool,
    #[serde(default)]
    pub coverage_complete: bool,
    #[ts(type = "number")]
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub timeout_budget_ms: Option<u64>,
    #[serde(default)]
    pub failed_checks: Vec<String>,
}

/// Read-only request to evaluate complexity reduction across isolated candidates of a Reality run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct RealityComplexityRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub min_decision_reduction_pct: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub candidate_branches: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub touched_paths: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub measured_checks: Option<Vec<RealityComplexityMeasuredCheck>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub budget_ms: Option<u64>,
}

/// Per-candidate structural complexity measurements and anti-gaming verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct RealityComplexityCandidateReport {
    pub candidate_id: String,
    pub label: String,
    pub worktree_branch: String,
    /// Total decision points across primary units and extracted helpers.
    pub total_decision_points: u32,
    pub primary_decision_points: u32,
    pub helper_decision_points: u32,
    pub max_nesting_depth: u32,
    pub non_blank_lines: u32,
    pub reduction_permille: i32,
    pub added_dependencies: Vec<String>,
    pub checks_preserved: bool,
    pub unknown_properties: Vec<String>,
    pub functional_verdict: PropertyVerdict,
    pub cancellation_verdict: PropertyVerdict,
    pub coverage_verdict: PropertyVerdict,
    pub performance_verdict: PropertyVerdict,
    pub outcome: RealityComplexityOutcome,
    pub rejection_reasons: Vec<String>,
    pub rationale: String,
}

/// Deterministic, read-only complexity comparison report for a Reality run.
/// Never auto-adopts any candidate: `humanAdoptionRequired` is always `true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct RealityComplexityReport {
    pub run_id: String,
    pub baseline_decision_points: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub recommended_candidate: Option<String>,
    pub candidates: Vec<RealityComplexityCandidateReport>,
    pub human_adoption_required: bool,
    pub summary: String,
}
