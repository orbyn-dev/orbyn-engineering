//! Independent verification runs for automatic Counterexamples repair.

use std::sync::Arc;

use orbyn_contracts::{
    Confidence, CounterexampleFinding, CounterexampleRun, CounterexampleRunReport, FindingState,
    FindingVerification, RunStatus, RunnerIdentity, ScenarioStatus,
};
use orbyn_crew::counterexamples::{Budget as EngineBudget, generate_schedules, unseen_variation};
use tokio::sync::watch;

use super::super::finding::MAX_FAILED_REPAIRS;
use super::super::runtime::{RepairBuild, engine_spec, execute_schedule_on_build, summary_for};
use crate::app::Core;
use crate::error::Result;
use crate::util::{new_id, now};

const VERIFY_SINGLE_TIMEOUT_MS: u64 = 30_000;
const VERIFY_BUDGET_FLOOR_MS: u64 = 10_000;
const VERIFY_BUDGET_CEILING_MS: u64 = 120_000;
const VERIFY_MAX_SCHEDULES: u32 = 8;
const VERIFY_REPEATS: u32 = 3;

impl Core {
    /// Claims one verification check atomically, replays the unchanged scenario and one unseen
    /// timing variation through the approved runner, persists both runs and records the verdict.
    pub(crate) async fn counterexample_verify_with_runs(
        self: &Arc<Self>,
        finding: &CounterexampleFinding,
        verifier_task_id: &str,
    ) -> Result<()> {
        let project = finding.project_id.clone();
        self.counterexample_access(&project)?;
        let mut started = false;
        let claimed = self.store.counterexample_transition_for_repair(
            &project,
            &finding.id,
            "verification-start",
            self.repair_guard(finding)?,
            |row| {
                if row.state != FindingState::Verifying {
                    return Ok(());
                }
                let Some(assignment) = row.assignment.as_mut() else {
                    return Ok(());
                };
                if assignment.verifier_task_id.as_deref() != Some(verifier_task_id)
                    || assignment.verification_started
                {
                    return Ok(());
                }
                assignment.verification_started = true;
                started = true;
                Ok(())
            },
        );
        let claimed = match claimed {
            Err(crate::error::CoreError::Stale(_)) if super::proof::guarded(finding) => {
                return self.block_repair_task(finding, verifier_task_id);
            }
            other => other?,
        };
        let claimed_now = claimed.state == FindingState::Verifying
            && claimed.assignment.as_ref().is_some_and(|assignment| {
                assignment.verifier_task_id.as_deref() == Some(verifier_task_id)
                    && assignment.verification_started
            });
        if !started || !claimed_now {
            return Ok(());
        }
        let started_verify = std::time::Instant::now();
        let outcome = match self
            .counterexample_run_verification(&claimed, verifier_task_id)
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                tracing::warn!(%error, finding = %finding.id, "Counterexample verification failed to run");
                None
            }
        };
        let elapsed_secs = started_verify
            .elapsed()
            .as_secs()
            .try_into()
            .unwrap_or(u32::MAX)
            .max(1);
        let Some((verification, passed)) = outcome else {
            // No usable fresh observation: no attempt is spent and no verdict is invented. Clear
            // the verifier task and claim and escalate with a person-facing Needs you row rather
            // than leaving the finding stuck in Verifying.
            return self
                .counterexample_escalate_blocked_verification(
                    &project,
                    &finding.id,
                    verifier_task_id,
                )
                .await;
        };
        self.counterexample_record_verification(
            &claimed,
            verifier_task_id,
            verification,
            passed,
            elapsed_secs,
        )
        .await
    }

    async fn counterexample_escalate_blocked_verification(
        self: &Arc<Self>,
        project: &str,
        finding_id: &str,
        verifier_task_id: &str,
    ) -> Result<()> {
        let updated = self.store.counterexample_transition_finding(
            project,
            finding_id,
            "verification-blocked",
            |row| {
                if row.state != FindingState::Verifying {
                    return Ok(());
                }
                let Some(assignment) = row.assignment.as_mut() else {
                    return Ok(());
                };
                if assignment.verifier_task_id.as_deref() != Some(verifier_task_id)
                    || !assignment.verification_started
                {
                    return Ok(());
                }
                assignment.verification_started = false;
                assignment.verifier_task_id = None;
                row.state = FindingState::Escalated;
                Ok(())
            },
        )?;
        if updated.state == FindingState::Escalated {
            self.escalate_counterexample_finding(&updated);
            self.settle_autonomous_counterexample_job(
                &updated.project_id,
                &updated.scenario_id,
                &updated.source_revision,
                false,
                "Independent verification blocked or runner unavailable",
                Some("verification runner unavailable or blocked"),
                1,
                1,
            );
        }
        Ok(())
    }

    /// Runs the unchanged scenario schedule and one unseen timing variation, persisting each run.
    /// Returns `None` when no fresh, conclusive observation was produced.
    async fn counterexample_run_verification(
        &self,
        finding: &CounterexampleFinding,
        verifier_task_id: &str,
    ) -> Result<Option<(FindingVerification, bool)>> {
        let project = finding.project_id.as_str();
        let scenario = self.store.counterexample_scenario(
            project,
            &finding.scenario_id,
            Some(finding.scenario_version),
        )?;
        let status_ok = scenario.status == ScenarioStatus::Active
            || (scenario.status == ScenarioStatus::Draft
                && self.allows_provisional_counterexample_repair(project, scenario.spec.fixture));
        if scenario.digest != finding.scenario_digest || !status_ok {
            return Ok(None);
        }
        let status = self.counterexample_runner_status().await;
        let Some(capabilities) = status.capabilities else {
            return Ok(None);
        };
        let Some(fixture) = capabilities
            .fixtures
            .iter()
            .find(|one| one.fixture == scenario.spec.fixture)
        else {
            return Ok(None);
        };
        if fixture.digest != scenario.fixture_digest {
            return Ok(None);
        }
        let Some(runner) = self.crew.counterexamples.runner() else {
            return Ok(None);
        };
        if let Some(pin) = self
            .store
            .get_maintenance_policy(project)?
            .filter(|p| {
                p.mode != orbyn_contracts::AutonomousMaintenanceMode::Off && !p.paused && !p.revoked
            })
            .and_then(|p| p.approved_runner_digest)
            && !pin.eq_ignore_ascii_case(&capabilities.digest)
        {
            return Ok(None);
        }
        let budget = EngineBudget {
            max_schedules: capabilities.max_schedules.clamp(1, VERIFY_MAX_SCHEDULES),
            repeats: VERIFY_REPEATS,
            budget_ms: capabilities
                .budget_ms
                .clamp(VERIFY_BUDGET_FLOOR_MS, VERIFY_BUDGET_CEILING_MS),
        };
        let mut spec = engine_spec(&scenario, budget);
        let ceiling = spec.fixture.cost_ceiling();
        let budget = EngineBudget {
            max_schedules: budget.max_schedules.min(ceiling.max_schedules),
            repeats: budget.repeats.min(ceiling.repeats),
            budget_ms: budget.budget_ms.min(ceiling.budget_ms),
        };
        spec.budget = budget;
        let plans = generate_schedules(&spec, &budget);
        let Some(base) = plans.into_iter().next() else {
            return Ok(None);
        };
        let Some(unseen) = unseen_variation(&spec, &base) else {
            return Ok(None);
        };
        let expected = RunnerIdentity {
            name: capabilities.name.clone(),
            version: capabilities.version.clone(),
            digest: capabilities.digest.clone(),
        };
        let mut build = if super::proof::guarded(finding) {
            if !capabilities.supports_variants {
                return Ok(None);
            }
            let (variant, tree) = self.repair_variant(finding).await?;
            Some(RepairBuild {
                variant,
                tree,
                observed: None,
            })
        } else {
            None
        };
        let revision = if let Some(build) = &build {
            let Some(commit) = build.variant.a.revision.clone() else {
                return Ok(None);
            };
            commit
        } else {
            self.scenario_revision(project, finding.thread_id.as_deref())
                .await?
        };
        let timeout_ms = VERIFY_SINGLE_TIMEOUT_MS.min(budget.budget_ms);
        let mut executions = Vec::new();
        let mut passed = true;
        let guard = self.repair_guard(finding)?;
        for schedule in [&base, &unseen] {
            let (_cancel_tx, cancel_rx) = watch::channel(false);
            if guard.is_some() {
                // An unchanged row makes this a check only. A pause during the first replay
                // permanently cancels this job even if maintenance has since resumed.
                self.store.counterexample_transition_for_repair(
                    project,
                    &finding.id,
                    "verification-check",
                    guard.clone(),
                    |row| {
                        if row.state != FindingState::Verifying
                            || row.assignment != finding.assignment
                        {
                            return Err(crate::error::CoreError::Stale(
                                "Verifier task changed.".into(),
                            ));
                        }
                        Ok(())
                    },
                )?;
            }
            let executed = match execute_schedule_on_build(
                &runner,
                &scenario,
                &spec,
                schedule,
                timeout_ms,
                cancel_rx,
                &expected,
                build.as_mut(),
            )
            .await
            {
                Ok(executed) => executed,
                Err(failure) => {
                    tracing::debug!(
                        reason = %self.counterexample_runner_reason(&failure.reason, 240),
                        "Counterexample verification produced no usable fresh observation"
                    );
                    return Ok(None);
                }
            };
            let verdict = executed.result.verdict;
            if verdict == orbyn_crew::counterexamples::Verdict::Inconclusive {
                return Ok(None);
            }
            passed = passed && verdict == orbyn_crew::counterexamples::Verdict::Pass;
            executions.push((schedule, executed));
        }
        // Two conclusive observations (the scenario and the unseen variation) are the evidence.
        // Agreeing observations are Repeatable; a disagreement is Unstable, never a single-run
        // Repeatable claim.
        let first_pass =
            executions[0].1.result.verdict == orbyn_crew::counterexamples::Verdict::Pass;
        let second_pass =
            executions[1].1.result.verdict == orbyn_crew::counterexamples::Verdict::Pass;
        let confidence = if first_pass == second_pass {
            Confidence::Repeatable
        } else {
            Confidence::Unstable
        };
        let mut run_ids = Vec::new();
        for (schedule, executed) in &executions {
            let run_passed = executed.result.verdict == orbyn_crew::counterexamples::Verdict::Pass;
            let started = now();
            let finished = now();
            let report = CounterexampleRunReport {
                schedules_planned: 1,
                schedules_run: 1,
                results: vec![summary_for(schedule, executed)],
                reduced: None,
                confidence,
                budget_ms: budget.budget_ms,
                elapsed_ms: executed.duration_ms,
            };
            let run = CounterexampleRun {
                id: new_id(),
                project_id: project.to_owned(),
                scenario_id: scenario.id.clone(),
                scenario_version: scenario.version,
                digest: scenario.digest.clone(),
                fixture: scenario.spec.fixture,
                fixture_digest: scenario.fixture_digest.clone(),
                revision: revision.clone(),
                status: if run_passed {
                    RunStatus::Passed
                } else {
                    RunStatus::Failed
                },
                report: Some(report),
                runner: Some(expected.clone()),
                error: None,
                thread_id: finding.thread_id.clone(),
                started_at: Some(started.clone()),
                finished_at: Some(finished.clone()),
                created_at: started,
                updated_at: finished,
            };
            self.store.counterexample_insert_run(&run)?;
            run_ids.push(run.id);
        }
        let verifier_bot_id = finding
            .assignment
            .as_ref()
            .and_then(|assignment| assignment.verifier_bot_id.clone())
            .unwrap_or_default();
        if verifier_bot_id.is_empty() {
            return Ok(None);
        }
        let verification = FindingVerification {
            verifier_bot_id,
            task_id: Some(verifier_task_id.to_owned()),
            run_id: run_ids.first().cloned(),
            variation_run_id: run_ids.get(1).cloned(),
            passed,
            recorded_at: now(),
        };
        Ok(Some((verification, passed)))
    }

    async fn counterexample_record_verification(
        self: &Arc<Self>,
        finding: &CounterexampleFinding,
        verifier_task_id: &str,
        verification: FindingVerification,
        passed: bool,
        elapsed_secs: u32,
    ) -> Result<()> {
        let project = finding.project_id.clone();
        let previous_task_id = finding
            .assignment
            .as_ref()
            .and_then(|assignment| assignment.task_id.clone());
        let previous_verifier_task_id = finding
            .assignment
            .as_ref()
            .and_then(|assignment| assignment.verifier_task_id.clone());
        let mut just_escalated = false;
        let mut redispatch = false;
        let updated = self.store.counterexample_transition_for_repair(
            &project,
            &finding.id,
            if passed {
                "verify-auto-pass"
            } else {
                "verify-auto-fail"
            },
            self.repair_guard(finding)?,
            |row| {
                if row.state != FindingState::Verifying {
                    return Ok(());
                }
                let Some(assignment) = row.assignment.as_ref() else {
                    return Ok(());
                };
                if assignment.verifier_task_id.as_deref() != Some(verifier_task_id)
                    || !assignment.verification_started
                {
                    return Ok(());
                }
                if passed {
                    row.state = FindingState::Verified;
                    row.verification = Some(verification.clone());
                } else {
                    row.attempts = row.attempts.saturating_add(1);
                    row.verification = Some(verification.clone());
                    if row.attempts >= MAX_FAILED_REPAIRS {
                        just_escalated = true;
                        row.state = FindingState::Escalated;
                    } else {
                        row.state = FindingState::Assigned;
                        redispatch = true;
                    }
                    if redispatch && let Some(assignment) = row.assignment.as_mut() {
                        assignment.task_id = None;
                        assignment.verifier_task_id = None;
                        assignment.verification_started = false;
                    }
                }
                Ok(())
            },
        );
        let updated = match updated {
            Err(crate::error::CoreError::Stale(_)) if super::proof::guarded(finding) => {
                return self.block_repair_task(finding, verifier_task_id);
            }
            other => other?,
        };
        if updated.state == FindingState::Verified {
            self.settle_autonomous_counterexample_job(
                &project,
                &updated.scenario_id,
                &updated.source_revision,
                true,
                &format!(
                    "Verified provisional counterexample repair '{}'",
                    updated.title
                ),
                None,
                elapsed_secs,
                1,
            );
        }
        if just_escalated {
            self.escalate_counterexample_finding(&updated);
            self.settle_autonomous_counterexample_job(
                &project,
                &updated.scenario_id,
                &updated.source_revision,
                false,
                "Repair attempt limit (2) exhausted",
                Some("repair attempt limit (2) exhausted; escalated to human owner"),
                elapsed_secs,
                1,
            );
        }
        if redispatch {
            self.advance_autonomous_repair_attempt(
                &project,
                &updated.scenario_id,
                &updated.source_revision,
                &updated.digest,
                updated.attempts.saturating_add(1),
                elapsed_secs,
                1,
            );
            self.counterexample_redispatch_owner(
                &project,
                &updated.id,
                previous_task_id,
                previous_verifier_task_id,
            )
            .await?;
        }
        Ok(())
    }

    pub(super) fn escalate_counterexample_and_settle_job(
        self: &Arc<Self>,
        finding: &CounterexampleFinding,
        summary: &str,
        reason: &str,
    ) {
        self.escalate_counterexample_finding(finding);
        self.settle_autonomous_counterexample_job(
            &finding.project_id,
            &finding.scenario_id,
            &finding.source_revision,
            false,
            summary,
            Some(reason),
            1,
            1,
        );
    }
}
