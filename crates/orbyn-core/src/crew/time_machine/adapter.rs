//! Wire DTO adapter and autonomous regression trigger planner for Engineering Time Machine.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use orbyn_contracts::{
    TimeMachineCheckOutcome, TimeMachineDependencyEdge, TimeMachineDirectRevertComparison,
    TimeMachineIncompatibleCommit, TimeMachineReplayRequest, TimeMachineReplayResponse,
    TimeMachineReplayStatus, TimeMachineReplayStep, TimeMachineStepStatus,
    TimeMachineVerifyProfile,
};
use orbyn_crew::time_machine::{
    MAX_REPLAY_COMMITS, ReplayStep, ReplayStepOutcome, TimeMachineStatus,
};
use tokio::sync::watch;

use super::{DisposableReplayReport, TempCheckoutDir, replay, valid_target};
use crate::app::Core;
use crate::error::{CoreError, Result};

/// Hard timeout cap enforced for HTTP and autonomous replays (10 minutes).
pub const MAX_REPLAY_TIMEOUT_MS: u64 = 600_000;
/// Default commit budget when an API caller omits `maxCommits`.
pub const DEFAULT_REPLAY_MAX_COMMITS: u32 = MAX_REPLAY_COMMITS as u32;
/// Default timeout when an API caller omits `timeoutMs`.
pub const DEFAULT_REPLAY_TIMEOUT_MS: u64 = 60_000;
/// Conservative commit cap for autonomous background regression triage.
pub const AUTONOMOUS_REPLAY_MAX_COMMITS: u32 = 24;
/// Conservative timeout cap for autonomous background regression triage.
pub const AUTONOMOUS_REPLAY_TIMEOUT_MS: u64 = 30_000;

/// Yields a bounded replay request only when a reproducible regression is confirmed
/// or an explicit investigation is requested; always caps commit budget and timeout.
pub fn plan_regression_replay_trigger(
    regression_commit: &str,
    tip_ref: Option<&str>,
    is_reproducible: bool,
    explicit_request: bool,
) -> Option<TimeMachineReplayRequest> {
    if !is_reproducible && !explicit_request {
        return None;
    }
    let target_commit = valid_target(regression_commit).ok()?.to_owned();
    let tip_ref = match tip_ref {
        Some(raw) => Some(valid_target(raw).ok()?.to_owned()),
        None => None,
    };
    Some(TimeMachineReplayRequest {
        target_commit,
        tip_ref,
        max_commits: Some(AUTONOMOUS_REPLAY_MAX_COMMITS.min(MAX_REPLAY_COMMITS as u32)),
        timeout_ms: Some(AUTONOMOUS_REPLAY_TIMEOUT_MS.min(MAX_REPLAY_TIMEOUT_MS)),
        verify_profile: None,
    })
}

fn map_status(status: TimeMachineStatus) -> TimeMachineReplayStatus {
    match status {
        TimeMachineStatus::CompletedClean => TimeMachineReplayStatus::CompletedClean,
        TimeMachineStatus::StoppedIncompatible => TimeMachineReplayStatus::StoppedIncompatible,
        TimeMachineStatus::StoppedAmbiguous => TimeMachineReplayStatus::StoppedAmbiguous,
    }
}

fn map_step(step: ReplayStep) -> TimeMachineReplayStep {
    let (status, git_replay_ok, build_status, test_status, behaviorally_verified) =
        match step.outcome {
            ReplayStepOutcome::OmittedTarget => (
                TimeMachineStepStatus::OmittedTarget,
                false,
                TimeMachineCheckOutcome::NotRun,
                TimeMachineCheckOutcome::NotRun,
                false,
            ),
            ReplayStepOutcome::ReplayedClean {
                git_replay_ok,
                build_status,
                test_status,
                behaviorally_verified,
            } => (
                TimeMachineStepStatus::ReplayedClean,
                git_replay_ok,
                build_status,
                test_status,
                behaviorally_verified,
            ),
            ReplayStepOutcome::IncompatibleConflict { .. } => (
                TimeMachineStepStatus::IncompatibleConflict,
                false,
                TimeMachineCheckOutcome::NotRun,
                TimeMachineCheckOutcome::NotRun,
                false,
            ),
            ReplayStepOutcome::AmbiguousStopped { .. } => (
                TimeMachineStepStatus::AmbiguousStopped,
                false,
                TimeMachineCheckOutcome::NotRun,
                TimeMachineCheckOutcome::NotRun,
                false,
            ),
            ReplayStepOutcome::SkippedAfterStop => (
                TimeMachineStepStatus::SkippedAfterStop,
                false,
                TimeMachineCheckOutcome::NotRun,
                TimeMachineCheckOutcome::NotRun,
                false,
            ),
        };
    TimeMachineReplayStep {
        commit_id: step.commit_id,
        capability_id: step.capability_id,
        status,
        git_replay_ok,
        build_status,
        test_status,
        behaviorally_verified,
    }
}

pub(super) fn map_replay_response(report: DisposableReplayReport) -> TimeMachineReplayResponse {
    debug_assert!(!report.summary.source_history_mutated);
    let summary = report.summary;
    let first_incompatible_commit = summary.first_incompatible_commit.and_then(|step| {
        if let ReplayStepOutcome::IncompatibleConflict {
            conflicting_paths,
            missing_symbols,
            ..
        } = step.outcome
        {
            Some(TimeMachineIncompatibleCommit {
                commit_id: step.commit_id,
                capability_id: step.capability_id,
                conflicting_paths,
                missing_symbols,
            })
        } else {
            None
        }
    });
    let mut conflict_files: BTreeSet<String> = report.conflict_hunks.into_keys().collect();
    if let Some(ref incompatible) = first_incompatible_commit {
        conflict_files.extend(incompatible.conflicting_paths.iter().cloned());
    }
    let surviving_capabilities = summary
        .surviving_capabilities
        .into_iter()
        .map(|step| step.capability_id)
        .collect();
    let steps = summary.steps.into_iter().map(map_step).collect();
    let dependency_trace = summary
        .read_only_dependency_trace
        .into_iter()
        .map(|edge| TimeMachineDependencyEdge {
            from_commit: edge.from_commit,
            to_commit: edge.to_commit,
            reason: edge.reason,
            shared_paths: edge.shared_paths,
            shared_symbols: edge.shared_symbols,
        })
        .collect();
    let direct_revert_comparison = TimeMachineDirectRevertComparison {
        clean: report.direct_revert_clean,
        conflict_files: report.direct_revert_conflicts,
        preserved_over_direct_revert: summary
            .baseline_comparison
            .direct_revert
            .preserved_over_baseline,
        lost_capabilities: summary.baseline_comparison.direct_revert.lost_capabilities,
    };

    TimeMachineReplayResponse {
        status: map_status(summary.status),
        target_commit: summary.omitted_commit_id,
        git_replay_ok: summary.git_replay_ok,
        build_status: summary.build_status,
        test_status: summary.test_status,
        behaviorally_verified: summary.behaviorally_verified,
        git_replayed_capabilities: summary.git_replayed_capabilities,
        preserved_independent_features: summary.preserved_independent_features,
        surviving_capabilities,
        surviving_tree_paths: report.surviving_tree_paths,
        unresolved_dependencies: summary.unresolved_dependencies,
        verification_commands: summary.verification_commands,
        steps,
        first_incompatible_commit,
        conflict_files: conflict_files.into_iter().collect(),
        dependency_trace,
        direct_revert_comparison,
        source_repo_untouched: true,
    }
}

impl Core {
    /// Replays omitting `req.target_commit` up to `req.tip_ref` (or `HEAD`) in a disposable clone,
    /// returning wire DTOs without ever mutating the source repository.
    pub async fn crew_time_machine_replay(
        &self,
        project_id: &str,
        req: TimeMachineReplayRequest,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<TimeMachineReplayResponse> {
        self.crew_preview_only()?;
        let project = self.store.project(project_id)?;
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        if !project.is_git {
            return Err(CoreError::NotGit("Git project required.".into()));
        }
        let target = valid_target(&req.target_commit)?;
        let tip = match req.tip_ref.as_deref() {
            Some(raw) => valid_target(raw)?,
            None => "HEAD",
        };
        let max_commits = match req.max_commits {
            Some(0) => return Err(CoreError::Invalid("Invalid max_commits.".into())),
            Some(n) if n > MAX_REPLAY_COMMITS as u32 => {
                return Err(CoreError::Invalid("max_commits exceeds cap.".into()));
            }
            Some(n) => n,
            None => DEFAULT_REPLAY_MAX_COMMITS,
        };
        let timeout_ms = match req.timeout_ms {
            Some(0) => return Err(CoreError::Invalid("Invalid timeout_ms.".into())),
            Some(ms) => ms.min(MAX_REPLAY_TIMEOUT_MS),
            None => DEFAULT_REPLAY_TIMEOUT_MS,
        };
        let temp = TempCheckoutDir::create()?;
        let dst = temp.clone_path();
        let report = replay::run(
            Path::new(&project.path),
            &dst,
            target,
            tip,
            (
                max_commits,
                Duration::from_millis(timeout_ms),
                req.verify_profile.unwrap_or(TimeMachineVerifyProfile::None),
            ),
            &mut cancel,
        )
        .await?;
        Ok(map_replay_response(report))
    }
}
