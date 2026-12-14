//! Device-local, non-executing Crew experiments. A decision is a record of intent only.
//! Requests cannot supply a program, filesystem path, remote URL or executable skill.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FuturesFixture {
    Theme,
    Notifications,
    Permissions,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FuturesStorage {
    ResolvedOnly,
    ResolvedAndOverride,
    ResolvedAndSource,
    Incomplete,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FuturesReadBehavior {
    KeepSaved,
    FollowDefault,
    UseOverride,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FuturesPolicy {
    ExplicitWins,
    CurrentDefaultWins,
}
}

wire! {
/// The caller describes persistence and the read path independently from the agreed policy.
/// The fixture supplies a bounded event and action set. A label is display text only.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FuturesModel {
    pub label: String,
    pub storage: FuturesStorage,
    pub behavior: FuturesReadBehavior,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub settled_policy: Option<FuturesPolicy>,
    pub has_legacy_rows: bool,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum FuturesBehavior {
    ExplicitOverride,
    FollowPolicy,
    OfflineAccess,
    ImmediatePolicy,
}
}

wire! {
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum FuturesOperation {
    Paradox { fixture: FuturesFixture },
    Rehearse { fixture: FuturesFixture },
    Combine { fixture: FuturesFixture, behaviors: Vec<FuturesBehavior> },
    Stress { fixture: FuturesFixture },
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FuturesStatus {
    Proposed,
    Running,
    AwaitingDecision,
    Completed,
    Inconclusive,
    Recorded,
    Deferred,
    Cancelled,
    Stale,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FuturesChoice {
    Preserve,
    Policy,
    Defer,
    Dismiss,
    Custom,
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct FuturesSettings {
    pub enabled: bool,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FuturesPreview {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    pub operation: FuturesOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<FuturesModel>,
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct FuturesStart {
    pub digest: String,
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct FuturesDecision {
    pub digest: String,
    pub choice: FuturesChoice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rule: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub save_kind: Option<crate::DecisionSaveKind>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct FuturesExperiment {
    pub id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    pub operation: FuturesOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<FuturesModel>,
    pub status: FuturesStatus,
    pub digest: String,
    pub revision: String,
    pub created_at: String,
    pub updated_at: String,
    // The operation-specific replay, with an outcome and the underlying observations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub report: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub decision: Option<FuturesDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub dna: Option<Value>,
}
}

wire! {
pub struct FuturesProject {
    pub enabled: bool,
    pub experiments: Vec<FuturesExperiment>,
}
}
