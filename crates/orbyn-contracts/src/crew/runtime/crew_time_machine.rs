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
    pub surviving_capabilities: Vec<String>,
    pub surviving_tree_paths: Vec<String>,
    pub first_incompatible_commit: Option<TimeMachineIncompatibleCommit>,
    pub conflict_files: Vec<String>,
    pub dependency_trace: Vec<TimeMachineDependencyEdge>,
    pub direct_revert_comparison: TimeMachineDirectRevertComparison,
    pub source_repo_untouched: bool,
}
