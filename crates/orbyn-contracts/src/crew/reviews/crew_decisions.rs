//! Living Engineering Memory (Decision Continuity) and per-run skill read-proof telemetry.
//! All mutations are person-owned; injected decision facts are structured data only.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
pub enum DecisionLifecycleState {
    Recorded,
    Applicable,
    Challenged,
    Contradicted,
    Superseded,
    Revalidated,
}
}

impl DecisionLifecycleState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recorded => "recorded",
            Self::Applicable => "applicable",
            Self::Challenged => "challenged",
            Self::Contradicted => "contradicted",
            Self::Superseded => "superseded",
            Self::Revalidated => "revalidated",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "recorded" => Some(Self::Recorded),
            "applicable" => Some(Self::Applicable),
            "challenged" => Some(Self::Challenged),
            "contradicted" => Some(Self::Contradicted),
            "superseded" => Some(Self::Superseded),
            "revalidated" => Some(Self::Revalidated),
            _ => None,
        }
    }
}

wire_enum! {
pub enum DecisionScopeKind {
    SettingKey,
    RepoPath,
    PathGlob,
    SemSymbol,
    DesignFrame,
    Dependency,
}
}

impl DecisionScopeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SettingKey => "setting_key",
            Self::RepoPath => "repo_path",
            Self::PathGlob => "path_glob",
            Self::SemSymbol => "sem_symbol",
            Self::DesignFrame => "design_frame",
            Self::Dependency => "dependency",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "setting_key" => Some(Self::SettingKey),
            "repo_path" => Some(Self::RepoPath),
            "path_glob" => Some(Self::PathGlob),
            "sem_symbol" => Some(Self::SemSymbol),
            "design_frame" => Some(Self::DesignFrame),
            "dependency" => Some(Self::Dependency),
            _ => None,
        }
    }
}

wire_enum! {
pub enum DecisionEvidenceResult {
    Pass,
    Fail,
    Unknown,
}
}

impl DecisionEvidenceResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "pass" => Some(Self::Pass),
            "fail" => Some(Self::Fail),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

wire_enum! {
pub enum DecisionSourceKind {
    FuturesExperiment,
    TeamDecision,
    AdrImport,
    PersonDirect,
    /// A person's answer to a Counterexamples four-version comparison question; source_ref_id
    /// names the comparison and origin_revision binds the compared revision.
    CounterexampleComparison,
}
}

impl DecisionSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FuturesExperiment => "futures_experiment",
            Self::TeamDecision => "team_decision",
            Self::AdrImport => "adr_import",
            Self::PersonDirect => "person_direct",
            Self::CounterexampleComparison => "counterexample_comparison",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "futures_experiment" => Some(Self::FuturesExperiment),
            "team_decision" => Some(Self::TeamDecision),
            "adr_import" => Some(Self::AdrImport),
            "person_direct" => Some(Self::PersonDirect),
            "counterexample_comparison" => Some(Self::CounterexampleComparison),
            _ => None,
        }
    }
}

wire_enum! {
pub enum DecisionEvidenceCheckKind {
    FuturesReplay,
    ProjectTest,
    ReviewVerdict,
    DesignCheck,
    WatchObservation,
    /// A recorded four-version Counterexamples comparison paired replay bound to its compared
    /// revision and comparison digest.
    CounterexampleComparison,
}
}

impl DecisionEvidenceCheckKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FuturesReplay => "futures_replay",
            Self::ProjectTest => "project_test",
            Self::ReviewVerdict => "review_verdict",
            Self::DesignCheck => "design_check",
            Self::WatchObservation => "watch_observation",
            Self::CounterexampleComparison => "counterexample_comparison",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "futures_replay" => Some(Self::FuturesReplay),
            "project_test" => Some(Self::ProjectTest),
            "review_verdict" => Some(Self::ReviewVerdict),
            "design_check" => Some(Self::DesignCheck),
            "watch_observation" => Some(Self::WatchObservation),
            "counterexample_comparison" => Some(Self::CounterexampleComparison),
            _ => None,
        }
    }
}

wire_enum! {
pub enum DecisionSaveKind {
    ProjectRule,
    Example,
}
}

wire_enum! {
pub enum SkillReadState {
    VerifiedMcp,
    /// An authenticated MCP read whose response was capped: only part of the file was
    /// delivered. Never a full-delivery badge.
    PartialMcp,
    VerifiedFs,
    Unobserved,
    Unavailable,
}
}

impl SkillReadState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VerifiedMcp => "verified_mcp",
            Self::PartialMcp => "partial_mcp",
            Self::VerifiedFs => "verified_fs",
            Self::Unobserved => "unobserved",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "verified_mcp" => Some(Self::VerifiedMcp),
            "partial_mcp" => Some(Self::PartialMcp),
            "verified_fs" => Some(Self::VerifiedFs),
            "unobserved" => Some(Self::Unobserved),
            "unavailable" => Some(Self::Unavailable),
            _ => None,
        }
    }
}

wire_enum! {
pub enum SkillSatisfiedState {
    Verified,
    Failed,
    Unknown,
    Waived,
}
}

impl SkillSatisfiedState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
            Self::Waived => "waived",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "verified" => Some(Self::Verified),
            "failed" => Some(Self::Failed),
            "unknown" => Some(Self::Unknown),
            "waived" => Some(Self::Waived),
            _ => None,
        }
    }
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewRunSkillLedgerEntry {
    pub id: String,
    pub run_id: String,
    pub project_id: String,
    pub skill_name: String,
    pub skill_revision: String,
    pub selection_reason: String,
    pub delivery_route: String,
    pub observed_read_state: SkillReadState,
    pub obligations: Vec<String>,
    pub satisfied_state: SkillSatisfiedState,
    pub recorded_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewDecisionScope {
    pub id: String,
    pub decision_version_id: String,
    pub scope_kind: DecisionScopeKind,
    pub scope_value: String,
    pub created_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CrewDecisionScopeInput {
    pub scope_kind: DecisionScopeKind,
    pub scope_value: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewDecisionEvidence {
    pub id: String,
    pub decision_version_id: String,
    pub check_id: String,
    pub check_kind: DecisionEvidenceCheckKind,
    pub tested_revision: String,
    pub config_digest: String,
    pub result: DecisionEvidenceResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_uri: Option<String>,
    pub recorded_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewDecisionVersion {
    pub id: String,
    pub decision_id: String,
    pub version_num: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub predecessor_version_id: Option<String>,
    pub rule_summary: String,
    pub choice_kind: String,
    pub rationale: String,
    pub assumptions: Vec<String>,
    pub invalidation_conditions: Vec<String>,
    pub lifecycle_state: DecisionLifecycleState,
    pub source_kind: DecisionSourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_ref_id: Option<String>,
    pub origin_revision: String,
    pub approved_by: String,
    pub created_at: String,
    pub scopes: Vec<CrewDecisionScope>,
    pub evidence: Vec<CrewDecisionEvidence>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewDecision {
    pub id: String,
    pub project_id: String,
    pub domain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub setting_key: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub current_version_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub current_version: Option<CrewDecisionVersion>,
    pub versions: Vec<CrewDecisionVersion>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub deleted_at: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewDecisionMatch {
    pub decision_id: String,
    pub version_id: String,
    pub domain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub setting_key: Option<String>,
    pub title: String,
    pub rule_summary: String,
    pub choice_kind: String,
    pub lifecycle_state: DecisionLifecycleState,
    pub origin_revision: String,
    pub evidence_state: DecisionEvidenceResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_check_id: Option<String>,
    pub matched_by: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewDecisionConflict {
    pub scope: String,
    pub decisions: Vec<CrewDecisionMatch>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordDecisionRequest {
    pub domain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub setting_key: Option<String>,
    pub title: String,
    pub rule_summary: String,
    pub choice_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rationale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub assumptions: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub invalidation_conditions: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_kind: Option<DecisionSourceKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_ref_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub origin_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scopes: Option<Vec<CrewDecisionScopeInput>>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SupersedeDecisionRequest {
    pub rule_summary: String,
    pub choice_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rationale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub assumptions: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub invalidation_conditions: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_kind: Option<DecisionSourceKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_ref_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub origin_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scopes: Option<Vec<CrewDecisionScopeInput>>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AttachDecisionEvidenceRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version_id: Option<String>,
    pub check_id: String,
    pub check_kind: DecisionEvidenceCheckKind,
    pub tested_revision: String,
    pub config_digest: String,
    pub result: DecisionEvidenceResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_uri: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewDecisionProject {
    pub project_id: String,
    pub decisions: Vec<CrewDecision>,
}
}
