//! Unified autonomous bridge connecting policy dispatch and Return Briefing
//! across all six workflows: Counterexamples, Bug Immunity, Future State Simulator,
//! Architectural Intent Debugger, Complexity Reduction, and Engineering Time Machine.

use std::sync::Arc;

use orbyn_contracts::{
    AutonomousJobStatus, AutonomousMaintenanceMode, AutonomousTriggerOutcome, AutonomousWorkflow,
    FutureStateRehearsalRequest, FutureStateRehearsalResponse, ImmunityEvaluationReport,
    IntentDebugReport, IntentDebugRequest, RealityComplexityReport, RealityComplexityRequest,
    TimeMachineReplayResponse, TimeMachineReplayStatus,
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::MaintenanceContextOverrides;
use super::autonomous_helpers::{
    BridgeOutcome, admit_bridge_job, bridge_digest, bridge_req, continuous_bucket,
    finish_bridge_job, merge_intent_extra,
};
use crate::app::Core;
use crate::crew::counterexamples::immunity::{
    ConfirmedFixEvent, ImmunityTargetEvaluator, evaluate_fix_trigger,
};
use crate::crew::decisions::match_intent_debug_trigger;
use crate::crew::futures::{is_rehearsal_evidence_current, plan_migration_rehearsal_trigger};
use crate::crew::reality::should_trigger_complexity_reduction;
use crate::crew::time_machine::plan_regression_replay_trigger;
use crate::error::{CoreError, Result};
use crate::util::now;

/// Shared revision-freshness predicate reused across autonomous pilots.
pub fn is_revision_evidence_current(evidence_rev: &str, current_rev: &str) -> bool {
    is_rehearsal_evidence_current(evidence_rev, current_rev)
}

impl Core {
    /// Checks whether `evidence_rev` still matches the project's live Git HEAD (or `"synthetic-v1"`).
    pub fn verify_project_revision_current(
        &self,
        project_id: &str,
        evidence_rev: &str,
    ) -> Result<(String, bool)> {
        self.maintenance_access(project_id)?;
        let current = if self.store.project(project_id)?.is_git {
            self.scenario_revision_blocking(project_id, None)?
        } else {
            "synthetic-v1".to_owned()
        };
        Ok((
            current.clone(),
            is_revision_evidence_current(evidence_rev, &current),
        ))
    }

    /// Evaluates one scheduled revalidation tick for `Continuous` mode, honoring
    /// `continuous_interval_secs` and coalescing duplicate ticks within the same interval.
    pub async fn run_continuous_revalidation_tick(
        self: &Arc<Self>,
        project_id: &str,
        workflow: AutonomousWorkflow,
        now_unix_secs: Option<u64>,
    ) -> Result<AutonomousTriggerOutcome> {
        self.maintenance_access(project_id)?;
        let is_git = self.store.project(project_id)?.is_git;
        let interval = self
            .store
            .get_maintenance_policy(project_id)?
            .filter(|p| p.mode == AutonomousMaintenanceMode::Continuous)
            .and_then(|p| p.continuous_interval_secs)
            .unwrap_or(60)
            .max(1);
        let bucket = continuous_bucket(interval, now_unix_secs);
        let rev = if is_git {
            self.scenario_revision_blocking(project_id, None)?
        } else {
            "unversioned".into()
        };
        let digest = bridge_digest(&["scheduled", &format!("{workflow:?}"), &rev, &bucket]);
        let mut req = bridge_req(workflow, &rev, "scheduled_revalidation", digest, None);
        req.schedule_bucket = Some(bucket);
        let (mut outcome, admitted) = admit_bridge_job(
            self,
            project_id,
            req,
            "Running scheduled revalidation",
            None,
        )?;
        if admitted {
            let key = outcome
                .job_key
                .as_deref()
                .ok_or_else(|| CoreError::Internal("admitted scheduled job missing key".into()))?;
            let job = self
                .store
                .list_maintenance_jobs(project_id)?
                .into_iter()
                .find(|j| j.job_key == key)
                .ok_or_else(|| {
                    CoreError::Internal("admitted scheduled job not persisted".into())
                })?;
            let runner_pin = self
                .store
                .get_maintenance_policy(project_id)?
                .and_then(|p| p.approved_runner_digest);
            let stop = CancellationToken::new();
            let exec = self
                .execute_autonomous_maintenance_job(project_id, is_git, &job, runner_pin, &stop)
                .await;
            let confirmed = exec.status == AutonomousJobStatus::Completed && exec.receipt_confirmed;
            let add_secs = if confirmed { 1 } else { 0 };
            let settled = self.store.settle_maintenance_job(
                project_id,
                key,
                exec.status,
                confirmed,
                add_secs,
                exec.cost_cents,
                &exec.summary,
                exec.escalation_reason.as_deref(),
                &now(),
            )?;
            outcome.status = settled.status;
        }
        Ok(outcome)
    }

    /// Bug Immunity (`#6028`): converts a confirmed fix event into bounded provisional
    /// evaluations without ever auto-promoting permanent rules.
    pub async fn dispatch_autonomous_bug_immunity(
        &self,
        project_id: &str,
        event: &ConfirmedFixEvent,
        evaluator: Option<&dyn ImmunityTargetEvaluator>,
    ) -> Result<Vec<(AutonomousTriggerOutcome, Option<ImmunityEvaluationReport>)>> {
        self.maintenance_access(project_id)?;
        let plan = evaluate_fix_trigger(event)?;
        let mut results = Vec::with_capacity(plan.requests.len());
        let ov = evaluator.is_some().then_some(MaintenanceContextOverrides {
            runner_available: Some(true),
            ..Default::default()
        });
        for mut eval_req in plan.requests {
            eval_req.provisional = Some(true);
            let digest = bridge_digest(&[
                "bug_immunity",
                &event.rule_id,
                &event.source_revision,
                &event.fix_commit,
                &eval_req.target.component_id,
            ]);
            let req = bridge_req(
                AutonomousWorkflow::BugImmunity,
                &event.source_revision,
                "confirmed_fix",
                digest,
                Some(format!(
                    "{}:{}",
                    event.rule_id, eval_req.target.component_id
                )),
            );
            let (outcome, admitted) = admit_bridge_job(
                self,
                project_id,
                req,
                "Running provisional Bug Immunity check",
                ov.clone(),
            )?;
            if !admitted {
                results.push((outcome, None));
                continue;
            }
            let (_tx, cancel) = watch::channel(false);
            let eval_res = match evaluator {
                Some(ev) => {
                    self.crew_immunity_evaluate_with(project_id, eval_req, ev, cancel)
                        .await
                }
                None => self.crew_immunity_evaluate(project_id, eval_req).await,
            };
            let report = finish_bridge_job(
                self,
                project_id,
                outcome.job_key.as_deref(),
                eval_res,
                "Bug Immunity evaluation failed",
                |rep| {
                    let msg = format!(
                        "Bug Immunity provisional check {} on {} -> {:?}",
                        rep.rule_id, rep.component_id, rep.verdict
                    );
                    Ok(if rep.cancelled {
                        BridgeOutcome::Cancelled(msg)
                    } else {
                        BridgeOutcome::Completed(msg)
                    })
                },
            )?;
            results.push((outcome, Some(report)));
        }
        Ok(results)
    }

    /// Future State Simulator (`#6030`): runs a disposable SQLite profile rehearsal without
    /// touching live user profiles.
    pub async fn dispatch_autonomous_future_state(
        &self,
        project_id: &str,
        changed_paths: &[&str],
        source_revision: &str,
        request_override: Option<FutureStateRehearsalRequest>,
    ) -> Result<(
        Option<AutonomousTriggerOutcome>,
        Option<FutureStateRehearsalResponse>,
    )> {
        self.maintenance_access(project_id)?;
        let Some(mut rehearsal_req) =
            plan_migration_rehearsal_trigger(changed_paths, source_revision)
        else {
            return Ok((None, None));
        };
        if let Some(ov) = request_override {
            rehearsal_req = ov;
            if rehearsal_req.source_revision.is_none() {
                rehearsal_req.source_revision = Some(source_revision.to_owned());
            }
        }
        let digest = bridge_digest(&[
            "future_state",
            source_revision,
            &rehearsal_req.seed.to_string(),
            &changed_paths.join(","),
        ]);
        let req = bridge_req(
            AutonomousWorkflow::FutureStateSimulator,
            source_revision,
            "storage_change",
            digest,
            Some("future_state_rehearsal".into()),
        );
        let (outcome, admitted) = admit_bridge_job(
            self,
            project_id,
            req,
            "Running disposable Future-State rehearsal",
            None,
        )?;
        if !admitted {
            return Ok((Some(outcome), None));
        }
        let (_tx, cancel) = watch::channel(false);
        let res = self
            .crew_futures_run_rehearsal(project_id, rehearsal_req, cancel)
            .await;
        let resp = finish_bridge_job(
            self,
            project_id,
            outcome.job_key.as_deref(),
            res,
            "Future-State rehearsal failed",
            |r| {
                let tag = if r.first_divergent_write.is_some() {
                    "divergence detected"
                } else {
                    "clean"
                };
                let msg = format!("Future-State rehearsal at {} ({tag})", r.revision);
                Ok(if r.cancelled {
                    BridgeOutcome::Cancelled(msg)
                } else if !r.valid_for_revision {
                    BridgeOutcome::Blocked(format!("{msg} (stale revision)"))
                } else {
                    BridgeOutcome::Completed(msg)
                })
            },
        )?;
        Ok((Some(outcome), Some(resp)))
    }

    /// Architectural Intent Debugger (`#6032`): runs strictly read-only evaluation
    /// (`human_amendment_required: true`) without mutating persisted decisions.
    pub fn dispatch_autonomous_intent_debug(
        &self,
        project_id: &str,
        changed_paths: &[String],
        source_revision: &str,
        extra_request: Option<IntentDebugRequest>,
    ) -> Result<Vec<(AutonomousTriggerOutcome, Option<IntentDebugReport>)>> {
        self.maintenance_access(project_id)?;
        let decisions = self.store.list_decisions(project_id)?;
        let matches = match_intent_debug_trigger(changed_paths, &decisions);
        let mut results = Vec::with_capacity(matches.len());
        for matched in matches {
            let mut debug_req = matched.request;
            merge_intent_extra(&mut debug_req, extra_request.as_ref(), &matched.decision_id);
            let digest = bridge_digest(&[
                "intent_debug",
                &matched.decision_id,
                source_revision,
                &matched.matched_paths.join(","),
            ]);
            let req = bridge_req(
                AutonomousWorkflow::IntentDebugger,
                source_revision,
                "dependency_change",
                digest,
                Some(matched.decision_id.clone()),
            );
            let (outcome, admitted) = admit_bridge_job(
                self,
                project_id,
                req,
                "Running read-only Intent Debugger",
                None,
            )?;
            if !admitted {
                results.push((outcome, None));
                continue;
            }
            let res = self.crew_decision_intent_debug(project_id, &matched.decision_id, debug_req);
            let report = finish_bridge_job(
                self,
                project_id,
                outcome.job_key.as_deref(),
                res,
                "Intent Debugger failed",
                |rep| {
                    if !rep.human_amendment_required {
                        return Err(CoreError::Internal(
                            "Intent Debugger must preserve human_amendment_required".into(),
                        ));
                    }
                    Ok(BridgeOutcome::Completed(format!(
                        "Intent Debugger checked {} ({:?})",
                        rep.decision_id, rep.removal_assessment
                    )))
                },
            )?;
            results.push((outcome, Some(report)));
        }
        Ok(results)
    }

    /// Autonomous Complexity Reduction (`#6034`): runs read-only Reality complexity evaluation
    /// (`human_adoption_required: true`) without auto-adopting candidates.
    #[allow(clippy::too_many_arguments)]
    pub async fn dispatch_autonomous_complexity(
        &self,
        project_id: &str,
        reality_run_id: &str,
        source_revision: &str,
        feature_completed: bool,
        measured_decision_points: u32,
        threshold: u32,
        request_override: Option<RealityComplexityRequest>,
    ) -> Result<(
        Option<AutonomousTriggerOutcome>,
        Option<RealityComplexityReport>,
    )> {
        self.maintenance_access(project_id)?;
        let Some(spec) = should_trigger_complexity_reduction(
            feature_completed,
            measured_decision_points,
            threshold,
        ) else {
            return Ok((None, None));
        };
        let eval_req = request_override.unwrap_or(spec.request);
        let digest = bridge_digest(&[
            "complexity",
            reality_run_id,
            source_revision,
            &measured_decision_points.to_string(),
            &threshold.to_string(),
        ]);
        let req = bridge_req(
            AutonomousWorkflow::ComplexityReduction,
            source_revision,
            "feature_completed",
            digest,
            Some(reality_run_id.to_owned()),
        );
        let (outcome, admitted) = admit_bridge_job(
            self,
            project_id,
            req,
            "Running read-only Complexity Reduction",
            None,
        )?;
        if !admitted {
            return Ok((Some(outcome), None));
        }
        let res = self
            .crew_reality_evaluate_complexity(project_id, reality_run_id, eval_req)
            .await;
        let report = finish_bridge_job(
            self,
            project_id,
            outcome.job_key.as_deref(),
            res,
            "Complexity evaluation failed",
            |rep| {
                if !rep.human_adoption_required {
                    return Err(CoreError::Internal(
                        "Complexity evaluation must preserve human_adoption_required".into(),
                    ));
                }
                Ok(BridgeOutcome::Completed(format!(
                    "Complexity Reduction evaluated run {}",
                    rep.run_id
                )))
            },
        )?;
        Ok((Some(outcome), Some(report)))
    }

    /// Engineering Time Machine (`#6036`): runs disposable Git replay omitting `regression_commit`
    /// while leaving the source repository untouched.
    pub async fn dispatch_autonomous_time_machine(
        &self,
        project_id: &str,
        source_revision: &str,
        regression_commit: &str,
        tip_ref: Option<&str>,
        is_reproducible: bool,
    ) -> Result<(
        Option<AutonomousTriggerOutcome>,
        Option<TimeMachineReplayResponse>,
    )> {
        self.maintenance_access(project_id)?;
        let Some(mut replay_req) =
            plan_regression_replay_trigger(regression_commit, tip_ref, is_reproducible, false)
        else {
            return Ok((None, None));
        };
        let digest = bridge_digest(&[
            "time_machine",
            source_revision,
            regression_commit,
            tip_ref.unwrap_or("HEAD"),
        ]);
        let req = bridge_req(
            AutonomousWorkflow::TimeMachine,
            source_revision,
            "reproducible_regression",
            digest,
            Some(regression_commit.to_owned()),
        );
        let (outcome, admitted) = admit_bridge_job(
            self,
            project_id,
            req,
            "Running disposable Time Machine replay",
            None,
        )?;
        if !admitted {
            return Ok((Some(outcome), None));
        }
        replay_req.verify_profile = self.maintenance_replay_profile(project_id);
        let (_tx, cancel) = watch::channel(false);
        let res = self
            .crew_time_machine_replay(project_id, replay_req, cancel)
            .await;
        let resp = finish_bridge_job(
            self,
            project_id,
            outcome.job_key.as_deref(),
            res,
            "Time Machine replay failed",
            |r| {
                if !r.source_repo_untouched {
                    return Err(CoreError::Internal(
                        "Time Machine replay must leave source repo untouched".into(),
                    ));
                }
                let msg = format!(
                    "Time Machine replayed omitting {} ({:?})",
                    r.target_commit, r.status
                );
                Ok(match r.status {
                    TimeMachineReplayStatus::CompletedClean if !r.behaviorally_verified => {
                        BridgeOutcome::Blocked(format!(
                            "{msg} (unverified, build={:?}, test={:?})",
                            r.build_status, r.test_status
                        ))
                    }
                    TimeMachineReplayStatus::CompletedClean
                    | TimeMachineReplayStatus::StoppedIncompatible => BridgeOutcome::Completed(msg),
                    TimeMachineReplayStatus::StoppedAmbiguous => {
                        let cancelled = r
                            .dependency_trace
                            .iter()
                            .any(|e| e.reason.to_ascii_lowercase().contains("cancel"));
                        if cancelled {
                            BridgeOutcome::Cancelled(msg)
                        } else {
                            BridgeOutcome::Blocked(format!("{msg} (ambiguous or timed out)"))
                        }
                    }
                })
            },
        )?;
        Ok((Some(outcome), Some(resp)))
    }
}
