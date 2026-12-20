//! Four-version execution, classification and settling for one comparison.
//!
//! Every version goes through the same approved runner and the same known-check schedule. Only
//! a repeatable combined-only failure is an interaction claim; an incomplete observation is
//! inconclusive and never a pass. The question, when needed, is derived from the recorded frames
//! of the two valid fixes.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    AgUiEvent, ComparisonCandidate, ComparisonClassification, ComparisonState, ComparisonVariant,
    ComparisonVersionResult, CounterexampleComparison, CounterexampleSample,
    CounterexampleScenario, RunnerIdentity, RunnerRequest, RunnerTree, RunnerVariant,
    ScenarioStatus,
};
use orbyn_crew::counterexamples::{
    Classification as EngineClassification, DecisionOutcome as EngineDecisionOutcome,
    DecisionReport as EngineDecisionReport, FixRun, FourVersion, Observation,
    ScenarioSpec as EngineSpec, Schedule, ScheduleResult, Stability, Terminal,
    Version as EngineVersion, VersionResult as EngineVersionResult,
    VersionStatus as EngineVersionStatus, compare_versions, decision_needed, judge,
};
use serde_json::json;
use tokio::sync::watch;
use tokio::time::Instant;

use super::super::runner::{RunnerFailure, ScenarioRunner};
use super::super::runtime::convert::{
    engine_sample, wire_confidence, wire_outcome, wire_sample, wire_schedule, wire_violation,
};
use super::observed::validate_observed_tree;
use super::support;
use crate::app::Core;
use crate::error::Result;

/// The known-check schedule and candidates, frozen when the comparison was admitted.
pub(super) struct ComparisonPlan {
    pub scenario: CounterexampleScenario,
    pub spec: EngineSpec,
    pub schedule: Schedule,
    pub a: ComparisonCandidate,
    pub b: ComparisonCandidate,
    pub runner: Arc<dyn ScenarioRunner>,
    pub expected: RunnerIdentity,
    pub budget_ms: u64,
    /// The person-written question, if any; otherwise a neutral fallback is derived.
    pub question: Option<String>,
}

const MAX_SINGLE_MS: u64 = 30_000;
const MIN_SINGLE_MS: u64 = 2_000;
const MAX_TIMELINE_FRAMES: usize = 64;

#[derive(Clone)]
struct Observed {
    result: ScheduleResult,
    samples: Vec<CounterexampleSample>,
    observation: Observation,
    tree: Option<RunnerTree>,
}

/// Runs one schedule for one variant through the runner and judges the recorded frames.
#[allow(clippy::too_many_arguments)]
async fn observe_variant(
    runner: &Arc<dyn ScenarioRunner>,
    scenario: &CounterexampleScenario,
    spec: &EngineSpec,
    schedule: &Schedule,
    variant: &RunnerVariant,
    timeout_ms: u64,
    cancel: watch::Receiver<bool>,
    expected: &RunnerIdentity,
) -> std::result::Result<Observed, RunnerFailure> {
    let request = RunnerRequest {
        fixture: scenario.spec.fixture,
        items: scenario.spec.items.clone(),
        rule: scenario.spec.rule,
        schedule: wire_schedule(schedule),
        timeout_ms,
        variant: Some(variant.clone()),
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
    if !support::runner_identity_still(&response, expected) {
        return Err(RunnerFailure {
            reason: "The runner changed during the comparison.".into(),
            timed_out: false,
        });
    }
    // A variant-aware runner that refuses before observing (no valid variant map, build mismatch,
    // dirty tree) reports its reason with no observed tree. Keep that reason instead of replacing
    // it with the generic missing-tree message.
    if request.variant.is_some()
        && !response.ok
        && response.observed_tree.is_none()
        && let Some(error) = response.error.as_deref()
    {
        return Err(RunnerFailure {
            reason: format!("The runner refused the variant: {error}"),
            timed_out: false,
        });
    }
    if let Err(reason) = super::super::samples::validate_samples(scenario, &response.samples) {
        return Err(RunnerFailure {
            reason: reason.into(),
            timed_out: false,
        });
    }
    let tree = match &request.variant {
        Some(variant) => Some(validate_observed_tree(
            variant,
            response.observed_tree.as_ref(),
        )?),
        None => None,
    };
    let samples = response.samples.iter().map(engine_sample).collect();
    let terminal = if response.ok {
        Terminal::Completed
    } else {
        Terminal::FixtureError
    };
    let observation = Observation::with_terminal(terminal, samples);
    let result = judge(spec, schedule, &observation);
    Ok(Observed {
        result,
        samples: response.samples,
        observation,
        tree,
    })
}

fn single_timeout(now: Instant, deadline: Instant) -> u64 {
    let remaining = deadline.saturating_duration_since(now).as_millis();
    let capped = remaining.min(u128::from(MAX_SINGLE_MS)) as u64;
    capped.max(MIN_SINGLE_MS)
}

impl Core {
    /// Runs the selected schedule against base, A, B and combined, classifies the four results,
    /// derives a question only when two valid fixes differ observably, persists the record and
    /// publishes the comparison card to the bound Chief thread.
    pub(super) async fn comparison_finish(
        &self,
        record: CounterexampleComparison,
        plan: ComparisonPlan,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let started = Instant::now();
        let deadline = started + Duration::from_millis(plan.budget_ms);
        let labels = support::version_labels(&plan.a, &plan.b);
        let slots = [
            (
                EngineVersion::Base,
                ComparisonVariant::Base,
                None::<String>,
                labels[0].clone(),
            ),
            (
                EngineVersion::A,
                ComparisonVariant::A,
                Some(plan.a.id.clone()),
                labels[1].clone(),
            ),
            (
                EngineVersion::B,
                ComparisonVariant::B,
                Some(plan.b.id.clone()),
                labels[2].clone(),
            ),
            (
                EngineVersion::Combined,
                ComparisonVariant::Combined,
                None::<String>,
                labels[3].clone(),
            ),
        ];
        let mut results: Vec<Option<EngineVersionResult>> = vec![None; 4];
        let mut observations: Vec<Option<Observation>> = vec![None; 4];
        let mut versions: Vec<ComparisonVersionResult> = Vec::with_capacity(4);
        let mut failed: Option<String> = None;
        for (index, (engine_version, variant, candidate_id, label)) in slots.iter().enumerate() {
            let version_started = Instant::now();
            let runner_variant =
                support::runner_variant(*engine_version, &record.revision, &plan.a, &plan.b);
            let mut repeat_results: Vec<ScheduleResult> = Vec::new();
            let mut first: Option<Observed> = None;
            let mut failure: Option<String> = None;
            // One initial observation plus three fresh repeats. `Stability` counts all four
            // observations; Reality maps them to 4 attempts with 3 fresh repeats.
            for repeat in 0..=super::REPEATS {
                if *cancel.borrow() {
                    failure = Some("The comparison was cancelled.".into());
                    break;
                }
                let now = Instant::now();
                if now >= deadline {
                    failure = Some("The comparison exceeded its time limit.".into());
                    break;
                }
                let timeout_ms = single_timeout(now, deadline);
                let executed = tokio::time::timeout_at(
                    deadline,
                    observe_variant(
                        &plan.runner,
                        &plan.scenario,
                        &plan.spec,
                        &plan.schedule,
                        &runner_variant,
                        timeout_ms,
                        cancel.clone(),
                        &plan.expected,
                    ),
                )
                .await;
                match executed {
                    Err(_) => {
                        failure = Some("The comparison exceeded its time limit.".into());
                        break;
                    }
                    Ok(Err(error)) => {
                        if *cancel.borrow() {
                            failure = Some("The comparison was cancelled.".into());
                            break;
                        }
                        failure = Some(self.counterexample_runner_reason(&error.reason, 240));
                        break;
                    }
                    Ok(Ok(observed)) => {
                        if let Some(first_observed) = &first
                            && observed.tree != first_observed.tree
                        {
                            failure =
                                Some("The candidate tree changed during the comparison.".into());
                            break;
                        }
                        if repeat == 0 {
                            first = Some(observed.clone());
                        }
                        repeat_results.push(observed.result);
                    }
                }
            }
            let observed = match (first, failure) {
                (Some(observed), None) => observed,
                (first, failure) => {
                    let reason =
                        failure.unwrap_or_else(|| "The version produced no observation.".into());
                    failed.get_or_insert_with(|| reason.clone());
                    tracing::warn!(
                        comparison = %record.id,
                        variant = ?variant,
                        reason = %reason,
                        elapsed_ms = version_started.elapsed().as_millis() as u64,
                        "a Counterexamples comparison version was inconclusive"
                    );
                    let recorded = first.as_ref().map(|observed| support::RecordedTrace {
                        violation: observed.result.violation.map(wire_violation),
                        earliest: observed.result.earliest.as_ref().map(wire_sample),
                        timeline: observed
                            .samples
                            .iter()
                            .take(MAX_TIMELINE_FRAMES)
                            .cloned()
                            .collect(),
                    });
                    versions.push(support::unobserved_version(
                        *variant,
                        label.clone(),
                        candidate_id.clone(),
                        reason,
                        recorded,
                    ));
                    continue;
                }
            };
            let stability = Stability::from_results(repeat_results);
            let confidence = stability.confidence;
            let outcome = wire_outcome(observed.result.verdict);
            let status = support::version_status(outcome, confidence);
            results[index] = Some(EngineVersionResult::repeated(
                observed.result.clone(),
                confidence,
            ));
            observations[index] = Some(observed.observation.clone());
            let version = ComparisonVersionResult {
                variant: *variant,
                label: label.clone(),
                candidate_id: candidate_id.clone(),
                outcome,
                status,
                confidence: wire_confidence(confidence),
                violation: observed.result.violation.map(wire_violation),
                reason: if outcome == orbyn_contracts::ScheduleOutcome::Pass
                    && stability.failures > 0
                {
                    Some(format!(
                        "The first replay passed, but {} of {} fresh repeats failed.",
                        stability.failures,
                        stability.repeats.saturating_sub(1)
                    ))
                } else {
                    observed.result.reason.clone()
                },
                repeats: stability.repeats,
                failures: stability.failures,
                earliest: observed.result.earliest.as_ref().map(wire_sample),
                timeline: observed
                    .samples
                    .iter()
                    .take(MAX_TIMELINE_FRAMES)
                    .cloned()
                    .collect(),
                observed_tree: observed.tree.clone(),
            };
            tracing::info!(
                comparison = %record.id,
                variant = ?version.variant,
                status = ?version.status,
                outcome = ?version.outcome,
                confidence = ?version.confidence,
                repeats = version.repeats,
                failures = version.failures,
                elapsed_ms = version_started.elapsed().as_millis() as u64,
                "observed a Counterexamples comparison version"
            );
            versions.push(version);
        }
        self.crew.counterexamples.finish_cancel(&record.id);

        let scenario_current = self
            .store
            .counterexample_scenario(&record.project_id, &record.scenario_id, None)
            .is_ok_and(|current| {
                current.version == record.scenario_version
                    && current.digest == record.scenario_digest
                    && current.status != ScenarioStatus::Retired
            });
        let trusted = self.counterexample_access(&record.project_id).is_ok();
        let complete = results.iter().all(Option::is_some)
            && observations[1].is_some()
            && observations[2].is_some();
        // Four distinct real trees are the premise of a four-version comparison; a runner that
        // reports the same commit or tree for two slots did not observe four variants.
        let duplicate_trees = {
            let trees: Vec<&RunnerTree> = versions
                .iter()
                .filter_map(|version| version.observed_tree.as_ref())
                .collect();
            let mut commits = std::collections::HashSet::new();
            let mut digests = std::collections::HashSet::new();
            trees.len() == 4
                && (trees
                    .iter()
                    .any(|tree| !commits.insert(tree.commit.as_str()))
                    || trees
                        .iter()
                        .any(|tree| !digests.insert(tree.tree_digest.as_str())))
        };
        // Distinct physical workspaces are part of the isolation claim; two slots sharing one
        // worktree cannot be four independent variant observations.
        let duplicate_workspaces = {
            let trees: Vec<&RunnerTree> = versions
                .iter()
                .filter_map(|version| version.observed_tree.as_ref())
                .collect();
            let mut workspaces = std::collections::HashSet::new();
            trees.len() == 4
                && trees
                    .iter()
                    .any(|tree| !workspaces.insert(tree.workspace.trim()))
        };
        let mut next = record;
        next.versions = versions;
        if !scenario_current || !trusted {
            let reason = if scenario_current {
                "The project is no longer trusted."
            } else {
                "The scenario changed during the comparison."
            };
            next.state = ComparisonState::Inconclusive;
            next.error = Some(reason.into());
        } else if failed.is_some() || !complete || duplicate_trees || duplicate_workspaces {
            let reason = if duplicate_workspaces {
                "The runner observed duplicate variant workspaces; base, A, B and combined must be distinct.".into()
            } else if duplicate_trees {
                "The runner observed duplicate variant trees; base, A, B and combined must be distinct.".into()
            } else {
                failed.unwrap_or_else(|| "The four versions were not all observed.".into())
            };
            next.state = ComparisonState::Inconclusive;
            next.error = Some(reason.clone());
            next.classification = Some(ComparisonClassification::Inconclusive);
            next.classification_reason = Some(reason);
        } else {
            let base = results[0].clone().expect("base was observed");
            let a = results[1].clone().expect("A was observed");
            let b = results[2].clone().expect("B was observed");
            let combined = results[3].clone().expect("combined was observed");
            let four = FourVersion {
                base,
                a,
                b,
                combined,
            };
            let comparison_report = compare_versions(&four);
            let fix_a = FixRun {
                label: plan.a.label.clone(),
                observation: observations[1].clone().expect("A was observed"),
            };
            let fix_b = FixRun {
                label: plan.b.label.clone(),
                observation: observations[2].clone().expect("B was observed"),
            };
            let first_decision = decision_needed(&plan.spec, &plan.schedule, &fix_a, &fix_b);
            // A fix that passed once but disagreed with its fresh repeats is not a valid fix;
            // never ask the person to choose between unstable evidence or save a rule from it.
            let stable_pair = comparison_report.statuses.a == EngineVersionStatus::Pass
                && comparison_report.statuses.b == EngineVersionStatus::Pass;
            let askable = stable_pair
                && first_decision.outcome == EngineDecisionOutcome::Needed
                && comparison_report.classification == EngineClassification::Clean;
            let decision_report = if first_decision.outcome != EngineDecisionOutcome::Needed
                || askable
            {
                first_decision
            } else if !stable_pair {
                EngineDecisionReport {
                    outcome: EngineDecisionOutcome::Inconclusive,
                    reason: "At least one fix's fresh repeats disagreed with its first pass, so there is no stable pair to ask about.".into(),
                    question: None,
                }
            } else {
                let reason = match comparison_report.classification {
                    EngineClassification::PreExisting => {
                        "The shared base already fails repeatably on this schedule; the comparison records the four versions and does not ask which fix to keep."
                    }
                    EngineClassification::Interaction => {
                        "Combining A and B fails repeatably while each passes alone; investigate the interaction instead of choosing one fix."
                    }
                    _ => {
                        "The four versions do not form a clean pair of valid fixes; inspect the recorded versions instead of choosing."
                    }
                };
                EngineDecisionReport {
                    outcome: EngineDecisionOutcome::Inconclusive,
                    reason: reason.into(),
                    question: None,
                }
            };
            let needed = decision_report.outcome == EngineDecisionOutcome::Needed;
            let question = if needed {
                match decision_report.question.as_ref() {
                    Some(question) => Some(plan.question.clone().unwrap_or_else(|| {
                        support::fallback_question(
                            &next.items,
                            &question.target,
                            &question.first.label,
                            &question.second.label,
                        )
                    })),
                    None => None,
                }
            } else {
                None
            };
            let interaction_claim = comparison_report.interaction_claim();
            next.classification = Some(support::wire_classification(
                comparison_report.classification,
            ));
            next.classification_reason = Some(comparison_report.reason);
            next.interaction_claim = interaction_claim;
            next.decision = Some(support::wire_decision_report(&decision_report));
            next.question = question;
            next.state = if needed {
                ComparisonState::AwaitingDecision
            } else {
                ComparisonState::NoQuestion
            };
        }
        next.elapsed_ms = started.elapsed().as_millis().max(1) as u64;
        next.digest = orbyn_store::counterexample_comparison_digest(&next)?;
        let project = next.project_id.clone();
        let id = next.id.clone();
        let thread_id = next.thread_id.clone();
        let events = comparison_events(&next);
        let settled = self.store.counterexample_settle_comparison(
            &project,
            &id,
            "comparison.finish",
            |row| {
                // A cancellation or another terminal write wins over a late result.
                if row.state == ComparisonState::Running {
                    *row = next;
                }
                Ok(())
            },
            thread_id
                .as_deref()
                .map(|thread| (thread, events.as_slice())),
        );
        if let Err(error) = settled {
            let _ = self
                .store
                .counterexample_interrupt_comparison(&project, &id);
            return Err(error);
        }
        Ok(())
    }
}

/// The persisted comparison card event and its plain fallback message, written with the
/// comparison's settlement in one commit. The payload carries ids and redacted display lines;
/// the card hydrates from the Local comparison read.
fn comparison_events(record: &CounterexampleComparison) -> Vec<AgUiEvent> {
    let message_id = format!("crew-counterexample-comparison-{}", record.id);
    let payload = json!({
        "comparisonId": record.id,
        "digest": record.digest,
        "projectId": record.project_id,
        "scenarioId": record.scenario_id,
        "scenarioVersion": record.scenario_version,
        "findingId": record.finding_id,
        "state": record.state,
        "title": record.title,
        "question": record.question,
        "classification": record.classification,
        "messageId": message_id,
    });
    let body = match (&record.question, &record.classification_reason) {
        (Some(question), _) => format!(
            "**Counterexample question** — {question}\n\nOpen the comparison card to play both fixes."
        ),
        (None, _) if record.state == ComparisonState::Inconclusive => "**Counterexample comparison** — The comparison did not produce current evidence. Open the comparison card to see the recorded state.".to_owned(),
        (None, Some(reason)) => format!(
            "**Counterexample comparison** — {}\n\n{reason}\n\nOpen the comparison card to see all four versions.",
            record.title
        ),
        (None, None) => format!(
            "**Counterexample comparison** — {}\n\nOpen the comparison card to see what was recorded.",
            record.title
        ),
    };
    vec![
        AgUiEvent::Custom {
            name: "crew.counterexample_comparison".into(),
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
