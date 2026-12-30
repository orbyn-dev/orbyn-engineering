//! Shared real workflow executors for queued producer-hook jobs and `Continuous` ticks.
//!
//! Every workflow delegates to its actual domain subsystem and persists honest
//! `Completed`, `Cancelled`, `Blocked`, or `Escalated` outcomes without fabricating receipts.

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    AutonomousJobStatus as JobSt, AutonomousMaintenanceJob, AutonomousMaintenanceMode,
    AutonomousWorkflow, CounterexampleFixture, CounterexampleScenario, DecisionLifecycleState,
    FutureStateRehearsalRequest, FutureStateScenarioKind, ImmunityComponentCapability,
    ImmunityEvaluationRequest, ImmunityRuleState, ImmunityVerdict, IntentDebugRequest,
    RealityComplexityRequest, RealityRunStatus, RunStatus, ScenarioStatus,
    TimeMachineReplayRequest, TimeMachineReplayStatus, TimeMachineVerifyProfile,
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::app::Core;
use crate::source_control::git::git_hardened_output_capped;

const DEFAULT_MAX_TIME_MACHINE_COMMITS: u32 = 24;
pub(super) const IMMUNITY_TARGETS: [(&str, &str); 3] = [
    (
        "billing",
        "web/src/features/usage/orgBilling/useOrgBilling.ts",
    ),
    (
        "permissions",
        "web/src/features/plugins/state/permissionsBridge.ts",
    ),
    (
        "diff_open_changed",
        "web/src/features/panels/diff/openChanged.ts",
    ),
];

pub(super) struct WorkflowExecResult {
    pub status: JobSt,
    pub receipt_confirmed: bool,
    pub cost_cents: u32,
    pub summary: String,
    pub escalation_reason: Option<String>,
    pub detail_tag: &'static str,
}

fn res_of(
    status: JobSt,
    receipt_confirmed: bool,
    cost_cents: u32,
    summary: impl Into<String>,
    esc: Option<&'static str>,
    detail_tag: &'static str,
) -> WorkflowExecResult {
    WorkflowExecResult {
        status,
        receipt_confirmed,
        cost_cents,
        summary: summary.into(),
        escalation_reason: esc.map(str::to_owned),
        detail_tag,
    }
}

fn ok(summary: impl Into<String>) -> WorkflowExecResult {
    res_of(JobSt::Completed, true, 1, summary, None, "completed")
}
fn canc(summary: impl Into<String>) -> WorkflowExecResult {
    res_of(
        JobSt::Cancelled,
        false,
        0,
        summary,
        Some("cancelled"),
        "cancelled",
    )
}
fn blk(summary: impl Into<String>, tag: &'static str) -> WorkflowExecResult {
    res_of(JobSt::Blocked, false, 0, summary, Some(tag), tag)
}
fn esc(summary: impl Into<String>, tag: &'static str) -> WorkflowExecResult {
    res_of(JobSt::Escalated, false, 0, summary, Some(tag), tag)
}

fn linked_cancel(stop: &CancellationToken) -> watch::Receiver<bool> {
    let (tx, rx) = watch::channel(stop.is_cancelled());
    let stop_c = stop.clone();
    tokio::spawn(async move {
        tokio::select! {
            () = stop_c.cancelled() => { let _ = tx.send(true); }
            () = tx.closed() => {}
        }
    });
    rx
}

async fn commit_has_parent(root: &Path, rev: &str) -> bool {
    let t = rev.trim();
    if t.is_empty() || t.contains(':') || t.chars().any(char::is_whitespace) {
        return false;
    }
    let parent = format!("{t}^");
    matches!(
        git_hardened_output_capped(root, &["rev-parse", "--verify", "--end-of-options", &parent], 128).await,
        Ok((s, _)) if s.success()
    )
}

impl Core {
    // Only the person's project policy can opt in to executing historical project code.
    // Generic tool grants and repository files never select a verification profile.
    pub(super) fn maintenance_replay_profile(
        &self,
        project_id: &str,
    ) -> Option<TimeMachineVerifyProfile> {
        let policy = self.store.get_maintenance_policy(project_id).ok()??;
        if policy.paused
            || policy.revoked
            || !matches!(
                policy.mode,
                AutonomousMaintenanceMode::Autonomous | AutonomousMaintenanceMode::Continuous
            )
            || !policy
                .enabled_workflows
                .contains(&AutonomousWorkflow::TimeMachine)
        {
            return None;
        }
        let allowed = |name| policy.allowed_tools.iter().any(|tool| tool == name);
        match (
            allowed("time_machine_node_test"),
            allowed("time_machine_cargo_check_and_test"),
        ) {
            (true, false) => Some(TimeMachineVerifyProfile::NodeTest),
            (false, true) => Some(TimeMachineVerifyProfile::CargoCheckAndTest),
            _ => None,
        }
    }

    pub(super) async fn execute_autonomous_maintenance_job(
        self: &Arc<Self>,
        project_id: &str,
        is_git: bool,
        job: &AutonomousMaintenanceJob,
        runner_pin: Option<String>,
        stop: &CancellationToken,
    ) -> WorkflowExecResult {
        if stop.is_cancelled() {
            return canc("Autonomous maintenance cancelled before start");
        }
        if is_git
            && !matches!(
                job.source_revision.as_str(),
                "unversioned" | "runner" | "provisional" | ""
            )
        {
            let Ok(cur) = self.scenario_revision_blocking(project_id, None) else {
                return blk("Cannot verify queued revision", "blocked_missing_revision");
            };
            if cur != job.source_revision {
                return blk(
                    format!(
                        "Stale revision: queued for {} but HEAD is {cur}",
                        job.source_revision
                    ),
                    "stale_revision",
                );
            }
        }
        match job.workflow {
            AutonomousWorkflow::Counterexamples => {
                self.exec_cx_job(project_id, job, runner_pin, stop).await
            }
            AutonomousWorkflow::BugImmunity => {
                self.exec_immunity_job(project_id, is_git, job, stop).await
            }
            AutonomousWorkflow::FutureStateSimulator => {
                self.exec_future_state_job(project_id, is_git, job, stop)
                    .await
            }
            AutonomousWorkflow::IntentDebugger => self.exec_intent_debug_job(project_id, job),
            AutonomousWorkflow::ComplexityReduction => {
                self.exec_complexity_job(project_id, is_git, job).await
            }
            AutonomousWorkflow::TimeMachine => {
                self.exec_time_machine_job(project_id, is_git, job, stop)
                    .await
            }
        }
    }

    pub(super) fn pick_continuous_scenario(
        &self,
        project_id: &str,
        preferred_id: Option<&str>,
    ) -> Option<CounterexampleScenario> {
        let eligible = |s: &CounterexampleScenario| {
            s.superseded_by.is_none()
                && s.status == ScenarioStatus::Active
                && s.spec.fixture != CounterexampleFixture::ReviewsSwitchIdentityFixture
        };
        if let Some(id) = preferred_id {
            return self
                .store
                .counterexample_scenario(project_id, id, None)
                .ok()
                .filter(eligible);
        }
        let mut list = self.store.counterexample_scenarios(project_id).ok()?;
        list.retain(eligible);
        list.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        list.into_iter().next()
    }

    async fn exec_cx_job(
        self: &Arc<Self>,
        project_id: &str,
        job: &AutonomousMaintenanceJob,
        runner_pin: Option<String>,
        stop: &CancellationToken,
    ) -> WorkflowExecResult {
        let Some(sc) = self.pick_continuous_scenario(project_id, job.feature_key.as_deref()) else {
            return blk(
                "Unsupported: no eligible Counterexamples scenario to revalidate",
                "unsupported_no_eligible_scenario",
            );
        };
        match self
            .counterexample_run_continuous_revalidation(project_id, &sc, runner_pin, stop)
            .await
        {
            Ok(r) if matches!(r.status, RunStatus::Passed | RunStatus::Failed) => {
                let tag = if r.status == RunStatus::Passed {
                    "passed"
                } else {
                    "failed_finding_recorded"
                };
                ok(format!(
                    "Continuous revalidation {tag} for '{}' (run {})",
                    sc.title, r.id
                ))
            }
            Ok(r) if r.status == RunStatus::Cancelled => canc("Continuous revalidation cancelled"),
            Ok(r) => blk(
                r.error
                    .unwrap_or_else(|| "Continuous revalidation incomplete".into()),
                "blocked_inconclusive",
            ),
            Err(e) => blk(e.public_message(), "blocked_error"),
        }
    }

    async fn exec_immunity_job(
        self: &Arc<Self>,
        project_id: &str,
        is_git: bool,
        job: &AutonomousMaintenanceJob,
        stop: &CancellationToken,
    ) -> WorkflowExecResult {
        if self.crew.counterexamples.immunity_evaluator().is_none() {
            return blk(
                "Blocked: no Bug Immunity target evaluator configured",
                "blocked_missing_evaluator",
            );
        }
        let Ok(mut rules) = self.store.crew_immunity_rules(project_id) else {
            return blk(
                "Store error loading Bug Immunity rules",
                "blocked_store_error",
            );
        };
        rules.retain(|r| {
            matches!(
                r.state,
                ImmunityRuleState::Proposed | ImmunityRuleState::Active
            )
        });
        rules.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        let fk_pair = job
            .feature_key
            .as_deref()
            .and_then(|fk| fk.split_once(':'))
            .filter(|(l, r)| !l.is_empty() && !r.is_empty() && *l != "escape");
        let Some(rule) = (match fk_pair {
            Some((rid, _)) => rules.into_iter().find(|r| r.id == rid),
            None if job.feature_key.is_none() && job.trigger_origin == "scheduled_revalidation" => {
                rules.into_iter().next()
            }
            None => None,
        }) else {
            return blk("No eligible Immunity rule", "blocked_no_eligible_rule");
        };
        let Ok(project) = self.store.project(project_id) else {
            return blk("Blocked: project not found", "blocked_project");
        };
        let root = Path::new(&project.path);
        let component_id = fk_pair
            .map(|(_, c)| c.to_owned())
            .or_else(|| {
                IMMUNITY_TARGETS
                    .iter()
                    .find(|(_, p)| root.join(p).is_file())
                    .map(|(c, _)| (*c).to_owned())
            })
            .unwrap_or_else(|| rule.source_component.clone());
        let run_id = crate::util::new_id();
        let (stop_c, core_c, rid_c) = (stop.clone(), Arc::clone(self), run_id.clone());
        let cancel_task = tokio::spawn(async move {
            stop_c.cancelled().await;
            core_c.cancel_immunity_run(&rid_c);
        });
        let req = ImmunityEvaluationRequest {
            run_id: Some(run_id),
            rule_id: rule.id.clone(),
            target: ImmunityComponentCapability {
                component_id,
                owner_token_kind: "epoch".into(),
                start_op: "start".into(),
                transfer_op: "transfer".into(),
                complete_op: "complete".into(),
                state_probe_op: "probe".into(),
            },
            target_revision: (is_git
                && !matches!(job.source_revision.as_str(), "unversioned" | "runner" | ""))
            .then(|| job.source_revision.clone()),
            provisional: Some(true),
        };
        let res = self.crew_immunity_evaluate(project_id, req).await;
        cancel_task.abort();
        match res {
            Ok(rep) if rep.cancelled => canc("Bug Immunity evaluation cancelled"),
            Ok(rep) if rep.verdict == ImmunityVerdict::Inconclusive => blk(
                format!(
                    "Bug Immunity evaluation inconclusive for {} on {}",
                    rep.rule_id, rep.component_id
                ),
                "blocked_inconclusive",
            ),
            Ok(rep) => ok(format!(
                "Bug Immunity provisional check {} on {} -> {:?} (run {})",
                rep.rule_id, rep.component_id, rep.verdict, rep.run_id
            )),
            Err(e) => blk(e.public_message(), "blocked_immunity"),
        }
    }

    async fn exec_future_state_job(
        &self,
        project_id: &str,
        is_git: bool,
        job: &AutonomousMaintenanceJob,
        stop: &CancellationToken,
    ) -> WorkflowExecResult {
        let rev = is_git
            .then(|| job.source_revision.clone())
            .filter(|r| !matches!(r.as_str(), "unversioned" | "runner" | ""));
        let req = FutureStateRehearsalRequest {
            seed: 6030,
            scenario_kind: FutureStateScenarioKind::RealSchemaUpgradeCrash,
            operations: Vec::new(),
            fault_mode: None,
            source_revision: rev.clone(),
            target_revision: rev,
            max_steps: Some(12),
            budget_ms: Some(30_000),
        };
        match self
            .crew_futures_run_rehearsal(project_id, req, linked_cancel(stop))
            .await
        {
            Ok(r) if r.cancelled => canc("Future-State rehearsal cancelled"),
            Ok(r) if !r.valid_for_revision => blk(
                format!("Stale revision {} for Future-State rehearsal", r.revision),
                "stale_revision",
            ),
            Ok(r) if !r.crash_recovery_verified => blk(
                "Future-State crash recovery was not verified",
                "blocked_unverified_recovery",
            ),
            Ok(r) => ok(format!(
                "Future-State real schema rehearsal v{}..v{} crashVerified={} ({})",
                r.schema_from_version, r.schema_to_version, r.crash_recovery_verified, r.revision
            )),
            Err(e) => blk(e.public_message(), "blocked_future_state"),
        }
    }

    fn exec_intent_debug_job(
        &self,
        project_id: &str,
        job: &AutonomousMaintenanceJob,
    ) -> WorkflowExecResult {
        let Ok(decisions) = self.store.list_decisions(project_id) else {
            return blk(
                "Blocked: could not load architectural decisions",
                "blocked_store_error",
            );
        };
        let active: Vec<_> = decisions
            .into_iter()
            .filter(|d| {
                d.deleted_at.is_none()
                    && d.current_version
                        .as_ref()
                        .is_some_and(|v| v.lifecycle_state != DecisionLifecycleState::Superseded)
            })
            .collect();
        let Some(decision_id) = (match job
            .feature_key
            .as_deref()
            .and_then(|fk| fk.strip_prefix("decision:"))
        {
            Some(id) => active.iter().find(|d| d.id == id),
            None if job.feature_key.is_none() && job.trigger_origin == "scheduled_revalidation" => {
                active.first()
            }
            None => None,
        })
        .map(|d| d.id.clone()) else {
            return blk("No active decision", "blocked_no_active_decision");
        };
        let req = IntentDebugRequest {
            decision_id: Some(decision_id.clone()),
            target_revision: None,
            premises: Vec::new(),
            consumer_obligations: Vec::new(),
            observations: Vec::new(),
        };
        match self.crew_decision_intent_debug(project_id, &decision_id, req) {
            Ok(rep) if !rep.human_amendment_required => esc(
                "Intent Debugger requires human amendment",
                "invariant_human_amendment_required",
            ),
            Ok(rep) => ok(format!(
                "Intent Debugger {} ({:?}, {} auto sources)",
                rep.decision_id,
                rep.removal_assessment,
                rep.auto_discovered_sources.len()
            )),
            Err(e) => blk(e.public_message(), "blocked_intent_debug"),
        }
    }

    async fn exec_complexity_job(
        &self,
        project_id: &str,
        is_git: bool,
        job: &AutonomousMaintenanceJob,
    ) -> WorkflowExecResult {
        if !is_git {
            return blk("Complexity requires Git repo", "blocked_not_git");
        }
        let Ok(mut runs) = self.store.list_reality_runs(project_id) else {
            return blk("Store error loading Reality runs", "blocked_store_error");
        };
        runs.retain(|r| r.status != RealityRunStatus::Cancelled && r.candidates.len() >= 2);
        let Some(run) = (match job.feature_key.as_deref() {
            Some(id) => runs.into_iter().find(|r| r.id == id),
            None if job.trigger_origin == "scheduled_revalidation" => runs.into_iter().next(),
            None => None,
        }) else {
            return blk("No eligible Reality run", "blocked_no_eligible_reality_run");
        };
        let req = RealityComplexityRequest {
            min_decision_reduction_pct: Some(20),
            candidate_branches: None,
            touched_paths: None,
            measured_checks: None,
            budget_ms: Some(15_000),
        };
        match self
            .crew_reality_evaluate_complexity(project_id, &run.id, req)
            .await
        {
            Ok(rep) if !rep.human_adoption_required => esc(
                "Complexity requires human adoption",
                "invariant_human_adoption_required",
            ),
            Ok(rep) => ok(format!(
                "Complexity run {} (recommended={})",
                rep.run_id,
                rep.recommended_candidate.as_deref().unwrap_or("none")
            )),
            Err(e) => blk(e.public_message(), "blocked_complexity"),
        }
    }

    async fn exec_time_machine_job(
        &self,
        project_id: &str,
        is_git: bool,
        job: &AutonomousMaintenanceJob,
        stop: &CancellationToken,
    ) -> WorkflowExecResult {
        if !is_git {
            return blk("Time Machine requires Git repo", "blocked_not_git");
        }
        let Ok(project) = self.store.project(project_id) else {
            return blk("Blocked: project not found", "blocked_project");
        };
        let root = Path::new(&project.path);
        let target = job.feature_key.as_deref().unwrap_or(&job.source_revision);
        if !commit_has_parent(root, target).await {
            return blk("No non-root commit", "blocked_no_non_root_commit");
        }
        let req = TimeMachineReplayRequest {
            target_commit: target.to_owned(),
            tip_ref: Some(job.source_revision.clone()),
            max_commits: Some(DEFAULT_MAX_TIME_MACHINE_COMMITS),
            timeout_ms: Some(30_000),
            verify_profile: self.maintenance_replay_profile(project_id),
        };
        match self
            .crew_time_machine_replay(project_id, req, linked_cancel(stop))
            .await
        {
            Ok(r) if !r.source_repo_untouched => esc(
                "Time Machine mutated source repo",
                "invariant_source_repo_untouched",
            ),
            Ok(_) if stop.is_cancelled() => canc("Time Machine replay cancelled"),
            Ok(r)
                if r.status == TimeMachineReplayStatus::CompletedClean
                    && !r.behaviorally_verified =>
            {
                blk(
                    format!(
                        "Time Machine {} unverified (build={:?}, test={:?})",
                        r.target_commit, r.build_status, r.test_status
                    ),
                    "blocked_unverified_replay",
                )
            }
            Ok(r) => match r.status {
                TimeMachineReplayStatus::CompletedClean
                | TimeMachineReplayStatus::StoppedIncompatible => ok(format!(
                    "Time Machine {} ({:?}, gitOk={}, build={:?}, test={:?}, verified={})",
                    r.target_commit,
                    r.status,
                    r.git_replay_ok,
                    r.build_status,
                    r.test_status,
                    r.behaviorally_verified
                )),
                TimeMachineReplayStatus::StoppedAmbiguous => {
                    if stop.is_cancelled()
                        || r.dependency_trace
                            .iter()
                            .any(|e| e.reason.to_ascii_lowercase().contains("cancel"))
                    {
                        canc("Time Machine replay cancelled")
                    } else {
                        blk(
                            format!(
                                "Time Machine ambiguous {} ({:?}/{:?})",
                                r.target_commit, r.build_status, r.test_status
                            ),
                            "blocked_ambiguous_or_timeout",
                        )
                    }
                }
            },
            Err(e) => blk(e.public_message(), "blocked_time_machine"),
        }
    }
}
