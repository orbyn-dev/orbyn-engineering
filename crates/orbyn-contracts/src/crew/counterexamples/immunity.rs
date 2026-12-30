//! Wire DTOs for Bug Immunity rules, person-owned rule lifecycle decisions,
//! bounded provisional/permanent evaluations, and effectiveness ledgers.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ImmunityRuleState {
    Proposed,
    Active,
    Rejected,
    Retired,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ImmunityRulePattern {
    OwnershipHandoff,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ImmunityRuleDecisionAction {
    Accept,
    Reject,
    Retire,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ImmunityVerdict {
    FailureReproducedTwice,
    FixVerifiedWithControls,
    FalseAlarmDetected,
    Cancelled,
    Inconclusive,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ImmunityStepOp {
    StartWork,
    TransferOwnership,
    DeliverCompletion,
    Probe,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ImmunityOwnerSlot {
    Initial,
    Current,
}
}

wire! {
#[derive(Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImmunityTransferStep {
    pub kind: ImmunityStepOp,
    pub op: String,
    pub owner: ImmunityOwnerSlot,
    #[ts(type = "number")]
    pub hold_ms: u64,
}
}

wire! {
#[derive(Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImmunityComponentCapability {
    pub component_id: String,
    pub owner_token_kind: String,
    pub start_op: String,
    pub transfer_op: String,
    pub complete_op: String,
    pub state_probe_op: String,
}
}

wire! {
#[derive(Copy, Eq, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImmunityEffectivenessView {
    pub true_positives: u32,
    pub false_positives: u32,
    pub controls_passed: u32,
    pub controls_failed: u32,
    pub false_positive_rate_permille: u32,
    pub needs_review: bool,
    pub recommend_retire: bool,
}
}

wire! {
#[derive(Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImmunityRuleRecord {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub source_component: String,
    pub source_revision: String,
    pub pattern: ImmunityRulePattern,
    pub state: ImmunityRuleState,
    pub effectiveness: ImmunityEffectivenessView,
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub decision_reason: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
#[derive(Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImmunityRuleDecisionRequest {
    pub action: ImmunityRuleDecisionAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub digest: Option<String>,
}
}

wire! {
#[derive(Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImmunityEvaluationRequest {
    pub rule_id: String,
    pub target: ImmunityComponentCapability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub provisional: Option<bool>,
}
}

wire! {
#[derive(Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImmunityEvaluationReport {
    pub run_id: String,
    pub rule_id: String,
    pub rule_digest: String,
    pub source_revision: String,
    pub component_id: String,
    pub provisional: bool,
    pub attack_reproduced_twice: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub minimized_steps: Option<Vec<ImmunityTransferStep>>,
    pub positive_control_passed: bool,
    pub negative_control_passed: bool,
    pub false_positives: u32,
    pub cancelled: bool,
    pub verdict: ImmunityVerdict,
    pub effectiveness: ImmunityEffectivenessView,
    pub evaluated_at: String,
}
}

wire! {
#[derive(Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImmunityProjectView {
    pub enabled: bool,
    pub rules: Vec<ImmunityRuleRecord>,
    pub runs: Vec<ImmunityEvaluationReport>,
}
}
