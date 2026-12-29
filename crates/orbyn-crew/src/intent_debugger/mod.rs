//! Pure, deterministic, IO-free Architectural Intent Debugger engine.

use serde::{Deserialize, Serialize};
use std::fmt;

mod analyze;
#[cfg(test)]
mod tests;

pub use analyze::{investigate_decision, validate_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EpistemicKind {
    DocumentedFact,
    MeasuredObservation,
    Hypothesis,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceCitation {
    pub revision: String,
    pub reference: String,
    pub excerpt: String,
}

impl SourceCitation {
    pub fn validate(&self) -> Result<(), IntentDebugError> {
        validate_text("citation.revision", &self.revision)?;
        validate_text("citation.reference", &self.reference)?;
        validate_text("citation.excerpt", &self.excerpt)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConstraintValue {
    Limit(String, u64, String, bool),
    Condition(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionPremise {
    pub id: String,
    pub description: String,
    pub original_constraint: ConstraintValue,
    #[serde(default)]
    pub observed_constraint: Option<ConstraintValue>,
    #[serde(default)]
    pub citation: Option<SourceCitation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PremiseStatus {
    Holds,
    Obsolete,
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConsumerObligation {
    pub consumer_id: String,
    pub requirement: String,
    pub documented: bool,
    #[serde(default)]
    pub citation: Option<SourceCitation>,
    #[serde(default)]
    pub check_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ObligationStatus {
    Blocking,
    Satisfied,
    UnknownUnverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkloadMode {
    OriginalConstraint,
    RelaxedConstraint,
    DisconnectedOffline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DecisionArm {
    WithDecision,
    WithoutDecision,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkloadObservation {
    pub decision_id: String,
    pub revision: String,
    pub consumer_id: String,
    pub check_id: String,
    pub mode: WorkloadMode,
    pub arm: DecisionArm,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionRecord {
    pub decision_id: String,
    pub revision: String,
    pub rationale: String,
    #[serde(default)]
    pub source_citation: Option<SourceCitation>,
    pub premises: Vec<DecisionPremise>,
    pub consumers: Vec<ConsumerObligation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PremiseFinding {
    pub premise_id: String,
    pub status: PremiseStatus,
    pub epistemic: EpistemicKind,
    pub citation: Option<SourceCitation>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ObligationFinding {
    pub consumer_id: String,
    pub status: ObligationStatus,
    pub epistemic: EpistemicKind,
    pub citation: Option<SourceCitation>,
    pub check_id: Option<String>,
    pub failing_modes: Vec<WorkloadMode>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ObservationTrace {
    pub observation: WorkloadObservation,
    pub epistemic: EpistemicKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemovalAssessment {
    BlockedByObligations,
    UncertainMissingEvidence,
    CandidateForHumanReview,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IntentDebugReport {
    pub decision_id: String,
    pub revision: String,
    pub human_amendment_required: bool,
    pub rationale_epistemic: EpistemicKind,
    pub rationale_summary: String,
    pub verdict: String,
    pub removal_assessment: RemovalAssessment,
    pub premise_findings: Vec<PremiseFinding>,
    pub obligation_findings: Vec<ObligationFinding>,
    pub traced_observations: Vec<ObservationTrace>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentDebugError(pub String);

impl fmt::Display for IntentDebugError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for IntentDebugError {}
