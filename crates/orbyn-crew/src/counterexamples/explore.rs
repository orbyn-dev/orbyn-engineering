//! Bounded, deterministic schedule generation. A schedule is a complete replay
//! plan the runner executes as given: allowlisted steps, the release order and
//! hold of every controlled reply, cache mode and a deterministic seed.
//!
//! The generated set is capped at eight schedules and is never exhaustive. It
//! varies reply ordering, reply timing, cache state, returning to the original
//! selection and issuing selections without intermediate waits. Every generated
//! hold fits well inside the replay budget so an intended mismatch is actually
//! observed instead of turning into an inconclusive timeout.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::scenario::{
    Budget, CacheMode, MAX_SCHEDULES, MAX_STEPS, ScenarioSpec, ScenarioStep, sha256_bytes,
};

/// The quick reply hold used for the target item and for ordered earlier items.
pub const HOLD_QUICK_MS: u64 = 60;
/// The slow reply hold used for an earlier reply that must land after the target.
pub const HOLD_SLOW_MS: u64 = 1_500;

/// One controlled reply the runner applies to an item's read. Replies are listed
/// in release order and holds ascend in that order, so both array order and hold
/// time agree on which reply lands first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplyPlan {
    pub item: String,
    pub hold_ms: u64,
}

/// The exploration dimension a schedule came from. The label is carried on the
/// schedule; the enum is the generator's deterministic ordering of dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Variation {
    Baseline,
    ReversedReplies,
    SlowTargetReply,
    CacheToggled,
    ReturnToOriginal,
    RapidSwitch,
    ReversedWarmCache,
    ReturnToOriginalWarmCache,
}

impl Variation {
    /// Human-readable schedule label stored in the report.
    pub fn label(self, cache: CacheMode) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::ReversedReplies => "reversed replies",
            Self::SlowTargetReply => "slow target reply",
            Self::CacheToggled => match cache {
                CacheMode::Warm => "warm cache",
                CacheMode::Cold => "cold cache",
            },
            Self::ReturnToOriginal => "return to original",
            Self::RapidSwitch => "rapid switch",
            Self::ReversedWarmCache => match cache {
                CacheMode::Warm => "reversed replies, warm cache",
                CacheMode::Cold => "reversed replies, cold cache",
            },
            Self::ReturnToOriginalWarmCache => match cache {
                CacheMode::Warm => "return to original, warm cache",
                CacheMode::Cold => "return to original, cold cache",
            },
        }
    }
}

/// A full replay plan. Field names and JSON mirror the runner contract's
/// `RunnerSchedule`; `replies` is in release order (the contract's `replyOrder`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Schedule {
    pub id: u32,
    pub label: String,
    pub steps: Vec<ScenarioStep>,
    pub cache: CacheMode,
    pub replies: Vec<ReplyPlan>,
    pub seed: u64,
}

impl Schedule {
    /// Item keys in reply release order.
    pub fn reply_order(&self) -> Vec<String> {
        self.replies
            .iter()
            .map(|reply| reply.item.clone())
            .collect()
    }

    /// The last selected item: the requested target the rule observes.
    pub fn target(&self) -> Option<&str> {
        super::scenario::last_select(&self.steps)
    }

    /// Rebuilds a reduced schedule from the current one. The id, label, cache
    /// and seed stay fixed so a reduction replays the same timing conditions.
    pub(crate) fn reduced(&self, steps: Vec<ScenarioStep>, replies: Vec<ReplyPlan>) -> Self {
        Self {
            id: self.id,
            label: self.label.clone(),
            steps,
            cache: self.cache,
            replies,
            seed: self.seed,
        }
    }

    /// Content fingerprint used to dedupe schedules: steps, reply order, holds, cache.
    fn content_key(steps: &[ScenarioStep], replies: &[ReplyPlan], cache: CacheMode) -> String {
        serde_json::to_string(&(steps, replies, cache))
            .expect("a schedule's canonical content is JSON-serializable")
    }
}

struct Candidate {
    variation: Variation,
    steps: Vec<ScenarioStep>,
    replies: Vec<ReplyPlan>,
    cache: CacheMode,
}

/// Generates at most `budget.max_schedules` (never more than eight) unique,
/// deterministic schedules for a valid scenario. An invalid scenario yields no
/// schedules; the caller validates first. `budget` allows a caller to narrow the
/// replay allowance (for example remaining run budget); schedule content and
/// seeds depend only on the scenario and the generated schedule itself.
pub fn generate_schedules(spec: &ScenarioSpec, budget: &Budget) -> Vec<Schedule> {
    if spec.validate().is_err() {
        return Vec::new();
    }
    let limit = budget.max_schedules.min(MAX_SCHEDULES) as usize;
    if limit == 0 {
        return Vec::new();
    }
    let Some(target) = spec.target().map(str::to_owned) else {
        return Vec::new();
    };
    let first = first_selected(&spec.steps);
    let toggled = spec.cache.toggled();
    let mut candidates: Vec<Candidate> = Vec::new();

    // 1. Baseline: the scenario's own steps, replies released in selection order
    //    with the target last, and the scenario's starting cache state.
    let natural = release_order(&spec.steps, false);
    push_candidate(
        spec,
        &mut candidates,
        Variation::Baseline,
        spec.steps.clone(),
        &natural,
        &natural_holds(&natural),
        spec.cache,
    );

    // 2. Reversed replies: the target lands quickly (60 ms) while the earlier
    //    selection's reply lands much later (1500 ms) and can overwrite it.
    let reversed = release_order(&spec.steps, true);
    let reverse_holds = reversed_holds(&reversed, &target);
    push_candidate(
        spec,
        &mut candidates,
        Variation::ReversedReplies,
        spec.steps.clone(),
        &reversed,
        &reverse_holds,
        spec.cache,
    );

    // 3. Slow target reply: the requested item lands late but inside the budget,
    //    a legitimate slow transition that must still pass.
    let slow_target_holds = slow_target_holds(&natural, &target);
    push_candidate(
        spec,
        &mut candidates,
        Variation::SlowTargetReply,
        spec.steps.clone(),
        &natural,
        &slow_target_holds,
        spec.cache,
    );

    // 4. Cache toggled: the same clean sequence from the opposite cache state.
    let natural_holds = natural_holds(&natural);
    push_candidate(
        spec,
        &mut candidates,
        Variation::CacheToggled,
        spec.steps.clone(),
        &natural,
        &natural_holds,
        toggled,
    );

    // 5. Return to the original selection: append a selection of the first item
    //    when it differs from the current target and the step bound allows it.
    let return_steps = return_steps(spec, first.as_deref(), &target);
    if let Some(steps) = &return_steps {
        let Some(return_target) = super::scenario::last_select(steps).map(str::to_owned) else {
            return Vec::new();
        };
        let order = release_order(steps, true);
        let holds = reversed_holds(&order, &return_target);
        push_candidate(
            spec,
            &mut candidates,
            Variation::ReturnToOriginal,
            steps.clone(),
            &order,
            &holds,
            spec.cache,
        );
        // 8. Return to the original selection from the opposite cache state.
        push_candidate(
            spec,
            &mut candidates,
            Variation::ReturnToOriginalWarmCache,
            steps.clone(),
            &order,
            &holds,
            toggled,
        );
    }

    // 6. Rapid switch: select without waiting for intermediate content; a
    //    trailing wait for the requested item stays.
    let rapid_steps = rapid_steps(spec);
    if let Some(steps) = &rapid_steps {
        let order = release_order(steps, true);
        let holds = reversed_holds(&order, &target);
        push_candidate(
            spec,
            &mut candidates,
            Variation::RapidSwitch,
            steps.clone(),
            &order,
            &holds,
            spec.cache,
        );
    }

    // 7. Reversed replies from the opposite cache state.
    let reversed_holds = reversed_holds(&reversed, &target);
    push_candidate(
        spec,
        &mut candidates,
        Variation::ReversedWarmCache,
        spec.steps.clone(),
        &reversed,
        &reversed_holds,
        toggled,
    );

    // Deterministic dedupe and id assignment: ids are 1..=n in candidate order.
    // Seeds depend only on the scenario digest and schedule content, so a smaller
    // budget yields a prefix of the same schedules with the same ids and seeds.
    let spec_digest = spec.canonical_digest();
    let mut seen: HashSet<String> = HashSet::new();
    let mut schedules = Vec::with_capacity(limit);
    for candidate in candidates {
        if schedules.len() >= limit {
            break;
        }
        let key = Schedule::content_key(&candidate.steps, &candidate.replies, candidate.cache);
        if !seen.insert(key.clone()) {
            continue;
        }
        let seed = seed_for(&spec_digest, &key);
        let id = u32::try_from(schedules.len() + 1).unwrap_or(u32::MAX);
        let label = candidate.variation.label(candidate.cache).to_owned();
        schedules.push(Schedule {
            id,
            label,
            steps: candidate.steps,
            cache: candidate.cache,
            replies: candidate.replies,
            seed,
        });
    }
    schedules
}

/// One deterministic timing variation that is not among the generated discovery schedules: the
/// same steps as `base`, the opposite cache state, fresh reply holds and a seed of its own. Used
/// by the independent verifier, never by ordinary discovery, so a repair cannot pass only the
/// exact timing it was discovered with.
pub fn unseen_variation(spec: &ScenarioSpec, base: &Schedule) -> Option<Schedule> {
    if spec.validate().is_err() || spec.validate_schedule_steps(&base.steps).is_err() {
        return None;
    }
    let target = base.target().map(str::to_owned)?;
    let order = release_order(&base.steps, false);
    if order.is_empty() {
        return None;
    }
    let holds: Vec<u64> = order
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let index = index as u64;
            if *item == target {
                915 + index * 37
            } else {
                335 + index * 143
            }
        })
        .collect();
    let replies: Vec<ReplyPlan> = order
        .iter()
        .zip(holds)
        .map(|(item, hold_ms)| ReplyPlan {
            item: item.clone(),
            hold_ms,
        })
        .collect();
    let cache = base.cache.toggled();
    let key = Schedule::content_key(&base.steps, &replies, cache);
    let seed = seed_for(
        &spec.canonical_digest(),
        &format!("unseen variation\n{key}"),
    );
    Some(Schedule {
        id: base.id,
        label: "unseen variation".to_owned(),
        steps: base.steps.clone(),
        cache,
        replies,
        seed,
    })
}

/// Candidate builder shared by every variation. A candidate that no longer
/// expresses the rule's minimum shape is skipped.
fn push_candidate(
    spec: &ScenarioSpec,
    out: &mut Vec<Candidate>,
    variation: Variation,
    steps: Vec<ScenarioStep>,
    order: &[String],
    holds: &[u64],
    cache: CacheMode,
) {
    if spec.validate_steps(&steps).is_err() || order.len() != holds.len() {
        return;
    }
    let replies = order
        .iter()
        .zip(holds)
        .map(|(item, hold_ms)| ReplyPlan {
            item: item.clone(),
            hold_ms: *hold_ms,
        })
        .collect();
    out.push(Candidate {
        variation,
        steps,
        replies,
        cache,
    });
}

fn seed_for(spec_digest: &str, content_key: &str) -> u64 {
    let digest = sha256_bytes(format!("seed\n{spec_digest}\n{content_key}").as_bytes());
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(bytes)
}

fn first_selected(steps: &[ScenarioStep]) -> Option<String> {
    steps.iter().find_map(|step| match step {
        ScenarioStep::Select { item } => Some(item.clone()),
        _ => None,
    })
}

/// Items whose reads happen, in release order. Selected items are ordered by
/// their last selection (so the requested target is last in the baseline), then
/// reversed for out-of-order schedules; selected items only, because a read
/// happens on selection.
fn release_order(steps: &[ScenarioStep], reversed: bool) -> Vec<String> {
    let mut selected: Vec<String> = Vec::new();
    for step in steps.iter().rev() {
        if let ScenarioStep::Select { item } = step
            && !selected.contains(item)
        {
            selected.push(item.clone());
        }
    }
    selected.reverse(); // ascending last selection: the target is last
    if reversed {
        selected.reverse();
    }
    selected
}

/// Natural order: ordered replies land at 60 ms, 120 ms, ... so the target last.
fn natural_holds(order: &[String]) -> Vec<u64> {
    order
        .iter()
        .enumerate()
        .map(|(index, _)| HOLD_QUICK_MS * (index as u64 + 1))
        .collect()
}

/// Reversed order: the target lands at 60 ms and earlier replies at 1500 ms,
/// 1560 ms, ... so an earlier reply lands after the target but well inside the
/// replay budget.
fn reversed_holds(order: &[String], target: &str) -> Vec<u64> {
    order
        .iter()
        .enumerate()
        .map(|(index, item)| {
            if item == target {
                HOLD_QUICK_MS
            } else {
                HOLD_SLOW_MS + index.saturating_sub(1) as u64 * HOLD_QUICK_MS
            }
        })
        .collect()
}

/// Slow target: earlier replies land quickly; the target lands at 1500 ms.
fn slow_target_holds(order: &[String], target: &str) -> Vec<u64> {
    order
        .iter()
        .enumerate()
        .map(|(index, item)| {
            if item == target {
                HOLD_SLOW_MS
            } else {
                HOLD_QUICK_MS * (index as u64 + 1)
            }
        })
        .collect()
}

/// Appends a selection of the first selected item when it differs from the
/// target and the step bound allows it. Returns `None` when the scenario already
/// returns to its first item or has no room for another step.
fn return_steps(
    spec: &ScenarioSpec,
    first: Option<&str>,
    target: &str,
) -> Option<Vec<ScenarioStep>> {
    let first = first?;
    if first == target || spec.steps.len() >= MAX_STEPS {
        return None;
    }
    let mut steps = spec.steps.clone();
    steps.push(ScenarioStep::select(first));
    Some(steps)
}

/// Drops intermediate waits before the last selection, keeping a trailing wait
/// for the requested item. Returns `None` when no wait is removed.
fn rapid_steps(spec: &ScenarioSpec) -> Option<Vec<ScenarioStep>> {
    let last_select = spec
        .steps
        .iter()
        .rposition(|step| matches!(step, ScenarioStep::Select { .. }))?;
    let steps: Vec<ScenarioStep> = spec
        .steps
        .iter()
        .enumerate()
        .filter(|(index, step)| {
            !(*index < last_select && matches!(step, ScenarioStep::WaitFor { .. }))
        })
        .map(|(_, step)| step.clone())
        .collect();
    (steps != spec.steps).then_some(steps)
}
