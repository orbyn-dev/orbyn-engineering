//! Counterexamples run lifecycle: admission, bounded schedule execution through the approved
//! runner, frame judging, shrinking, fresh-repeat stability, evidence persistence and the inline
//! finding event. A missing, failed, cancelled, stale or interrupted run never becomes a pass.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    AgUiEvent, CounterexampleFinding, CounterexampleRun, CounterexampleRunReport,
    CounterexampleScenario, FindingState, RunStatus, RunnerIdentity, ScenarioRunStart,
    ScenarioStatus,
};
use orbyn_crew::counterexamples::{
    Budget as EngineBudget, ScenarioSpec as EngineSpec, Schedule, generate_schedules,
};
use serde_json::json;
use tokio::sync::watch;
use tokio::time::Instant;

pub(crate) mod convert;
mod replay;

use super::runner::ScenarioRunner;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git::git_hardened_capped;
use crate::util::{new_id, now};
use convert::engine_spec;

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

    pub(crate) async fn scenario_revision(
        &self,
        project: &str,
        thread: Option<&str>,
    ) -> Result<String> {
        let owner = self.store.project(project)?;
        if !owner.is_git {
            return Ok("runner".into());
        }
        let mut root = std::path::PathBuf::from(&owner.path);
        if let Some(thread_id) = thread {
            let thread = self.store.thread(thread_id)?;
            if let Some(worktree) = thread.worktree {
                root = std::path::PathBuf::from(worktree.path);
            }
        }
        match git_hardened_capped(&root, &["rev-parse", "--verify", "HEAD^{commit}"], 128).await {
            Ok(bytes) => {
                let sha = String::from_utf8_lossy(&bytes).trim().to_owned();
                Ok(if sha.is_empty() { "runner".into() } else { sha })
            }
            Err(_) => Ok("runner".into()),
        }
    }

    /// Admits one bounded exploration run for the current scenario version and returns it while
    /// it is still running. The completion is persisted even if the caller disconnects.
    pub async fn crew_counterexample_start(
        self: &Arc<Self>,
        project: &str,
        scenario_id: &str,
        body: ScenarioRunStart,
    ) -> Result<CounterexampleRun> {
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
        if scenario.status != ScenarioStatus::Active {
            return Err(CoreError::Invalid(
                "Accept the draft before running it.".into(),
            ));
        }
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
        let budget = EngineBudget {
            max_schedules: capabilities.max_schedules.clamp(1, MAX_SCHEDULES),
            repeats: REPEATS,
            budget_ms: capabilities.budget_ms.clamp(10_000, REPLAY_BUDGET_MS),
        };
        let spec = engine_spec(&scenario, budget);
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
        let expected = RunnerIdentity {
            name: capabilities.name.clone(),
            version: capabilities.version.clone(),
            digest: capabilities.digest.clone(),
        };
        let admitted = run.clone();
        let core = self.clone();
        tokio::spawn(async move {
            if let Err(error) = core
                .counterexample_finish(run, scenario, spec, plans, budget, cancel, runner, expected)
                .await
            {
                tracing::warn!(%error, "a Counterexamples run could not finish");
            }
        });
        Ok(admitted)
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
    ) -> Result<()> {
        let deadline = Instant::now() + Duration::from_millis(budget.budget_ms);
        let outcome = self
            .counterexample_replay(
                &scenario, &spec, &plans, &budget, deadline, cancel, runner, &expected,
            )
            .await;
        self.crew.counterexamples.finish_cancel(&run.id);
        self.counterexample_settle(&run, &scenario, outcome).await
    }
}

impl Core {
    /// Persists the replay outcome only while the run is still running; a cancellation wins.
    /// A scenario change or revoked trust makes the run stale, never a pass or a finding.
    async fn counterexample_settle(
        &self,
        run: &CounterexampleRun,
        scenario: &CounterexampleScenario,
        outcome: ReplayOutcome,
    ) -> Result<()> {
        let finished = now();
        let current = self
            .store
            .counterexample_scenario(&run.project_id, &run.scenario_id, None);
        let inputs_current = matches!(
            &current,
            Ok(current) if current.version == run.scenario_version && current.digest == run.digest
        );
        let not_retired =
            matches!(&current, Ok(current) if current.status != ScenarioStatus::Retired);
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
            return settled.map(|_| ());
        }
        let settled =
            self.store
                .counterexample_transition_run(&run.project_id, &run.id, "finish", |row| {
                    if row.status != RunStatus::Running {
                        return Ok(());
                    }
                    row.status = outcome.status;
                    row.report = outcome.report.clone();
                    row.runner = outcome.runner.clone();
                    row.error = outcome.error.clone();
                    row.finished_at = Some(finished.clone());
                    Ok(())
                });
        let record = match settled {
            Ok(record) => record,
            Err(error) => {
                let _ = self
                    .store
                    .counterexample_interrupt_run(&run.project_id, &run.id);
                return Err(error);
            }
        };
        if record.status == RunStatus::Failed {
            let Some(report) = record.report.as_ref() else {
                return Ok(());
            };
            if let Some(finding) = self.propose_counterexample_finding(scenario, &record, report) {
                // An active finding for the same scenario version already covers this recurrence:
                // keep it (and its repair attempts) instead of creating a fresh one. A new failure
                // after a finding was verified or dismissed is a new record.
                let existing = self
                    .store
                    .counterexample_finding_by_digest(&run.project_id, &finding.digest)?;
                let covered = existing.as_ref().is_some_and(|existing| {
                    matches!(
                        existing.state,
                        FindingState::Open
                            | FindingState::Assigned
                            | FindingState::Verifying
                            | FindingState::Escalated
                    )
                });
                let already = self
                    .store
                    .counterexample_finding_for_run(&run.project_id, &run.id)?
                    .is_some();
                if !covered && !already {
                    self.store.counterexample_insert_finding(&finding)?;
                    self.emit_finding_event(&finding);
                }
            }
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

    /// Publishes a finding as a persisted thread event in the Chief conversation, with a plain
    /// fallback message. Reopening the thread redraws the same card; the payload carries ids only.
    fn emit_finding_event(&self, finding: &CounterexampleFinding) {
        let Some(thread_id) = finding.thread_id.as_deref() else {
            return;
        };
        match self.store.thread(thread_id) {
            Ok(thread) if thread.project_id == finding.project_id => {}
            _ => return,
        }
        let message_id = format!("crew-counterexample-{}", finding.id);
        let payload = json!({
            "findingId": finding.id,
            "digest": finding.digest,
            "projectId": finding.project_id,
            "scenarioId": finding.scenario_id,
            "scenarioVersion": finding.scenario_version,
            "runId": finding.run_id,
            "title": finding.title,
            "summary": finding.summary,
            "violation": finding.violation,
            "confidence": finding.confidence,
            "earliest": finding.earliest,
            "reducedSteps": finding.reduced.as_ref().map(|reduced| reduced.steps.len()),
            "ownerBotId": finding.assignment.as_ref().map(|one| &one.owner_bot_id),
            "verifierBotId": finding.assignment.as_ref().and_then(|one| one.verifier_bot_id.as_ref()),
            "messageId": message_id,
        });
        let body = format!(
            "**Counterexample** — {}\n\n{}\n\nOpen the finding card to replay it.",
            finding.title, finding.summary
        );
        let events = [
            AgUiEvent::Custom {
                name: "crew.counterexample_finding".into(),
                value: payload,
            },
            AgUiEvent::TextMessageStart {
                message_id: message_id.clone(),
                role: "assistant".into(),
            },
            AgUiEvent::TextMessageContent {
                message_id: message_id.clone(),
                delta: body,
            },
            AgUiEvent::TextMessageEnd { message_id },
        ];
        for event in events {
            if let Err(error) = self.store.append_thread_event(thread_id, &event) {
                tracing::warn!(%error, thread_id, "could not append a Counterexample finding event");
            }
        }
    }
}
