//! Wire DTOs for the Architectural Intent Debugger (read-only decision analysis).
//! Never mutates or supersedes decisions; `human_amendment_required` is always `true`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Epistemic classification for rationale, premises, and consumer obligations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum IntentEpistemicStatus {
    DocumentedFact,
    MeasuredObservation,
    Hypothesis,
    Unknown,
}

/// Revision-pinned source citation backing a rationale, premise, or obligation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct IntentSourceCitation {
    pub revision: String,
    pub reference: String,
    pub excerpt: String,
}

/// Original or observed constraint threshold or condition attached to a premise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum IntentConstraintValue {
    #[serde(rename_all = "camelCase")]
    Limit {
        metric: String,
        #[ts(type = "number")]
        value: u64,
        unit: String,
        upper_bound: bool,
    },
    #[serde(rename_all = "camelCase")]
    Condition { statement: String },
}

/// Caller-supplied premise and observed state for read-only intent debugging.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct IntentDebugPremiseInput {
    pub id: String,
    pub description: String,
    pub original_constraint: IntentConstraintValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub observed_constraint: Option<IntentConstraintValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub citation: Option<IntentSourceCitation>,
}

/// Caller-supplied consumer obligation (documented or undocumented) to evaluate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct IntentDebugConsumerInput {
    pub consumer_id: String,
    pub requirement: String,
    pub documented: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub citation: Option<IntentSourceCitation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub check_id: Option<String>,
}

/// Workload stress mode under which an observation was measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum IntentWorkloadMode {
    OriginalConstraint,
    RelaxedConstraint,
    DisconnectedOffline,
}

/// Whether the measured workload ran with or without the decision active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum IntentDecisionArm {
    WithDecision,
    WithoutDecision,
}

/// Measured workload observation for a consumer check under a specific mode and arm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct IntentDebugObservationInput {
    pub consumer_id: String,
    pub check_id: String,
    pub mode: IntentWorkloadMode,
    pub arm: IntentDecisionArm,
    pub passed: bool,
    pub detail: String,
}

/// Request payload for `POST /api/crew/projects/{id}/decisions/{decision_id}/intent-debug`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct IntentDebugRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_revision: Option<String>,
    #[serde(default)]
    pub premises: Vec<IntentDebugPremiseInput>,
    #[serde(default)]
    pub consumer_obligations: Vec<IntentDebugConsumerInput>,
    #[serde(default)]
    pub observations: Vec<IntentDebugObservationInput>,
}

/// Evaluation status for an original decision premise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum IntentPremiseStatus {
    Holds,
    Obsolete,
    Unknown,
}

/// Verdict for one evaluated decision premise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct IntentPremiseVerdict {
    pub premise_id: String,
    pub status: IntentPremiseStatus,
    pub epistemic: IntentEpistemicStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub citation: Option<IntentSourceCitation>,
    pub reason: String,
}

/// Evaluation status for a consumer obligation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum IntentObligationStatus {
    Blocking,
    Satisfied,
    UnknownUnverified,
}

/// Verdict for one evaluated consumer obligation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct IntentObligationVerdict {
    pub consumer_id: String,
    pub status: IntentObligationStatus,
    pub epistemic: IntentEpistemicStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub citation: Option<IntentSourceCitation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub check_id: Option<String>,
    pub failing_modes: Vec<IntentWorkloadMode>,
    pub reason: String,
}

/// Read-only advisory assessment of whether human review for amendment/removal is warranted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum IntentRemovalAssessment {
    BlockedByObligations,
    UncertainMissingEvidence,
    CandidateForHumanReview,
}

/// Read-only report returned by `POST /api/crew/projects/{id}/decisions/{decision_id}/intent-debug`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct IntentDebugReport {
    pub decision_id: String,
    pub revision: String,
    pub rationale_status: IntentEpistemicStatus,
    pub rationale_summary: String,
    pub verdict: String,
    pub removal_assessment: IntentRemovalAssessment,
    pub premise_verdicts: Vec<IntentPremiseVerdict>,
    pub remaining_obligations: Vec<IntentObligationVerdict>,
    pub unknown_consumers: Vec<IntentObligationVerdict>,
    pub human_amendment_required: bool,
    pub provenance_citations: Vec<IntentSourceCitation>,
    #[serde(default)]
    pub auto_discovered_sources: Vec<String>,
}
