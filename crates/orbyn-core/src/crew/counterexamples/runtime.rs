//! Counterexamples run lifecycle: admission, bounded schedule execution through the approved
//! runner, frame judging, shrinking, fresh-repeat stability, evidence persistence and the inline
//! finding event. A missing, failed, cancelled, stale or interrupted run never becomes a pass.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    AgUiEvent, Confidence, CounterexampleFinding, CounterexampleFixture, CounterexampleRun,
    CounterexampleRunReport, CounterexampleSample, CounterexampleScenario, ReducedFailure,
    RunStatus, RunnerIdentity, RunnerReply, RunnerRequest, RunnerSchedule, ScenarioCache,
    ScenarioRule, ScenarioRunStart, ScenarioStatus, ScenarioStep, ScheduleOutcome, ScheduleSummary,
    ViolationKind,
};
use orbyn_crew::counterexamples::{
    Budget as EngineBudget, CacheMode, Confidence as EngineConfidence, FixtureKind, Observation,
    Rule, Sample as EngineSample, ScenarioItem as EngineItem, ScenarioSpec as EngineSpec,
    ScenarioStep as EngineStep, Schedule, ScheduleResult, Stability, Terminal, Verdict,
    ViolationKind as EngineViolation, generate_schedules, judge, reduction_candidates,
};
use serde_json::json;
use tokio::sync::watch;
use tokio::time::Instant;

use super::finding::finding_from_run;
use super::runner::{RunnerFailure, ScenarioRunner};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git::git_hardened_capped;
use crate::util::{new_id, now};

/// The plan's bounds: at most eight schedules, three fresh repeats and a two-minute replay budget.
const MAX_SCHEDULES: u32 = 8;
const REPEATS: u32 = 3;
const REPLAY_BUDGET_MS: u64 = 120_000;
const MIN_SCHEDULE_TIMEOUT_MS: u64 = 2_000;
const MAX_SINGLE_SCHEDULE_MS: u64 = 30_000;
/// Reduction candidates tried in one run before accepting the current schedule.
const REDUCTION_ATTEMPTS: u32 = 8;

struct Executed {
    result: ScheduleResult,
    sample_count: u32,
    duration_ms: u64,
    samples: Vec<CounterexampleSample>,
}

struct ReplayOutcome {
    status: RunStatus,
    report: Option<CounterexampleRunReport>,
    runner: Option<RunnerIdentity>,
    error: Option<String>,
}

fn engine_fixture(fixture: CounterexampleFixture) -> FixtureKind {
    match fixture {
        CounterexampleFixture::ReviewsSwitchIdentity => FixtureKind::ReviewsSwitchIdentity,
        CounterexampleFixture::IssuesSwitchIdentity => FixtureKind::IssuesSwitchIdentity,
    }
}

fn engine_cache(cache: ScenarioCache) -> CacheMode {
    match cache {
        ScenarioCache::Cold => CacheMode::Cold,
        ScenarioCache::Warm => CacheMode::Warm,
    }
}

fn wire_cache(cache: CacheMode) -> ScenarioCache {
    match cache {
        CacheMode::Cold => ScenarioCache::Cold,
        CacheMode::Warm => ScenarioCache::Warm,
    }
}

fn engine_steps(steps: &[ScenarioStep]) -> Vec<EngineStep> {
    steps
        .iter()
        .map(|step| match step {
            ScenarioStep::Open => EngineStep::Open {},
            ScenarioStep::Select { item } => EngineStep::Select { item: item.clone() },
            ScenarioStep::WaitFor { item } => EngineStep::WaitFor { item: item.clone() },
        })
        .collect()
}

fn wire_steps(steps: &[EngineStep]) -> Vec<ScenarioStep> {
    steps
        .iter()
        .map(|step| match step {
            EngineStep::Open {} => ScenarioStep::Open,
            EngineStep::Select { item } => ScenarioStep::Select { item: item.clone() },
            EngineStep::WaitFor { item } => ScenarioStep::WaitFor { item: item.clone() },
        })
        .collect()
}

fn engine_spec(scenario: &CounterexampleScenario, budget: EngineBudget) -> EngineSpec {
    let rule = match scenario.spec.rule {
        ScenarioRule::Identity => Rule::identity(),
        ScenarioRule::Completion => Rule::Completion,
    };
    let mut spec = EngineSpec::new(
        scenario.title.clone(),
        engine_fixture(scenario.spec.fixture),
        scenario
            .spec
            .items
            .iter()
            .map(|item| EngineItem {
                key: item.key.clone(),
                label: item.label.clone(),
                title: item.title.clone(),
            })
            .collect(),
        rule,
        engine_steps(&scenario.spec.steps),
        engine_cache(scenario.spec.cache),
    );
    spec.budget = budget;
    spec
}

fn wire_schedule(schedule: &Schedule) -> RunnerSchedule {
    RunnerSchedule {
        id: schedule.id,
        label: schedule.label.clone(),
        steps: wire_steps(&schedule.steps),
        cache: wire_cache(schedule.cache),
        replies: schedule
            .replies
            .iter()
            .map(|reply| RunnerReply {
                item: reply.item.clone(),
                hold_ms: reply.hold_ms,
            })
            .collect(),
        seed: schedule.seed,
    }
}

fn engine_sample(sample: &CounterexampleSample) -> EngineSample {
    EngineSample {
        seq: sample.seq,
        t_ms: sample.t_ms,
        phase: sample.phase.clone(),
        selected: sample.selected.clone(),
        detail: sample.detail.clone(),
        body: sample.body.clone(),
        actions: sample.actions.clone(),
        loading: sample.loading,
        completed: sample.completed,
    }
}

fn wire_sample(sample: &EngineSample) -> CounterexampleSample {
    CounterexampleSample {
        seq: sample.seq,
        t_ms: sample.t_ms,
        phase: sample.phase.clone(),
        selected: sample.selected.clone(),
        detail: sample.detail.clone(),
        body: sample.body.clone(),
        actions: sample.actions.clone(),
        loading: sample.loading,
        completed: sample.completed,
    }
}

fn wire_outcome(verdict: Verdict) -> ScheduleOutcome {
    match verdict {
        Verdict::Pass => ScheduleOutcome::Pass,
        Verdict::Fail => ScheduleOutcome::Fail,
        Verdict::Inconclusive => ScheduleOutcome::Inconclusive,
    }
}

fn wire_violation(kind: EngineViolation) -> ViolationKind {
    match kind {
        EngineViolation::DetailMismatch => ViolationKind::DetailMismatch,
        EngineViolation::BodyMismatch => ViolationKind::BodyMismatch,
        EngineViolation::ActionMismatch => ViolationKind::ActionMismatch,
        EngineViolation::NotCompleted => ViolationKind::NotCompleted,
        EngineViolation::ObserverMissing => ViolationKind::ObserverMissing,
        EngineViolation::FixtureError => ViolationKind::FixtureError,
        EngineViolation::TimedOut => ViolationKind::TimedOut,
    }
}

fn wire_confidence(confidence: EngineConfidence) -> Confidence {
    match confidence {
        EngineConfidence::Repeatable => Confidence::Repeatable,
        EngineConfidence::Unstable => Confidence::Unstable,
        EngineConfidence::Inconclusive => Confidence::Inconclusive,
    }
}

fn summary_for(plan: &Schedule, executed: &Executed) -> ScheduleSummary {
    ScheduleSummary {
        id: plan.id,
        label: plan.label.clone(),
        cache: wire_cache(plan.cache),
        reply_order: plan.reply_order(),
        steps: plan.steps.len() as u32,
        outcome: wire_outcome(executed.result.verdict),
        violation: executed.result.violation.map(wire_violation),
        earliest: executed.result.earliest.as_ref().map(wire_sample),
        reason: executed.result.reason.clone(),
        samples: executed.sample_count,
        duration_ms: executed.duration_ms,
        completed: executed.result.completed,
    }
}

/// Runs one schedule through the runner and judges its frames. A fixture, runner or observer
/// mismatch is an error, never a pass.
async fn execute_schedule(
    runner: &Arc<dyn ScenarioRunner>,
    scenario: &CounterexampleScenario,
    spec: &EngineSpec,
    schedule: &Schedule,
    timeout_ms: u64,
    cancel: watch::Receiver<bool>,
    expected: &RunnerIdentity,
) -> std::result::Result<Executed, RunnerFailure> {
    let request = RunnerRequest {
        fixture: scenario.spec.fixture,
        items: scenario.spec.items.clone(),
        rule: scenario.spec.rule,
        schedule: wire_schedule(schedule),
        timeout_ms,
    };
    let response = runner
        .run(&request, Duration::from_millis(timeout_ms), cancel)
        .await?;
    if response.fixture != scenario.spec.fixture
        || response.fixture_digest != scenario.fixture_digest
    {
        return Err(RunnerFailure {
            reason: "The runner observed a different fixture version.".into(),
            timed_out: false,
        });
    }
    if response.runner.name != expected.name
        || response.runner.version != expected.version
        || response.runner.digest != expected.digest
    {
        return Err(RunnerFailure {
            reason: "The runner changed during the run.".into(),
            timed_out: false,
        });
    }
    let samples: Vec<EngineSample> = response.samples.iter().map(engine_sample).collect();
    let terminal = if response.ok {
        Terminal::Completed
    } else {
        Terminal::FixtureError
    };
    let observation = Observation::with_terminal(terminal, samples);
    Ok(Executed {
        result: judge(spec, schedule, &observation),
        sample_count: response.samples.len() as u32,
        duration_ms: response.duration_ms,
        samples: response.samples,
    })
}

fn cancelled_outcome(runner: Option<RunnerIdentity>) -> ReplayOutcome {
    ReplayOutcome {
        status: RunStatus::Cancelled,
        report: None,
        runner,
        error: Some("The run was cancelled.".into()),
    }
}

fn inconclusive_report(
    plans: usize,
    results: Vec<ScheduleSummary>,
    budget: &EngineBudget,
    elapsed_ms: u64,
) -> CounterexampleRunReport {
    CounterexampleRunReport {
        schedules_planned: plans as u32,
        schedules_run: results.len() as u32,
        results,
        reduced: None,
        confidence: Confidence::Inconclusive,
        budget_ms: budget.budget_ms,
        elapsed_ms,
    }
}

impl Core {
    async fn scenario_revision(&self, project: &str, thread: Option<&str>) -> Result<String> {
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

    #[allow(clippy::too_many_arguments)]
    async fn counterexample_replay(
        &self,
        scenario: &CounterexampleScenario,
        spec: &EngineSpec,
        plans: &[Schedule],
        budget: &EngineBudget,
        deadline: Instant,
        cancel: watch::Receiver<bool>,
        runner: Arc<dyn ScenarioRunner>,
        expected: &RunnerIdentity,
    ) -> ReplayOutcome {
        let started = Instant::now();
        let mut results: Vec<ScheduleSummary> = Vec::new();
        let mut runner_seen: Option<RunnerIdentity> = None;
        let mut aborted: Option<String> = None;
        let mut timed_out = false;
        for plan in plans {
            if *cancel.borrow() {
                return cancelled_outcome(runner_seen);
            }
            let now = Instant::now();
            if now >= deadline {
                timed_out = true;
                aborted = Some("The replay exceeded its time limit.".into());
                break;
            }
            let timeout_ms = single_timeout(now, deadline);
            let executed = tokio::time::timeout_at(
                deadline,
                execute_schedule(
                    &runner,
                    scenario,
                    spec,
                    plan,
                    timeout_ms,
                    cancel.clone(),
                    expected,
                ),
            )
            .await;
            match executed {
                Err(_) => {
                    timed_out = true;
                    aborted = Some("The replay exceeded its time limit.".into());
                    break;
                }
                Ok(Ok(executed)) => {
                    runner_seen = Some(expected.clone());
                    results.push(summary_for(plan, &executed));
                }
                Ok(Err(failure)) => {
                    if *cancel.borrow() {
                        return cancelled_outcome(runner_seen);
                    }
                    if failure.timed_out {
                        timed_out = true;
                    }
                    results.push(ScheduleSummary {
                        id: plan.id,
                        label: plan.label.clone(),
                        cache: wire_cache(plan.cache),
                        reply_order: plan.reply_order(),
                        steps: plan.steps.len() as u32,
                        outcome: ScheduleOutcome::Inconclusive,
                        violation: Some(if failure.timed_out {
                            ViolationKind::TimedOut
                        } else {
                            ViolationKind::FixtureError
                        }),
                        earliest: None,
                        reason: Some(failure.reason.clone()),
                        samples: 0,
                        duration_ms: 0,
                        completed: false,
                    });
                    aborted = Some(failure.reason);
                    break;
                }
            }
        }
        let elapsed_ms = started.elapsed().as_millis() as u64;
        if timed_out || aborted.is_some() {
            let error = aborted.unwrap_or_else(|| "The replay exceeded its time limit.".into());
            let report = inconclusive_report(plans.len(), results, budget, elapsed_ms);
            return ReplayOutcome {
                status: RunStatus::Inconclusive,
                report: Some(report),
                runner: runner_seen,
                error: Some(error),
            };
        }
        let failing = plans.iter().enumerate().find_map(|(index, plan)| {
            results
                .get(index)
                .filter(|result| result.outcome == ScheduleOutcome::Fail)
                .map(|_| plan)
        });
        let Some(failing) = failing else {
            let all_ran = results.len() == plans.len()
                && results
                    .iter()
                    .all(|result| result.outcome == ScheduleOutcome::Pass);
            if !all_ran {
                let report = inconclusive_report(plans.len(), results, budget, elapsed_ms);
                return ReplayOutcome {
                    status: RunStatus::Inconclusive,
                    report: Some(report),
                    runner: runner_seen,
                    error: Some("Not every schedule produced a complete observation.".into()),
                };
            }
            let report = CounterexampleRunReport {
                schedules_planned: plans.len() as u32,
                schedules_run: results.len() as u32,
                results,
                reduced: None,
                confidence: Confidence::Repeatable,
                budget_ms: budget.budget_ms,
                elapsed_ms,
            };
            return ReplayOutcome {
                status: RunStatus::Passed,
                report: Some(report),
                runner: runner_seen,
                error: None,
            };
        };
        let mut current = failing.clone();
        let mut earliest: Option<CounterexampleSample> = results
            .iter()
            .find(|result| result.outcome == ScheduleOutcome::Fail)
            .and_then(|result| result.earliest.clone());
        let mut attempts = 0u32;
        let mut shrink_exhausted = false;
        'shrink: loop {
            let remaining_budget = REDUCTION_ATTEMPTS.saturating_sub(attempts);
            if remaining_budget == 0 {
                shrink_exhausted = true;
                break;
            }
            let candidates = reduction_candidates(spec, &current, remaining_budget);
            let mut improved = false;
            for candidate in candidates {
                if *cancel.borrow() {
                    return cancelled_outcome(runner_seen);
                }
                let now = Instant::now();
                if now >= deadline {
                    timed_out = true;
                    break 'shrink;
                }
                attempts += 1;
                let timeout_ms = single_timeout(now, deadline);
                let executed = tokio::time::timeout_at(
                    deadline,
                    execute_schedule(
                        &runner,
                        scenario,
                        spec,
                        &candidate,
                        timeout_ms,
                        cancel.clone(),
                        expected,
                    ),
                )
                .await;
                match executed {
                    Err(_) => {
                        timed_out = true;
                        break 'shrink;
                    }
                    Ok(Ok(executed)) => {
                        if executed.result.verdict == Verdict::Fail {
                            if let Some(sample) = executed.result.earliest.as_ref() {
                                earliest = Some(wire_sample(sample));
                            }
                            current = candidate;
                            improved = true;
                            break;
                        }
                    }
                    Ok(Err(_)) => {
                        if *cancel.borrow() {
                            return cancelled_outcome(runner_seen);
                        }
                        // A runner failure during reduction keeps the current schedule; repeats
                        // below decide whether the failure is still repeatable.
                        break 'shrink;
                    }
                }
            }
            if !improved {
                break;
            }
        }
        let mut repeat_results: Vec<ScheduleResult> = Vec::new();
        let mut repeat_error: Option<String> = None;
        let mut timeline: Vec<CounterexampleSample> = Vec::new();
        for _ in 0..budget.repeats {
            if *cancel.borrow() {
                return cancelled_outcome(runner_seen);
            }
            let now = Instant::now();
            if now >= deadline {
                timed_out = true;
                repeat_error = Some("The replay exceeded its time limit.".into());
                break;
            }
            let timeout_ms = single_timeout(now, deadline);
            let executed = tokio::time::timeout_at(
                deadline,
                execute_schedule(
                    &runner,
                    scenario,
                    spec,
                    &current,
                    timeout_ms,
                    cancel.clone(),
                    expected,
                ),
            )
            .await;
            match executed {
                Err(_) => {
                    timed_out = true;
                    repeat_error = Some("The replay exceeded its time limit.".into());
                    break;
                }
                Ok(Ok(executed)) => {
                    if executed.result.verdict == Verdict::Fail {
                        if let Some(sample) = executed.result.earliest.as_ref() {
                            earliest = Some(wire_sample(sample));
                        }
                        if timeline.is_empty() {
                            timeline = executed.samples.iter().take(64).cloned().collect();
                        }
                    }
                    repeat_results.push(executed.result);
                }
                Ok(Err(failure)) => {
                    if *cancel.borrow() {
                        return cancelled_outcome(runner_seen);
                    }
                    repeat_error = Some(failure.reason);
                    break;
                }
            }
        }
        let stability = Stability::from_results(repeat_results);
        let confidence = wire_confidence(stability.confidence);
        let reduced = Some(ReducedFailure {
            steps: wire_steps(&current.steps),
            reply_order: current.reply_order(),
            cache: wire_cache(current.cache),
            repeats: stability.repeats,
            failures: stability.failures,
            earliest: earliest.clone(),
            timeline: timeline.clone(),
        });
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let repeatable =
            !timed_out && repeat_error.is_none() && confidence == Confidence::Repeatable;
        let status = if repeatable {
            RunStatus::Failed
        } else {
            RunStatus::Inconclusive
        };
        let error = if repeatable {
            None
        } else {
            Some(repeat_error.unwrap_or_else(|| {
                if shrink_exhausted {
                    "The failure did not reproduce on three fresh repeats.".into()
                } else {
                    "The reduced failure did not reproduce on three fresh repeats.".into()
                }
            }))
        };
        let report = CounterexampleRunReport {
            schedules_planned: plans.len() as u32,
            schedules_run: results.len() as u32,
            results,
            reduced,
            confidence,
            budget_ms: budget.budget_ms,
            elapsed_ms,
        };
        ReplayOutcome {
            status,
            report: Some(report),
            runner: runner_seen,
            error,
        }
    }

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
        let trusted = self.counterexample_access(&run.project_id).is_ok();
        if !inputs_current || !trusted {
            let reason = if inputs_current {
                "The project is no longer trusted."
            } else {
                "The scenario changed during the run."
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
            if let Some(finding) = finding_from_run(scenario, &record, report) {
                if self
                    .store
                    .counterexample_finding_for_run(&run.project_id, &run.id)?
                    .is_none()
                {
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

fn single_timeout(now: Instant, deadline: Instant) -> u64 {
    let remaining = deadline.saturating_duration_since(now).as_millis();
    let capped = remaining.min(u128::from(MAX_SINGLE_SCHEDULE_MS)) as u64;
    capped.max(MIN_SCHEDULE_TIMEOUT_MS)
}
