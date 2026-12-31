//! Counterexamples run lifecycle: admission, bounded schedule execution through the approved
//! runner, frame judging, shrinking, fresh-repeat stability, evidence persistence and the inline
//! finding event. A missing, failed, cancelled, stale or interrupted run never becomes a pass.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    AutonomousJobStatus, AutonomousWorkflow, Confidence, CounterexampleFixture, CounterexampleRun,
    CounterexampleRunReport, CounterexampleScenario, FindingState, RunStatus, RunnerIdentity,
    ScenarioRunStart, ScenarioStatus,
};
use orbyn_crew::counterexamples::{
    Budget as EngineBudget, ScenarioSpec as EngineSpec, Schedule, generate_schedules,
};
use tokio::sync::watch;
use tokio::time::Instant;

pub(crate) mod convert;
mod events;
mod replay;

pub(super) use convert::{engine_spec, summary_for};
pub(super) use replay::{RepairBuild, execute_schedule_on_build};

use super::runner::ScenarioRunner;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

/// The plan's bounds: at most eight schedules, three fresh repeats and a two-minute replay budget.
const MAX_SCHEDULES: u32 = 8;
const REPEATS: u32 = 3;
const REPLAY_BUDGET_MS: u64 = 120_000;
const MIN_SCHEDULE_TIMEOUT_MS: u64 = 2_000;
const MAX_SINGLE_SCHEDULE_MS: u64 = 30_000;
/// Reduction candidates tried in one run before accepting the current schedule.
const REDUCTION_ATTEMPTS: u32 = 8;

struct ReplayOutcome {
    status: RunStatus,
    report: Option<CounterexampleRunReport>,
    runner: Option<RunnerIdentity>,
    error: Option<String>,
}

impl Core {
    /// Runner diagnostics are untrusted data: fold control characters and whitespace to one line,
    /// redact with the display redactor and cap the length before they enter a persisted report,
    /// comparison error or event. Raw stderr is never stored verbatim.
    pub(super) fn counterexample_runner_reason(&self, raw: &str, max: usize) -> String {
        let folded: String = raw
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let one_line = folded.split_whitespace().collect::<Vec<_>>().join(" ");
        // The fixed secret detectors always run; the project's display redactor adds configured
        // terms. Neither the raw stderr nor an unredacted secret may reach a report or event.
        let locked = crate::redaction::Redactor::locked().dotted(&one_line);
        let redacted = self
            .display_redactor()
            .map(|redactor| redactor.dotted(&locked))
            .unwrap_or(locked);
        redacted.chars().take(max).collect()
    }

    /// Admits one bounded exploration run for an `Active` scenario.
    pub async fn crew_counterexample_start(
        self: &Arc<Self>,
        project: &str,
        scenario_id: &str,
        body: ScenarioRunStart,
    ) -> Result<CounterexampleRun> {
        Ok(self
            .counterexample_start_inner(project, scenario_id, body, false, None, None)
            .await?
            .0)
    }

    /// Admits one provisional run for a `Draft` scenario under an active autonomous policy.
    pub async fn crew_counterexample_start_provisional(
        self: &Arc<Self>,
        project: &str,
        scenario_id: &str,
        body: ScenarioRunStart,
    ) -> Result<CounterexampleRun> {
        Ok(self
            .counterexample_start_provisional_with_job(project, scenario_id, body)
            .await?
            .0)
    }

    pub(crate) async fn counterexample_start_provisional_with_job(
        self: &Arc<Self>,
        project: &str,
        scenario_id: &str,
        body: ScenarioRunStart,
    ) -> Result<(CounterexampleRun, String)> {
        let (run, job_key) = self
            .counterexample_start_inner(project, scenario_id, body, true, None, None)
            .await?;
        Ok((run, job_key.unwrap_or_default()))
    }

    /// Executes one bounded revalidation inline for the `Continuous` background tick.
    pub(in crate::crew) async fn counterexample_run_continuous_revalidation(
        self: &Arc<Self>,
        project: &str,
        scenario: &CounterexampleScenario,
        runner_digest_pin: Option<String>,
        stop: &tokio_util::sync::CancellationToken,
    ) -> Result<CounterexampleRun> {
        let body = ScenarioRunStart {
            digest: scenario.digest.clone(),
            thread_id: scenario.source.thread_id.clone(),
        };
        Ok(self
            .counterexample_start_inner(
                project,
                &scenario.id,
                body,
                false,
                Some(stop),
                Some(runner_digest_pin),
            )
            .await?
            .0)
    }

    async fn counterexample_start_inner(
        self: &Arc<Self>,
        project: &str,
        scenario_id: &str,
        body: ScenarioRunStart,
        allow_provisional: bool,
        await_inline_stop: Option<&tokio_util::sync::CancellationToken>,
        continuous_pin: Option<Option<String>>,
    ) -> Result<(CounterexampleRun, Option<String>)> {
        self.counterexample_access(project)?;
        let scenario = self
            .store
            .counterexample_scenario(project, scenario_id, None)?;
        if scenario.digest != body.digest {
            return Err(CoreError::Stale(
                "The scenario changed. Reopen it before starting a run.".into(),
            ));
        }
        if scenario.status == ScenarioStatus::Retired {
            return Err(CoreError::Invalid(
                "A retired scenario cannot run. Revise it or create another.".into(),
            ));
        }
        let (policy_pin, provisional_job_key) = if let Some(pin) = continuous_pin {
            if scenario.spec.fixture
                == orbyn_contracts::CounterexampleFixture::ReviewsSwitchIdentityFixture
            {
                return Err(CoreError::Invalid(
                    "The calibration fixture cannot run continuously.".into(),
                ));
            }
            (pin, None)
        } else if allow_provisional {
            let norm = super::scenario::normalize_spec(&scenario.spec)?;
            let digest_ok = scenario.fixture_digest
                == super::scenario::fixture_digest(norm.fixture)
                && scenario.digest == super::scenario::scenario_digest(&scenario.title, &norm);
            let (pin, job_key) =
                self.validate_provisional_counterexample(project, &scenario, digest_ok)?;
            (pin, Some(job_key))
        } else if scenario.status != ScenarioStatus::Active {
            return Err(CoreError::Invalid(
                "Accept the draft before running it.".into(),
            ));
        } else {
            (None, None)
        };
        if let Some(thread_id) = &body.thread_id {
            let thread = self.store.thread(thread_id)?;
            if thread.project_id != project {
                return Err(CoreError::NotFound("thread".into()));
            }
            if thread
                .lifecycle
                .as_ref()
                .and_then(|life| life.archived_at.as_ref())
                .is_some()
            {
                return Err(CoreError::ThreadArchived);
            }
        }
        let status = self.counterexample_runner_status().await;
        let Some(capabilities) = status.capabilities else {
            return Err(CoreError::Invalid(status.reason.unwrap_or_else(|| {
                "No Counterexamples runner is available on this device.".into()
            })));
        };
        let Some(fixture) = capabilities
            .fixtures
            .iter()
            .find(|one| one.fixture == scenario.spec.fixture)
        else {
            return Err(CoreError::Invalid(
                "The Counterexamples runner cannot observe this scenario's fixture.".into(),
            ));
        };
        if fixture.digest != scenario.fixture_digest {
            return Err(CoreError::Invalid(
                "The Counterexamples runner reports a different fixture version.".into(),
            ));
        }
        let Some(runner) = self.crew.counterexamples.runner() else {
            return Err(CoreError::Invalid(
                "No Counterexamples runner is available on this device.".into(),
            ));
        };
        if let Some(pin) = policy_pin.as_deref()
            && !pin.eq_ignore_ascii_case(&capabilities.digest)
        {
            return Err(CoreError::Invalid(
                "Counterexamples runner digest does not match autonomous policy.".into(),
            ));
        }
        let mut budget = EngineBudget {
            max_schedules: capabilities.max_schedules.clamp(1, MAX_SCHEDULES),
            repeats: REPEATS,
            budget_ms: capabilities.budget_ms.clamp(10_000, REPLAY_BUDGET_MS),
        };
        let mut spec = engine_spec(&scenario, budget);
        // Each fixture has a cost ceiling: the P6 hand-authored fixtures run at most two schedules
        // within a 30-second replay budget regardless of the runner's advertised allowance.
        let ceiling = spec.fixture.cost_ceiling();
        budget.max_schedules = budget.max_schedules.min(ceiling.max_schedules);
        budget.repeats = budget.repeats.min(ceiling.repeats);
        budget.budget_ms = budget.budget_ms.min(ceiling.budget_ms);
        spec.budget = budget;
        let plans = generate_schedules(&spec, &budget);
        if plans.is_empty() {
            return Err(CoreError::Invalid(
                "The scenario could not be scheduled.".into(),
            ));
        }
        let revision = self
            .scenario_revision(project, body.thread_id.as_deref())
            .await?;
        let created = now();
        let run_id = new_id();
        let run = CounterexampleRun {
            id: run_id.clone(),
            project_id: project.to_owned(),
            scenario_id: scenario.id.clone(),
            scenario_version: scenario.version,
            digest: scenario.digest.clone(),
            fixture: scenario.spec.fixture,
            fixture_digest: scenario.fixture_digest.clone(),
            revision,
            status: RunStatus::Running,
            report: None,
            runner: None,
            error: None,
            thread_id: body.thread_id.clone(),
            started_at: Some(created.clone()),
            finished_at: None,
            created_at: created.clone(),
            updated_at: created,
        };
        let cancel = self.crew.counterexamples.register_cancel(&run_id);
        if let Err(error) = self.store.counterexample_insert_run(&run) {
            self.crew.counterexamples.finish_cancel(&run_id);
            return Err(error);
        }
        if let Some(key) = provisional_job_key.as_deref() {
            self.record_provisional_execution_started(project, key, &run.id, &run.revision);
        }
        let expected = RunnerIdentity {
            name: capabilities.name.clone(),
            version: capabilities.version.clone(),
            digest: capabilities.digest.clone(),
        };
        let admitted = run.clone();
        if let Some(stop) = await_inline_stop {
            let fut = self.clone().counterexample_finish(
                run, scenario, spec, plans, budget, cancel, runner, expected, None, true,
            );
            tokio::pin!(fut);
            tokio::select! {
                res = &mut fut => res?,
                () = stop.cancelled() => {
                    self.crew.counterexamples.cancel(&admitted.id);
                    fut.await?;
                }
            }
            let settled = self.store.counterexample_run(project, &admitted.id)?;
            return Ok((settled, provisional_job_key));
        }
        let core = self.clone();
        let job_key_clone = provisional_job_key.clone();
        tokio::spawn(async move {
            if let Err(error) = core
                .counterexample_finish(
                    run,
                    scenario,
                    spec,
                    plans,
                    budget,
                    cancel,
                    runner,
                    expected,
                    job_key_clone,
                    false,
                )
                .await
            {
                tracing::warn!(%error, "a Counterexamples run could not finish");
            }
        });
        Ok((admitted, provisional_job_key))
    }

    #[allow(clippy::too_many_arguments)]
    async fn counterexample_finish(
        self: Arc<Self>,
        run: CounterexampleRun,
        scenario: CounterexampleScenario,
        spec: EngineSpec,
        plans: Vec<Schedule>,
        budget: EngineBudget,
        cancel: watch::Receiver<bool>,
        runner: Arc<dyn ScenarioRunner>,
        expected: RunnerIdentity,
        provisional_job_key: Option<String>,
        scheduled: bool,
    ) -> Result<()> {
        let started_at = Instant::now();
        let deadline = started_at + Duration::from_millis(budget.budget_ms);
        let outcome = self
            .counterexample_replay(
                &scenario, &spec, &plans, &budget, deadline, cancel, runner, &expected,
            )
            .await;
        self.crew.counterexamples.finish_cancel(&run.id);
        let elapsed_secs = started_at
            .elapsed()
            .as_secs()
            .try_into()
            .unwrap_or(u32::MAX)
            .max(1);
        self.counterexample_settle(
            &run,
            &scenario,
            outcome,
            elapsed_secs,
            provisional_job_key.as_deref(),
            scheduled,
        )
        .await
    }
}

impl Core {
    fn settle_draft_job(
        &self,
        run: &CounterexampleRun,
        scenario: &CounterexampleScenario,
        job_key: Option<&str>,
        status: AutonomousJobStatus,
        elapsed_secs: u32,
    ) {
        if scenario.status == ScenarioStatus::Draft && job_key.is_some() {
            self.record_provisional_execution_spend(
                &run.project_id,
                job_key,
                &run.id,
                &run.revision,
                status,
                elapsed_secs,
                u32::from(status == AutonomousJobStatus::Completed),
            );
        }
    }

    /// Persists the replay outcome only while the run is still running; a cancellation wins.
    /// A scenario change or revoked trust makes the run stale, never a pass or a finding.
    async fn counterexample_settle(
        self: &Arc<Self>,
        run: &CounterexampleRun,
        scenario: &CounterexampleScenario,
        outcome: ReplayOutcome,
        elapsed_secs: u32,
        provisional_job_key: Option<&str>,
        scheduled: bool,
    ) -> Result<()> {
        let finished = now();
        let current = self
            .store
            .counterexample_scenario(&run.project_id, &run.scenario_id, None);
        let inputs_current = matches!(&current, Ok(c) if c.version == run.scenario_version && c.digest == run.digest);
        let not_retired = matches!(&current, Ok(c) if c.status != ScenarioStatus::Retired);
        let trusted = self.counterexample_access(&run.project_id).is_ok();
        if !inputs_current || !not_retired || !trusted {
            let reason = if !trusted {
                "The project is no longer trusted."
            } else if !inputs_current {
                "The scenario changed during the run."
            } else {
                "The scenario was retired during the run."
            };
            let settled = self.store.counterexample_transition_run(
                &run.project_id,
                &run.id,
                "stale",
                |row| {
                    if row.status == RunStatus::Running {
                        row.status = RunStatus::Stale;
                        row.error = Some(reason.into());
                        row.finished_at = Some(finished.clone());
                    }
                    Ok(())
                },
            );
            if settled.is_err() {
                let _ = self
                    .store
                    .counterexample_interrupt_run(&run.project_id, &run.id);
            }
            self.settle_draft_job(
                run,
                scenario,
                provisional_job_key,
                AutonomousJobStatus::Blocked,
                elapsed_secs,
            );
            return settled.map(|_| ());
        }
        let projected = (outcome.status == RunStatus::Failed).then(|| {
            let mut p = run.clone();
            p.status = outcome.status;
            p.report = outcome.report.clone();
            p.runner = outcome.runner.clone();
            p.error = outcome.error.clone();
            p.finished_at = Some(finished.clone());
            p
        });
        let finding = projected
            .as_ref()
            .and_then(|p| p.report.as_ref().map(|r| (p, r)))
            .and_then(|(p, r)| super::finding_from_run(scenario, p, r));
        let events = finding
            .as_ref()
            .map(events::finding_events)
            .unwrap_or_default();
        let finding_for_tx = finding.as_ref().map(|f| (f, events));
        let settled = self.store.counterexample_settle_run(
            &run.project_id,
            &run.id,
            "finish",
            move |row| {
                if row.status != RunStatus::Running {
                    return Ok(());
                }
                row.status = outcome.status;
                row.report = outcome.report.clone();
                row.runner = outcome.runner.clone();
                row.error = outcome.error.clone();
                row.finished_at = Some(finished.clone());
                Ok(())
            },
            finding_for_tx,
        );
        let settled_run = match settled {
            Ok(row) => row,
            Err(error) => {
                let _ = self
                    .store
                    .counterexample_interrupt_run(&run.project_id, &run.id);
                self.settle_draft_job(
                    run,
                    scenario,
                    provisional_job_key,
                    AutonomousJobStatus::Blocked,
                    elapsed_secs,
                );
                return Err(error);
            }
        };
        let final_status = match settled_run.status {
            RunStatus::Passed | RunStatus::Failed => AutonomousJobStatus::Completed,
            RunStatus::Cancelled => AutonomousJobStatus::Cancelled,
            _ => AutonomousJobStatus::Blocked,
        };
        self.settle_draft_job(
            run,
            scenario,
            provisional_job_key,
            final_status,
            elapsed_secs,
        );
        if let Ok(Some(created)) = self
            .store
            .counterexample_finding_for_run(&run.project_id, &run.id)
            && created.state == FindingState::Open
            && created.assignment.is_none()
        {
            if created.confidence == Confidence::Repeatable
                && scenario.spec.fixture != CounterexampleFixture::ReviewsSwitchIdentityFixture
            {
                self.trigger_autonomous_hook_failsafe(
                    &run.project_id,
                    AutonomousWorkflow::TimeMachine,
                    "reproducible_regression",
                    Some(&run.revision),
                    &format!("tm:{}", created.digest),
                    Some(run.revision.clone()),
                    "counterexample_settle",
                );
            }
            // Continuous revalidation has an ObserveCheck grant only. Persist its finding,
            // but never hand an Active scenario to the standalone repair dispatcher.
            if scheduled {
                return Ok(());
            }
            let core = self.clone();
            let (project, finding_id) = (created.project_id, created.id);
            let draft_info = (scenario.status == ScenarioStatus::Draft).then(|| {
                (
                    scenario.id.clone(),
                    scenario.spec.fixture,
                    run.revision.clone(),
                    created.digest.clone(),
                )
            });
            tokio::spawn(async move {
                if let Some((sid, fixture, rev, digest)) = draft_info {
                    core.dispatch_provisional_counterexample_finding(
                        &project,
                        &sid,
                        fixture,
                        &rev,
                        &finding_id,
                        &digest,
                    )
                    .await;
                } else if let Err(error) = core
                    .counterexample_auto_dispatch_finding(&project, &finding_id)
                    .await
                {
                    tracing::debug!(%error, finding = %finding_id, "automatic Counterexample repair was not dispatched");
                }
            });
        }
        Ok(())
    }

    pub fn crew_counterexample_run(&self, project: &str, id: &str) -> Result<CounterexampleRun> {
        self.counterexample_access(project)?;
        self.store.counterexample_run(project, id)
    }

    /// A person removes one finished run that no finding references.
    pub fn crew_counterexample_delete_run(&self, project: &str, id: &str) -> Result<()> {
        self.counterexample_access(project)?;
        self.store.counterexample_delete_run(project, id)
    }

    /// Cancels a live run and signals its runner process. A finished run cannot be cancelled and
    /// a late result cannot overwrite the cancellation.
    pub fn crew_counterexample_cancel(
        &self,
        project: &str,
        run_id: &str,
    ) -> Result<CounterexampleRun> {
        self.counterexample_access(project)?;
        let run = self.store.counterexample_run(project, run_id)?;
        let record = match run.status {
            RunStatus::Proposed | RunStatus::Running => {
                let record =
                    self.store
                        .counterexample_transition_run(project, run_id, "cancel", |row| {
                            if matches!(row.status, RunStatus::Proposed | RunStatus::Running) {
                                row.status = RunStatus::Cancelled;
                                row.error = Some("The run was cancelled.".into());
                                row.finished_at = Some(now());
                            }
                            Ok(())
                        })?;
                self.crew.counterexamples.cancel(run_id);
                record
            }
            RunStatus::Cancelled => run,
            _ => {
                return Err(CoreError::Invalid("The run already finished.".into()));
            }
        };
        Ok(record)
    }
}
