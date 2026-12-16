//! Bounded, deterministic exploration schedules. A schedule only names allowed steps, synthetic
//! items and reply hold times; the runner executes it and never chooses steps or judges a rule.

use orbyn_contracts::{RunnerReply, RunnerSchedule, ScenarioCache, ScenarioSpec, ScenarioStep};

pub const DEFAULT_MAX_SCHEDULES: u32 = 8;
pub const DEFAULT_REPEATS: u32 = 3;
pub const DEFAULT_REPLAY_MS: u64 = 120_000;
const QUICK_MS: u64 = 60;
const SLOW_MS: u64 = 1_500;
const MEDIUM_MS: u64 = 300;

/// The scenario's exploration budget. At most eight schedules, three fresh repeats and a
/// two-minute replay budget after builds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Budget {
    pub max_schedules: u32,
    pub repeats: u32,
    pub replay_ms: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_schedules: DEFAULT_MAX_SCHEDULES,
            repeats: DEFAULT_REPEATS,
            replay_ms: DEFAULT_REPLAY_MS,
        }
    }
}

impl Budget {
    pub fn bounded(self) -> Self {
        Self {
            max_schedules: self.max_schedules.clamp(1, DEFAULT_MAX_SCHEDULES),
            repeats: self.repeats.clamp(1, DEFAULT_REPEATS),
            replay_ms: self.replay_ms.clamp(1_000, DEFAULT_REPLAY_MS),
        }
    }
}

/// One concrete schedule handed to the runner.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannedSchedule {
    pub id: u32,
    pub label: String,
    pub steps: Vec<ScenarioStep>,
    pub cache: ScenarioCache,
    /// One entry per synthetic item, whether or not the steps read it.
    pub replies: Vec<RunnerReply>,
    pub seed: u64,
}

impl PlannedSchedule {
    pub fn to_runner(&self) -> RunnerSchedule {
        RunnerSchedule {
            id: self.id,
            label: self.label.clone(),
            steps: self.steps.clone(),
            cache: self.cache,
            replies: self.replies.clone(),
            seed: self.seed,
        }
    }

    /// Item keys in the order their replies are released (shortest hold first).
    pub fn reply_order(&self) -> Vec<String> {
        let mut replies = self.replies.clone();
        replies.sort_by(|left, right| {
            left.hold_ms
                .cmp(&right.hold_ms)
                .then_with(|| left.item.cmp(&right.item))
        });
        replies.into_iter().map(|reply| reply.item).collect()
    }

    /// Canonical identity of the schedule within one scenario, for deduplication.
    pub fn key(&self) -> String {
        serde_json::to_string(&(&self.steps, self.cache, &self.replies)).unwrap_or_default()
    }
}

fn selected_items(steps: &[ScenarioStep]) -> Vec<String> {
    steps
        .iter()
        .filter_map(|step| match step {
            ScenarioStep::Select { item } => Some(item.clone()),
            _ => None,
        })
        .collect()
}

fn holds(
    items: &[String],
    first: Option<&str>,
    target: Option<&str>,
    first_ms: u64,
    target_ms: u64,
    other_ms: u64,
) -> Vec<RunnerReply> {
    items
        .iter()
        .map(|item| {
            let hold_ms = if Some(item.as_str()) == first && first != target {
                first_ms
            } else if Some(item.as_str()) == target {
                target_ms
            } else if Some(item.as_str()) == first {
                first_ms
            } else {
                other_ms
            };
            RunnerReply {
                item: item.clone(),
                hold_ms,
            }
        })
        .collect()
}

fn all_holds(items: &[String], hold_ms: u64) -> Vec<RunnerReply> {
    items
        .iter()
        .map(|item| RunnerReply {
            item: item.clone(),
            hold_ms,
        })
        .collect()
}

fn seed_for(spec: &ScenarioSpec, index: u32) -> u64 {
    // FNV-1a over the canonical scenario and schedule index: deterministic, no clock.
    let bytes = serde_json::to_vec(spec).unwrap_or_default();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes.iter().chain(index.to_le_bytes().iter()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Generates the bounded exploration plan: at most eight deterministic schedules varying reply
/// ordering, reply timing, cache state and return-to-original selection. It never enumerates
/// combinations beyond that budget.
pub fn generate_schedules(spec: &ScenarioSpec, budget: Budget) -> Vec<PlannedSchedule> {
    let budget = budget.bounded();
    if spec.items.len() < 2 || spec.items.len() > 4 {
        return Vec::new();
    }
    if !matches!(spec.steps.first(), Some(ScenarioStep::Open)) || spec.steps.len() > 8 {
        return Vec::new();
    }
    let selected = selected_items(&spec.steps);
    let Some(target) = selected.last().cloned() else {
        return Vec::new();
    };
    let first = selected.first().cloned();
    let keys: Vec<String> = spec.items.iter().map(|item| item.key.clone()).collect();
    let base = spec.steps.clone();
    let return_steps = {
        let mut steps = base.clone();
        if let Some(first) = first.as_ref()
            && first != &target
            && !matches!(steps.last(), Some(ScenarioStep::Select { item }) if item == first)
        {
            steps.push(ScenarioStep::Select {
                item: first.clone(),
            });
        }
        steps
    };
    let has_return = return_steps != base;
    let nominal_cache = spec.cache;
    let other_cache = match nominal_cache {
        ScenarioCache::Cold => ScenarioCache::Warm,
        ScenarioCache::Warm => ScenarioCache::Cold,
    };

    // (label, steps, cache, replies). Reply holds are well separated so the intended order is
    // robust on a loaded machine; the runner holds only replies for items it reads.
    let mut drafts: Vec<(String, Vec<ScenarioStep>, ScenarioCache, Vec<RunnerReply>)> = vec![
        (
            "in order".into(),
            base.clone(),
            nominal_cache,
            all_holds(&keys, QUICK_MS),
        ),
        (
            "first reply last".into(),
            base.clone(),
            ScenarioCache::Cold,
            holds(
                &keys,
                first.as_deref(),
                Some(&target),
                SLOW_MS,
                QUICK_MS,
                QUICK_MS,
            ),
        ),
        (
            "first reply last, warm cache".into(),
            base.clone(),
            ScenarioCache::Warm,
            holds(
                &keys,
                first.as_deref(),
                Some(&target),
                SLOW_MS,
                QUICK_MS,
                QUICK_MS,
            ),
        ),
        (
            "selected reply slow".into(),
            base.clone(),
            ScenarioCache::Cold,
            holds(
                &keys,
                first.as_deref(),
                Some(&target),
                QUICK_MS,
                SLOW_MS,
                QUICK_MS,
            ),
        ),
        (
            "in order, other cache".into(),
            base.clone(),
            other_cache,
            all_holds(&keys, QUICK_MS),
        ),
        (
            "all replies slow".into(),
            base.clone(),
            ScenarioCache::Cold,
            all_holds(&keys, MEDIUM_MS),
        ),
    ];
    if has_return {
        drafts.push((
            "return to first".into(),
            return_steps.clone(),
            ScenarioCache::Cold,
            holds(
                &keys,
                first.as_deref(),
                Some(&target),
                QUICK_MS,
                MEDIUM_MS,
                QUICK_MS,
            ),
        ));
        drafts.push((
            "return to first, warm cache".into(),
            return_steps,
            ScenarioCache::Warm,
            all_holds(&keys, QUICK_MS),
        ));
    }

    let mut seen = std::collections::HashSet::new();
    let mut planned = Vec::with_capacity(drafts.len());
    for (label, steps, cache, replies) in drafts {
        if planned.len() >= budget.max_schedules as usize {
            break;
        }
        let candidate = PlannedSchedule {
            id: planned.len() as u32 + 1,
            label,
            steps,
            cache,
            replies,
            seed: seed_for(spec, planned.len() as u32),
        };
        if seen.insert(candidate.key()) {
            planned.push(candidate);
        }
    }
    planned
}
