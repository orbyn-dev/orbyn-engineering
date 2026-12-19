//! Autonomous Engineering Maintenance & Continuous Verification wire types (Phase 7).
//! Tracks `Verified -> AtRisk -> Invalidated -> Restored` without ever treating model
//! confidence as proof, bounds repair attempts per revision, and preserves evidence
//! when a feature's watcher is disabled.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
pub enum FeatureHealthState {
    Verified,
    AtRisk,
    Invalidated,
    Restored,
}
}

impl FeatureHealthState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::AtRisk => "at_risk",
            Self::Invalidated => "invalidated",
            Self::Restored => "restored",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "verified" => Some(Self::Verified),
            "at_risk" => Some(Self::AtRisk),
            "invalidated" => Some(Self::Invalidated),
            "restored" => Some(Self::Restored),
            _ => None,
        }
    }
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewFeatureHealth {
    pub id: String,
    pub project_id: String,
    pub feature_key: String,
    pub title: String,
    pub health_state: FeatureHealthState,
    pub bound_decision_ids: Vec<String>,
    pub bound_check_ids: Vec<String>,
    pub bound_paths: Vec<String>,
    pub bound_design_frames: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub verified_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_checked_at: Option<String>,
    pub repair_attempts_for_rev: u32,
    pub watcher_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_uri: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisterFeatureHealthRequest {
    pub feature_key: String,
    pub title: String,
    #[serde(default)]
    pub bound_decision_ids: Vec<String>,
    #[serde(default)]
    pub bound_check_ids: Vec<String>,
    #[serde(default)]
    pub bound_paths: Vec<String>,
    #[serde(default)]
    pub bound_design_frames: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub verified_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub watcher_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_uri: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordFeatureCheckRequest {
    pub revision: String,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_uri: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetFeatureWatcherRequest {
    pub enabled: bool,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct RepairProposalDecision {
    pub allowed: bool,
    pub attempts_for_revision: u32,
    pub max_attempts: u32,
    pub requires_independent_review: bool,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub proposal_id: Option<String>,
}
}

wire! {
/// A person asks for a bounded repair proposal on a watched feature. The revision is
/// optional and falls back to the feature's last verified revision.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepairFeatureRequest {
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub revision: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewMaintenanceState {
    pub project_id: String,
    pub features: Vec<CrewFeatureHealth>,
}
}

wire! {
/// A live producer reports changed design frame ids for one revision.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordDesignFrameChangeRequest {
    pub frames: Vec<String>,
    pub revision: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct DesignFrameChangeResult {
    pub affected_features: Vec<CrewFeatureHealth>,
}
}
