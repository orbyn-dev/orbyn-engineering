//! Bounded schedule execution, shrinking and fresh-repeat stability for one run.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    Confidence, CounterexampleRunReport, CounterexampleSample, CounterexampleScenario,
    ReducedFailure, RunStatus, RunnerIdentity, RunnerRequest, ScheduleOutcome, ScheduleSummary,
    ViolationKind,
};
use orbyn_crew::counterexamples::{
    Budget as EngineBudget, Observation, Sample as EngineSample, ScenarioSpec as EngineSpec,
    Schedule, ScheduleResult, Stability, Terminal, Verdict, judge, reduction_candidates,
};
use tokio::sync::watch;
use tokio::time::Instant;

use super::super::runner::{RunnerFailure, ScenarioRunner};
use super::convert::{
    Executed, engine_sample, summary_for, wire_cache, wire_confidence, wire_sample, wire_schedule,
    wire_steps, wire_violation,
};
use super::{MAX_SINGLE_SCHEDULE_MS, MIN_SCHEDULE_TIMEOUT_MS, REDUCTION_ATTEMPTS, ReplayOutcome};
use crate::app::Core;

/// Runs one schedule through the runner and judges its frames. A fixture, runner or observer
/// mismatch is an error, never a pass.
pub(crate) async fn execute_schedule(
    runner: &Arc<dyn ScenarioRunner>,
    scenario: &CounterexampleScenario,
    spec: &EngineSpec,
    schedule: &Schedule,
    timeout_ms: u64,
    cancel: watch::Receiver<bool>,
    expected: &RunnerIdentity,
) -> std::result::Result<Executed, RunnerFailure> {
    execute_schedule_on_build(
        runner, scenario, spec, schedule, timeout_ms, cancel, expected, None,
    )
    .await
}

pub(in crate::crew::counterexamples) struct RepairBuild {
    pub variant: orbyn_contracts::RunnerVariant,
    pub tree: String,
    pub observed: Option<orbyn_contracts::RunnerTree>,
}

#[allow(clippy::too_many_arguments)]
pub(in crate::crew::counterexamples) async fn execute_schedule_on_build(
    runner: &Arc<dyn ScenarioRunner>,
    scenario: &CounterexampleScenario,
    spec: &EngineSpec,
    schedule: &Schedule,
    timeout_ms: u64,
    cancel: watch::Receiver<bool>,
    expected: &RunnerIdentity,
    build: Option<&mut RepairBuild>,
) -> std::result::Result<Executed, RunnerFailure> {
    let request = RunnerRequest {
        fixture: scenario.spec.fixture,
        items: scenario.spec.items.clone(),
        rule: scenario.spec.rule,
        schedule: wire_schedule(schedule),
        timeout_ms,
        variant: build.as_ref().map(|b| b.variant.clone()),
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
    if let Some(build) = build {
        let observed = super::super::comparison::observed::validate_observed_tree(
            &build.variant,
            response.observed_tree.as_ref(),
        )?;
        if !response.completed
            || observed.tree != build.tree
            || build.variant.a.revision.as_deref() != Some(observed.commit.as_str())
            || build
                .observed
                .as_ref()
                .is_some_and(|previous| previous != &observed)
        {
            return Err(RunnerFailure {
                reason: "The runner did not complete both checks on the same repaired build."
                    .into(),
                timed_out: false,
            });
        }
        build.observed = Some(observed);
    }
    // The runner is allowlisted, but its observations still name only scenario items and known
    // phases: a malformed or modified runner cannot persist raw DOM or repository text.
    if let Err(reason) = super::super::samples::validate_samples(scenario, &response.samples) {
        return Err(RunnerFailure {
            reason: reason.into(),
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
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn counterexample_replay(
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
                    let reason = self.counterexample_runner_reason(&failure.reason, 240);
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
                        reason: Some(reason.clone()),
                        samples: 0,
                        duration_ms: 0,
                        completed: false,
                    });
                    aborted = Some(reason);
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
                    if executed.result.verdict == Verdict::Fail && timeline.is_empty() {
                        timeline = executed.samples.iter().take(64).cloned().collect();
                    }
                    repeat_results.push(executed.result);
                }
                Ok(Err(failure)) => {
                    if *cancel.borrow() {
                        return cancelled_outcome(runner_seen);
                    }
                    repeat_error = Some(self.counterexample_runner_reason(&failure.reason, 240));
                    break;
                }
            }
        }
        let stability = Stability::from_results(repeat_results);
        let confidence = wire_confidence(stability.confidence);
        // The finding's violation, earliest frame, timeline and reduced steps all come from the
        // same fresh-repeat observation; the initial schedule only chose what to reduce.
        let violation = stability
            .results
            .iter()
            .find(|result| result.verdict == Verdict::Fail)
            .and_then(|result| result.violation)
            .map(wire_violation);
        let earliest = stability.earliest.as_ref().map(wire_sample);
        let reduced = Some(ReducedFailure {
            steps: wire_steps(&current.steps),
            reply_order: current.reply_order(),
            cache: wire_cache(current.cache),
            repeats: stability.repeats,
            failures: stability.failures,
            earliest,
            violation,
            timeline,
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
}

fn single_timeout(now: Instant, deadline: Instant) -> u64 {
    let remaining = deadline.saturating_duration_since(now).as_millis();
    let capped = remaining.min(u128::from(MAX_SINGLE_SCHEDULE_MS)) as u64;
    capped.max(MIN_SCHEDULE_TIMEOUT_MS)
}
