//! Pure, deterministic, IO-free Engineering Time Machine engine.

use orbyn_contracts::TimeMachineCheckOutcome;
use serde::{Deserialize, Serialize};

mod engine;
#[cfg(test)]
mod tests;

pub use engine::analyze_alternative_history;

/// Upper bound on commits analyzed in a single alternative-history replay.
pub const MAX_REPLAY_COMMITS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryCommit {
    pub commit_id: String,
    pub title: String,
    pub capability_id: String,
    pub touched_paths: Vec<String>,
    pub provided_symbols: Vec<String>,
    pub required_symbols: Vec<String>,
    pub check_id: Option<String>,
    #[serde(default)]
    pub build_status: TimeMachineCheckOutcome,
    #[serde(default)]
    pub test_status: TimeMachineCheckOutcome,
    #[serde(default)]
    pub ambiguous_resolution: bool,
    #[serde(default)]
    pub complexity_delta: i64,
    #[serde(default)]
    pub latency_delta_ms: i64,
}

impl HistoryCommit {
    pub fn behaviorally_verified(&self) -> bool {
        self.build_status == TimeMachineCheckOutcome::Passed
            && self.test_status == TimeMachineCheckOutcome::Passed
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimeMachineRequest {
    pub commits: Vec<HistoryCommit>,
    pub omit_commit_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TimeMachineError {
    EmptyHistory,
    TooManyCommits { count: usize, max: usize },
    TargetCommitNotFound { commit_id: String },
    InvalidInput(String),
}

impl std::fmt::Display for TimeMachineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyHistory => write!(f, "history must contain at least one commit"),
            Self::TooManyCommits { count, max } => write!(f, "{count} commits exceeds max {max}"),
            Self::TargetCommitNotFound { commit_id } => write!(f, "target '{commit_id}' missing"),
            Self::InvalidInput(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for TimeMachineError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimeMachineStatus {
    CompletedClean,
    StoppedIncompatible,
    StoppedAmbiguous,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DependencyEdge {
    pub from_commit: String,
    pub to_commit: String,
    pub reason: String,
    pub shared_paths: Vec<String>,
    pub shared_symbols: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ReplayStepOutcome {
    OmittedTarget,
    ReplayedClean {
        git_replay_ok: bool,
        build_status: TimeMachineCheckOutcome,
        test_status: TimeMachineCheckOutcome,
        behaviorally_verified: bool,
    },
    IncompatibleConflict {
        conflicting_paths: Vec<String>,
        missing_symbols: Vec<String>,
        preserved_inputs: Box<HistoryCommit>,
    },
    AmbiguousStopped {
        reason: String,
        dependency_trace: Vec<DependencyEdge>,
    },
    SkippedAfterStop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplayStep {
    pub commit_id: String,
    pub capability_id: String,
    pub check_id: Option<String>,
    pub outcome: ReplayStepOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckDifference {
    pub check_id: String,
    pub baseline_passed: Option<bool>,
    pub alternative_passed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BaselineDiff {
    pub surviving_capabilities: Vec<String>,
    pub lost_capabilities: Vec<String>,
    pub preserved_over_baseline: Vec<String>,
    pub check_differences: Vec<CheckDifference>,
    pub complexity_delta: i64,
    pub latency_delta_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BaselineComparison {
    pub current_tip: BaselineDiff,
    pub direct_revert: BaselineDiff,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimeMachineReport {
    pub status: TimeMachineStatus,
    pub omitted_commit_id: String,
    pub source_history_mutated: bool,
    #[serde(default)]
    pub git_replay_ok: bool,
    #[serde(default)]
    pub build_status: TimeMachineCheckOutcome,
    #[serde(default)]
    pub test_status: TimeMachineCheckOutcome,
    #[serde(default)]
    pub behaviorally_verified: bool,
    #[serde(default)]
    pub git_replayed_capabilities: Vec<String>,
    #[serde(default)]
    pub preserved_independent_features: Vec<String>,
    #[serde(default)]
    pub unresolved_dependencies: Vec<String>,
    #[serde(default)]
    pub verification_commands: Vec<String>,
    pub steps: Vec<ReplayStep>,
    pub surviving_capabilities: Vec<ReplayStep>,
    pub first_incompatible_commit: Option<ReplayStep>,
    pub read_only_dependency_trace: Vec<DependencyEdge>,
    pub baseline_comparison: BaselineComparison,
}
