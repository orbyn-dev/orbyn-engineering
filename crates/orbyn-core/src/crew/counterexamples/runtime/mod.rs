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

pub(super) use convert::{engine_spec, summary_for};
pub(super) use replay::execute_schedule;

use super::runner::ScenarioRunner;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git::{git_hardened_capped, head_commit_blocking};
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

    pub(crate) async fn scenario_revision(
        &self,
        project: &str,
        thread: Option<&str>,
    ) -> Result<String> {
        let Some(root) = self.scenario_checkout_root(project, thread)? else {
            return Ok("runner".into());
        };
        let bytes =
            git_hardened_capped(&root, &["rev-parse", "--verify", "HEAD^{commit}"], 128).await?;
        let sha = String::from_utf8_lossy(&bytes).trim().to_owned();
        if sha.is_empty() {
            return Err(CoreError::Git(
                "The checkout has no readable HEAD revision.".into(),
            ));
        }
        Ok(sha)
    }

    /// The same checkout revision read as [`Self::scenario_revision`], blocking so an answer
    /// transaction can re-resolve the root and re-read HEAD before it commits. A non-Git project
    /// keeps the `runner` sentinel; a Git read error fails closed.
    pub(crate) fn scenario_revision_blocking(
        &self,
        project: &str,
        thread: Option<&str>,
    ) -> Result<String> {
        let Some(root) = self.scenario_checkout_root(project, thread)? else {
            return Ok("runner".into());
        };
        head_commit_blocking(&root)
    }

    /// The checkout root whose revision a run or comparison binds, or `None` for a non-Git
    /// project. A Git read error fails closed instead of recording a placeholder revision.
    pub(crate) fn scenario_checkout_root(
        &self,
        project: &str,
        thread: Option<&str>,
    ) -> Result<Option<std::path::PathBuf>> {
        let owner = self.store.project(project)?;
        if !owner.is_git {
            return Ok(None);
        }
        let mut root = std::path::PathBuf::from(&owner.path);
        if let Some(thread_id) = thread {
            let thread = self.store.thread(thread_id)?;
            if let Some(worktree) = thread.worktree {
                root = std::path::PathBuf::from(worktree.path);
            }
        }
        Ok(Some(root))
    }

    /// Admits one bounded exploration run for an `Active` scenario.
    pub async fn crew_counterexample_start(
        self: &Arc<Self>,
        project: &str,
        scenario_id: &str,
        body: ScenarioRunStart,
    ) -> Result<CounterexampleRun> {
        self.counterexample_start_inner(project, scenario_id, body, false)
            .await
    }

    /// Admits one provisional run for a `Draft` scenario under an active autonomous policy.
    pub async fn crew_counterexample_start_provisional(
        self: &Arc<Self>,
        project: &str,
        scenario_id: &str,
        body: ScenarioRunStart,
    ) -> Result<CounterexampleRun> {
        self.counterexample_start_inner(project, scenario_id, body, true)
            .await
    }

    async fn counterexample_start_inner(
        self: &Arc<Self>,
        project: &str,
        scenario_id: &str,
        body: ScenarioRunStart,
        allow_provisional: bool,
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
        let policy_pin = if allow_provisional {
            let norm = super::scenario::normalize_spec(&scenario.spec)?;
            let digest_ok = scenario.fixture_digest
                == super::scenario::fixture_digest(norm.fixture)
                && scenario.digest == super::scenario::scenario_digest(&scenario.title, &norm);
            self.validate_provisional_counterexample(project, &scenario, digest_ok)?
        } else if scenario.status != ScenarioStatus::Active {
            return Err(CoreError::Invalid(
                "Accept the draft before running it.".into(),
            ));
        } else {
            None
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
        self.counterexample_settle(&run, &scenario, outcome, elapsed_secs)
            .await
    }
}

impl Core {
    /// Persists the replay outcome only while the run is still running; a cancellation wins.
    /// A scenario change or revoked trust makes the run stale, never a pass or a finding.
    async fn counterexample_settle(
        self: &Arc<Self>,
        run: &CounterexampleRun,
        scenario: &CounterexampleScenario,
        outcome: ReplayOutcome,
        elapsed_secs: u32,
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
        let projected = if outcome.status == RunStatus::Failed {
            let mut projected = run.clone();
            projected.status = outcome.status;
            projected.report = outcome.report.clone();
            projected.runner = outcome.runner.clone();
            projected.error = outcome.error.clone();
            projected.finished_at = Some(finished.clone());
            Some(projected)
        } else {
            None
        };
        let finding = projected
            .as_ref()
            .and_then(|projected| projected.report.as_ref().map(|report| (projected, report)))
            .and_then(|(projected, report)| super::finding_from_run(scenario, projected, report));
        let events = finding.as_ref().map(finding_events).unwrap_or_default();
        let finding_for_tx = finding.as_ref().map(|finding| (finding, events));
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
        if let Err(error) = settled {
            let _ = self
                .store
                .counterexample_interrupt_run(&run.project_id, &run.id);
            return Err(error);
        }
        if scenario.status == ScenarioStatus::Draft && outcome.status != RunStatus::Cancelled {
            self.record_provisional_execution_spend(
                &run.project_id,
                &run.id,
                &run.revision,
                elapsed_secs,
                1,
            );
        }
        // A newly created finding gets one automatic repair owner and a different independent
        // verifier. Re-running a scenario version that already has an active finding writes no
        // new finding, so its attempts and assignment stay untouched.
        if let Ok(Some(created)) = self
            .store
            .counterexample_finding_for_run(&run.project_id, &run.id)
            && created.state == FindingState::Open
            && created.assignment.is_none()
        {
            let core = self.clone();
            let project = created.project_id;
            let finding_id = created.id;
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

/// The persisted Chief-thread finding event and its plain fallback message. The payload carries
/// ids and bounded display fields only; the store writes these with the finding in one commit.
fn finding_events(finding: &CounterexampleFinding) -> Vec<AgUiEvent> {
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
    vec![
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
    ]
}
