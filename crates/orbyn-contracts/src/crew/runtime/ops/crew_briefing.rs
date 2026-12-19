//! Crew Return Briefing and Connected Conditional Routines wire types (Phase 6).
//! Return Briefings are pure SQLite aggregations with 0 LLM calls.
//! Routine chains reject cycles statically, cap runtime hops, deduplicate by
//! `(routine_id, source_revision)`, respect quiet hours, and pause before mutating steps.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
pub enum RoutineTriggerKind {
    DesignChange,
    CiFailure,
    DependencyUpdate,
    DecisionChallenged,
    Schedule,
}
}

impl RoutineTriggerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DesignChange => "design_change",
            Self::CiFailure => "ci_failure",
            Self::DependencyUpdate => "dependency_update",
            Self::DecisionChallenged => "decision_challenged",
            Self::Schedule => "schedule",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "design_change" => Some(Self::DesignChange),
            "ci_failure" => Some(Self::CiFailure),
            "dependency_update" => Some(Self::DependencyUpdate),
            "decision_challenged" => Some(Self::DecisionChallenged),
            "schedule" => Some(Self::Schedule),
            _ => None,
        }
    }
}

wire_enum! {
pub enum RoutineActionKind {
    CompareDesignDrift,
    RunVisualCheck,
    PrepareCorrection,
    IndependentReview,
    PrepareLinkedPr,
    RevalidateFeature,
}
}

impl RoutineActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CompareDesignDrift => "compare_design_drift",
            Self::RunVisualCheck => "run_visual_check",
            Self::PrepareCorrection => "prepare_correction",
            Self::IndependentReview => "independent_review",
            Self::PrepareLinkedPr => "prepare_linked_pr",
            Self::RevalidateFeature => "revalidate_feature",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "compare_design_drift" => Some(Self::CompareDesignDrift),
            "run_visual_check" => Some(Self::RunVisualCheck),
            "prepare_correction" => Some(Self::PrepareCorrection),
            "independent_review" => Some(Self::IndependentReview),
            "prepare_linked_pr" => Some(Self::PrepareLinkedPr),
            "revalidate_feature" => Some(Self::RevalidateFeature),
            _ => None,
        }
    }

    /// Returns true if this action mutates code or prepares an external PR.
    pub fn is_mutating(self) -> bool {
        matches!(self, Self::PrepareCorrection | Self::PrepareLinkedPr)
    }
}

wire_enum! {
pub enum RoutineReceiptStatus {
    Dispatched,
    PausedForApproval,
    SkippedQuietHours,
    Completed,
    Failed,
}
}

impl RoutineReceiptStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dispatched => "dispatched",
            Self::PausedForApproval => "paused_for_approval",
            Self::SkippedQuietHours => "skipped_quiet_hours",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "dispatched" => Some(Self::Dispatched),
            "paused_for_approval" => Some(Self::PausedForApproval),
            "skipped_quiet_hours" => Some(Self::SkippedQuietHours),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

wire_enum! {
pub enum RoutineTriggerOutcome {
    Dispatched,
    PausedForApproval,
    SkippedQuietHours,
    AlreadyProcessed,
    HopLimitExceeded,
    Disabled,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct BriefingItem {
    pub id: String,
    pub source: String,
    pub title: String,
    pub summary: String,
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference_id: Option<String>,
    pub updated_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewRoutineChain {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub trigger_kind: RoutineTriggerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub next_routine_id: Option<String>,
    pub action_kind: RoutineActionKind,
    pub requires_approval: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub quiet_hours_start: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub quiet_hours_end: Option<u8>,
    pub enabled: bool,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRoutineChainRequest {
    pub name: String,
    pub trigger_kind: RoutineTriggerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub next_routine_id: Option<String>,
    pub action_kind: RoutineActionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub requires_approval: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub quiet_hours_start: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub quiet_hours_end: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub enabled: Option<bool>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewRoutineReceipt {
    pub routine_id: String,
    pub project_id: String,
    pub source_revision: String,
    pub hop_count: u32,
    pub status: RoutineReceiptStatus,
    pub recorded_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewReturnBriefing {
    pub project_id: String,
    pub verified_outcomes: Vec<BriefingItem>,
    pub unresolved_blockers: Vec<BriefingItem>,
    pub decisions_needing_attention: Vec<BriefingItem>,
    pub discovered_regressions: Vec<BriefingItem>,
    pub paused_checkpoints: Vec<BriefingItem>,
    pub recommended_next_actions: Vec<String>,
    pub routines: Vec<CrewRoutineChain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub paused_routine_receipts: Option<Vec<CrewRoutineReceipt>>,
    pub generated_at: String,
}
}

wire! {
/// A person explicitly approves one paused routine receipt for its source revision.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApproveRoutineRequest {
    pub source_revision: String,
}
}

wire! {
/// A person links one routine chain step to its next routine, still statically cycle-checked.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkRoutineChainRequest {
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub next_routine_id: Option<String>,
}
}
