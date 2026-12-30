//! Engineering Time Machine wire types (Part 2 of #6036).
//! Thin DTOs for bounded, non-mutating alternative-history replay over a disposable Git checkout.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum TimeMachineReplayStatus {
    CompletedClean,
    StoppedIncompatible,
    StoppedAmbiguous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum TimeMachineCheckOutcome {
    Passed,
    Failed,
    #[default]
    NotRun,
    TimedOut,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum TimeMachineVerifyProfile {
    #[default]
    None,
    NodeTest,
    CargoCheckAndTest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum TimeMachineStepStatus {
    OmittedTarget,
    ReplayedClean,
    IncompatibleConflict,
    AmbiguousStopped,
    SkippedAfterStop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct TimeMachineReplayStep {
    pub commit_id: String,
    pub capability_id: String,
    pub status: TimeMachineStepStatus,
    pub git_replay_ok: bool,
    pub build_status: TimeMachineCheckOutcome,
    pub test_status: TimeMachineCheckOutcome,
    pub behaviorally_verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct TimeMachineReplayRequest {
    pub target_commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tip_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub max_commits: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(type = "number", optional)]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub verify_profile: Option<TimeMachineVerifyProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct TimeMachineIncompatibleCommit {
    pub commit_id: String,
    pub capability_id: String,
    pub conflicting_paths: Vec<String>,
    pub missing_symbols: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct TimeMachineDependencyEdge {
    pub from_commit: String,
    pub to_commit: String,
    pub reason: String,
    pub shared_paths: Vec<String>,
    pub shared_symbols: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct TimeMachineDirectRevertComparison {
    pub clean: bool,
    pub conflict_files: Vec<String>,
    pub preserved_over_direct_revert: Vec<String>,
    pub lost_capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct TimeMachineReplayResponse {
    pub status: TimeMachineReplayStatus,
    pub target_commit: String,
    pub git_replay_ok: bool,
    pub build_status: TimeMachineCheckOutcome,
    pub test_status: TimeMachineCheckOutcome,
    pub behaviorally_verified: bool,
    pub git_replayed_capabilities: Vec<String>,
    pub preserved_independent_features: Vec<String>,
    pub surviving_capabilities: Vec<String>,
    pub surviving_tree_paths: Vec<String>,
    pub unresolved_dependencies: Vec<String>,
    pub verification_commands: Vec<String>,
    pub steps: Vec<TimeMachineReplayStep>,
    pub first_incompatible_commit: Option<TimeMachineIncompatibleCommit>,
    pub conflict_files: Vec<String>,
    pub dependency_trace: Vec<TimeMachineDependencyEdge>,
    pub direct_revert_comparison: TimeMachineDirectRevertComparison,
    pub source_repo_untouched: bool,
}
