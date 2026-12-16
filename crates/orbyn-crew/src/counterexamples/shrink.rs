//! Bounded failure reduction and fresh-repeat confidence.
//!
//! Delta debugging removes steps and lowers reply holds only while the same rule
//! still fails; every candidate run goes through the caller's closure, which owns
//! every replay. Reduction uses structural schedule validation, so an identity
//! switch may legitimately reduce to a single selection if that still fails.
//! Repetition turns a reduced failure into the contract's confidence classes:
//! repeatable, unstable or inconclusive.

use serde::{Deserialize, Serialize};

use super::explore::{HOLD_QUICK_MS, HOLD_SLOW_MS, ReplyPlan, Schedule};
use super::judge::{Sample, ScheduleResult, Verdict};
use super::scenario::{MAX_REPEATS, ScenarioSpec, ScenarioStep};

/// Hard bound on candidate replays per reduction.
pub const MAX_SHRINK_ATTEMPTS: u32 = 64;
/// A finding needs at least three fresh repeats of the reduced sequence.
pub const STABILITY_REPEATS: u32 = 3;

/// How strongly fresh repeats support a failure. Mirrors the contract's
/// `Confidence`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    /// The reduced sequence failed on all fresh repeats.
    Repeatable,
    /// Some fresh repeats failed and some passed (or were inconclusive).
    Unstable,
    /// No failure or no usable observation; never a pass.
    Inconclusive,
}

impl Confidence {
    /// Classifies `failures` failing repeats out of `repeats`. Fewer than three
    /// repeats, or no failure at all, can never be called repeatable.
    pub fn from_repeats(repeats: u32, failures: u32) -> Self {
        let failures = failures.min(repeats);
        if failures == 0 || repeats == 0 {
            return Self::Inconclusive;
        }
        if failures == repeats {
            return if repeats >= STABILITY_REPEATS {
                Self::Repeatable
            } else {
                Self::Inconclusive
            };
        }
        Self::Unstable
    }
}

/// The outcome of a bounded reduction. `schedule` keeps the original id, label,
/// cache and seed; `attempts` counts runner calls (never more than the limit).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reduction {
    pub schedule: Schedule,
    pub attempts: u32,
    pub steps_removed: u32,
    pub holds_simplified: u32,
    /// True when the attempt bound stopped the search while candidates remained.
    pub exhausted: bool,
}

/// The result of running a reduced schedule for fresh repeats. Mirrors the
/// contract's `ReducedFailure` evidence fields plus the per-repeat results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stability {
    pub confidence: Confidence,
    pub repeats: u32,
    pub failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest: Option<Sample>,
    pub results: Vec<ScheduleResult>,
}

impl Stability {
    /// Summarizes fresh-repeat results. The caller is responsible for passing a
    /// fresh-state run per repeat; this only classifies what came back.
    pub fn from_results(results: Vec<ScheduleResult>) -> Self {
        let repeats = u32::try_from(results.len()).unwrap_or(u32::MAX);
        let failures = results
            .iter()
            .filter(|result| result.verdict == Verdict::Fail)
            .count() as u32;
        let confidence = Confidence::from_repeats(repeats, failures);
        let earliest = results
            .iter()
            .find(|result| result.verdict == Verdict::Fail)
            .and_then(|result| result.earliest.clone());
        Self {
            confidence,
            repeats,
            failures,
            earliest,
            results,
        }
    }
}

/// Reduces a failing schedule while the failure persists, up to
/// `MAX_SHRINK_ATTEMPTS` candidate replays. `failing` is expected to have
/// produced `Verdict::Fail` already; a candidate is kept only when `run` still
/// returns `Verdict::Fail`.
pub fn reduce(
    spec: &ScenarioSpec,
    failing: &Schedule,
    run: impl FnMut(&Schedule) -> ScheduleResult,
) -> Reduction {
    reduce_with_limit(spec, failing, MAX_SHRINK_ATTEMPTS, run)
}

/// `reduce` with an explicit candidate bound; exposed for tests and callers
/// that share a replay budget across several reductions.
pub fn reduce_with_limit(
    spec: &ScenarioSpec,
    failing: &Schedule,
    limit: u32,
    mut run: impl FnMut(&Schedule) -> ScheduleResult,
) -> Reduction {
    let mut current = failing.clone();
    let mut attempts = 0u32;
    let mut exhausted = false;
    'search: loop {
        let mut improved = false;
        for candidate in candidates(spec, &current) {
            if attempts >= limit {
                exhausted = true;
                break 'search;
            }
            attempts = attempts.saturating_add(1);
            if run(&candidate).verdict == Verdict::Fail {
                current = candidate;
                improved = true;
                break;
            }
        }
        if !improved {
            break;
        }
    }
    let steps_removed =
        u32::try_from(failing.steps.len().saturating_sub(current.steps.len())).unwrap_or(u32::MAX);
    let holds_simplified = current
        .replies
        .iter()
        .filter(|after| {
            failing
                .replies
                .iter()
                .find(|before| before.item == after.item)
                .is_some_and(|before| before.hold_ms != after.hold_ms)
        })
        .count() as u32;
    Reduction {
        schedule: current,
        attempts,
        steps_removed,
        holds_simplified,
        exhausted,
    }
}

/// Candidate schedules in deterministic order: remove one step at a time
/// (replies for items no longer referenced are pruned), then simplify one reply
/// hold at a time. The structural check keeps the open-first shape and at least
/// one selection; the scenario's rule minimum is deliberately not required.
/// `reduction_candidates` exposes the same ordered candidates to an async caller
/// that runs each one itself; the caller still bounds the total attempts.
pub fn reduction_candidates(spec: &ScenarioSpec, failing: &Schedule, limit: u32) -> Vec<Schedule> {
    candidates(spec, failing)
        .into_iter()
        .take(limit as usize)
        .collect()
}

fn candidates(spec: &ScenarioSpec, current: &Schedule) -> Vec<Schedule> {
    let mut out = Vec::new();
    for index in 0..current.steps.len() {
        let mut steps = current.steps.clone();
        steps.remove(index);
        if spec.validate_schedule_steps(&steps).is_err() {
            continue;
        }
        let replies = referenced_replies(&steps, &current.replies);
        out.push(current.reduced(steps, replies));
    }
    for index in 0..current.replies.len() {
        let Some(simpler) = simpler_hold(current.replies[index].hold_ms) else {
            continue;
        };
        let mut replies = current.replies.clone();
        replies[index].hold_ms = simpler;
        out.push(current.reduced(current.steps.clone(), replies));
    }
    out
}

/// Keeps only replies for items some step still references.
fn referenced_replies(steps: &[ScenarioStep], replies: &[ReplyPlan]) -> Vec<ReplyPlan> {
    replies
        .iter()
        .filter(|reply| {
            steps.iter().any(|step| match step {
                ScenarioStep::Select { item } | ScenarioStep::WaitFor { item } => {
                    item == &reply.item
                }
                ScenarioStep::Open {} => false,
            })
        })
        .cloned()
        .collect()
}

/// The next simpler hold: anything slower than the slow hold drops to it, then
/// to the quick hold, then to no hold. Holds never increase.
fn simpler_hold(hold_ms: u64) -> Option<u64> {
    if hold_ms > HOLD_SLOW_MS {
        Some(HOLD_SLOW_MS)
    } else if hold_ms > HOLD_QUICK_MS {
        Some(HOLD_QUICK_MS)
    } else if hold_ms > 0 {
        Some(0)
    } else {
        None
    }
}

/// Runs the reduced sequence for fresh repeats (at least three, at most the
/// budget maximum) and classifies the evidence. Each closure call should start
/// from fresh state; the engine passes the identical schedule and seed.
pub fn stability(
    mut run: impl FnMut(&Schedule) -> ScheduleResult,
    schedule: &Schedule,
    repeats: u32,
) -> Stability {
    let count = repeats.clamp(STABILITY_REPEATS, MAX_REPEATS);
    let results = (0..count).map(|_| run(schedule)).collect();
    Stability::from_results(results)
}
