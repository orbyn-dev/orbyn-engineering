//! Paired task-cluster bootstrap evaluation and pre-registered decision rule
//! for `OrbynHarness` vs. a single baseline (`PiRuntime` or `DeepSeekHarness`).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::benchmark::{
    BenchmarkCorpus, RunComparisonMode, RuntimeKind, RuntimeProfile, TaskStratum, TrialObservation,
    grade_trial,
};

/// Pre-registered decision thresholds for paired comparisons.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecisionThresholds {
    pub min_success_rate_delta: f64,
    pub max_time_ratio: f64,
    pub max_cost_ratio: f64,
    pub confidence_level: f64,
}

impl DecisionThresholds {
    /// Pre-registered thresholds from issue #4304 / #4327.
    pub const fn preregistered_4304() -> Self {
        Self {
            min_success_rate_delta: -0.03,
            max_time_ratio: 0.80,
            max_cost_ratio: 0.85,
            confidence_level: 0.95,
        }
    }
}

/// Provenance of benchmark trials.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrialProvenance {
    OfflineFixture,
    AuthorizedLive,
}

/// Single recorded trial used as input to paired comparison evaluation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordedTrial {
    pub task_id: String,
    pub repeat_index: u32,
    pub pair_order: u8,
    pub provenance: TrialProvenance,
    pub profile: RuntimeProfile,
    pub observation: TrialObservation,
}

/// Two-sided percentile confidence interval.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConfidenceInterval {
    pub lower: f64,
    pub upper: f64,
}

/// Final paired comparison verdict.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonVerdict {
    Passed,
    Failed(String),
    Inconclusive(String),
}

/// Paired comparison report between `OrbynHarness` and one baseline runtime.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PairedComparisonReport {
    pub baseline_kind: RuntimeKind,
    pub comparison_mode: RunComparisonMode,
    pub thresholds: DecisionThresholds,
    pub seed: u64,
    pub resamples: usize,
    pub matched_task_count: usize,
    pub matched_pair_count: usize,
    pub orbyn_success_rate: f64,
    pub baseline_success_rate: f64,
    pub success_rate_delta: f64,
    pub time_ratio: Option<f64>,
    pub cost_ratio: Option<f64>,
    pub success_rate_delta_ci: Option<ConfidenceInterval>,
    pub time_ratio_ci: Option<ConfidenceInterval>,
    pub cost_ratio_ci: Option<ConfidenceInterval>,
    pub coverage_gaps: Vec<String>,
    pub excluded_native_default_count: usize,
    pub competitive_claim_allowed: bool,
    pub verdict: ComparisonVerdict,
}

struct GradedPair {
    orbyn_success: bool,
    baseline_success: bool,
    orbyn_time_ms: u64,
    baseline_time_ms: u64,
    orbyn_spend: f64,
    baseline_spend: f64,
}

/// Evaluates `OrbynHarness` against ONE baseline (`PiRuntime` or
/// `DeepSeekHarness`) in `Matched` mode using deterministic seeded
/// stratified task-cluster bootstrap resampling.
pub fn evaluate_paired_comparison(
    corpus: &BenchmarkCorpus,
    baseline_kind: RuntimeKind,
    trials: &[RecordedTrial],
    seed: u64,
    resamples: usize,
) -> PairedComparisonReport {
    let thresholds = DecisionThresholds::preregistered_4304();
    let fail_early = |gaps, excluded, reason: &str| PairedComparisonReport {
        baseline_kind,
        comparison_mode: RunComparisonMode::Matched,
        thresholds,
        seed,
        resamples,
        matched_task_count: 0,
        matched_pair_count: 0,
        orbyn_success_rate: 0.0,
        baseline_success_rate: 0.0,
        success_rate_delta: 0.0,
        time_ratio: None,
        cost_ratio: None,
        success_rate_delta_ci: None,
        time_ratio_ci: None,
        cost_ratio_ci: None,
        coverage_gaps: gaps,
        excluded_native_default_count: excluded,
        competitive_claim_allowed: false,
        verdict: ComparisonVerdict::Inconclusive(reason.to_string()),
    };
    if baseline_kind == RuntimeKind::OrbynHarness {
        return fail_early(
            vec!["baseline_kind must be pi_runtime or deep_seek_harness".to_string()],
            0,
            "invalid baseline runtime",
        );
    }
    if resamples == 0 {
        return fail_early(Vec::new(), 0, "resamples must be greater than zero");
    }

    let mut coverage_gaps = Vec::new();
    let mut excluded_native = 0usize;
    let mut orbyn_slots: BTreeMap<(String, u32), &RecordedTrial> = BTreeMap::new();
    let mut base_slots: BTreeMap<(String, u32), &RecordedTrial> = BTreeMap::new();

    for trial in trials {
        let kind = trial.profile.runtime_kind;
        if kind != RuntimeKind::OrbynHarness && kind != baseline_kind {
            continue;
        }
        if trial.profile.comparison_mode == RunComparisonMode::NativeDefault {
            excluded_native += 1;
            continue;
        }
        if corpus.task(&trial.task_id).is_none() {
            coverage_gaps.push(format!("unknown task_id: {}", trial.task_id));
            continue;
        }
        let key = (trial.task_id.clone(), trial.repeat_index);
        let slots = if kind == RuntimeKind::OrbynHarness {
            &mut orbyn_slots
        } else {
            &mut base_slots
        };
        if slots.insert(key.clone(), trial).is_some() {
            coverage_gaps.push(format!("duplicate trial for {} repeat {}", key.0, key.1));
        }
    }

    let all_keys: BTreeSet<(String, u32)> = orbyn_slots
        .keys()
        .chain(base_slots.keys())
        .cloned()
        .collect();
    let mut by_stratum: BTreeMap<TaskStratum, BTreeMap<String, Vec<GradedPair>>> = BTreeMap::new();
    let mut any_offline = false;
    let mut any_unknown_spend = false;
    let mut matched_pair_count = 0usize;

    for key in &all_keys {
        let (Some(orbyn), Some(base)) = (orbyn_slots.get(key), base_slots.get(key)) else {
            coverage_gaps.push(format!("unmatched pair for {} repeat {}", key.0, key.1));
            continue;
        };
        if let Err(err) = orbyn
            .profile
            .validate()
            .and_then(|()| base.profile.validate())
        {
            coverage_gaps.push(format!("invalid profile on {}: {err}", key.0));
            continue;
        }
        let mismatches = orbyn.profile.matched_control_mismatches(&base.profile);
        if !mismatches.is_empty() {
            coverage_gaps.push(format!(
                "profile mismatch on {} repeat {}: {}",
                key.0,
                key.1,
                mismatches.join("; ")
            ));
            continue;
        }
        if orbyn.provenance != TrialProvenance::AuthorizedLive
            || base.provenance != TrialProvenance::AuthorizedLive
        {
            any_offline = true;
        }
        let Some(task) = corpus.task(&key.0) else {
            continue;
        };
        let o_v = grade_trial(task, &orbyn.observation);
        let b_v = grade_trial(task, &base.observation);
        let valid_spend = |s: Option<f64>| s.filter(|v| v.is_finite() && *v >= 0.0);
        let (Some(o_spend), Some(b_spend)) =
            (valid_spend(o_v.spend_usd), valid_spend(b_v.spend_usd))
        else {
            any_unknown_spend = true;
            continue;
        };
        matched_pair_count += 1;
        by_stratum
            .entry(task.stratum)
            .or_default()
            .entry(task.id.clone())
            .or_default()
            .push(GradedPair {
                orbyn_success: o_v.verified_success,
                baseline_success: b_v.verified_success,
                orbyn_time_ms: o_v.effective_elapsed_ms,
                baseline_time_ms: b_v.effective_elapsed_ms,
                orbyn_spend: o_spend,
                baseline_spend: b_spend,
            });
    }

    for task in &corpus.tasks {
        if !by_stratum
            .get(&task.stratum)
            .is_some_and(|m| m.contains_key(&task.id))
        {
            coverage_gaps.push(format!("missing matched trials for task {}", task.id));
        }
    }
    if any_unknown_spend {
        return fail_early(coverage_gaps, excluded_native, "unknown or invalid spend");
    }
    if !coverage_gaps.is_empty() || matched_pair_count == 0 {
        return fail_early(coverage_gaps, excluded_native, "missing or unmatched pairs");
    }

    let strata: Vec<Vec<&[GradedPair]>> = by_stratum
        .values()
        .map(|m| m.values().map(Vec::as_slice).collect())
        .collect();
    let matched_task_count: usize = strata.iter().map(Vec::len).sum();
    let all_pairs: Vec<&GradedPair> = strata
        .iter()
        .flat_map(|s| s.iter().flat_map(|p| p.iter()))
        .collect();
    let point = summarize_pairs(&all_pairs);
    if point.baseline_successes == 0 {
        return PairedComparisonReport {
            matched_task_count,
            matched_pair_count,
            orbyn_success_rate: point.orbyn_success_rate,
            success_rate_delta: point.success_rate_delta,
            time_ratio: point.time_ratio,
            cost_ratio: point.cost_ratio,
            ..fail_early(
                coverage_gaps,
                excluded_native,
                "zero baseline verified successes",
            )
        };
    }
    let (Some(point_time_ratio), Some(point_cost_ratio)) = (point.time_ratio, point.cost_ratio)
    else {
        return fail_early(coverage_gaps, excluded_native, "zero baseline time or cost");
    };

    let mut rng = SplitMix64(seed);
    let mut delta_samples = Vec::with_capacity(resamples);
    let mut time_samples = Vec::with_capacity(resamples);
    let mut cost_samples = Vec::with_capacity(resamples);
    let mut sample_buf = Vec::with_capacity(matched_pair_count);
    for _ in 0..resamples {
        sample_buf.clear();
        for stratum_tasks in &strata {
            let n = stratum_tasks.len();
            for _ in 0..n {
                sample_buf.extend(stratum_tasks[rng.next_usize(n)].iter());
            }
        }
        let stats = summarize_pairs(&sample_buf);
        let (Some(tr), Some(cr)) = (stats.time_ratio, stats.cost_ratio) else {
            return fail_early(
                coverage_gaps,
                excluded_native,
                "bootstrap sample had zero baseline time or cost denominator",
            );
        };
        delta_samples.push(stats.success_rate_delta);
        time_samples.push(tr);
        cost_samples.push(cr);
    }

    let delta_ci = percentile_ci(&mut delta_samples, thresholds.confidence_level);
    let time_ci = percentile_ci(&mut time_samples, thresholds.confidence_level);
    let cost_ci = percentile_ci(&mut cost_samples, thresholds.confidence_level);
    let verdict = decide_verdict(delta_ci, time_ci, cost_ci, thresholds);
    let competitive_claim_allowed = !any_offline && matches!(verdict, ComparisonVerdict::Passed);

    PairedComparisonReport {
        matched_task_count,
        matched_pair_count,
        orbyn_success_rate: point.orbyn_success_rate,
        baseline_success_rate: point.baseline_success_rate,
        success_rate_delta: point.success_rate_delta,
        time_ratio: Some(point_time_ratio),
        cost_ratio: Some(point_cost_ratio),
        success_rate_delta_ci: Some(delta_ci),
        time_ratio_ci: Some(time_ci),
        cost_ratio_ci: Some(cost_ci),
        competitive_claim_allowed,
        verdict,
        ..fail_early(coverage_gaps, excluded_native, "")
    }
}

struct PairSummary {
    baseline_successes: usize,
    orbyn_success_rate: f64,
    baseline_success_rate: f64,
    success_rate_delta: f64,
    time_ratio: Option<f64>,
    cost_ratio: Option<f64>,
}

fn summarize_pairs(pairs: &[&GradedPair]) -> PairSummary {
    let n = pairs.len().max(1) as f64;
    let (mut o_ok, mut b_ok, mut o_ms, mut b_ms, mut o_usd, mut b_usd) =
        (0usize, 0usize, 0u128, 0u128, 0.0f64, 0.0f64);
    for p in pairs {
        o_ok += usize::from(p.orbyn_success);
        b_ok += usize::from(p.baseline_success);
        o_ms += u128::from(p.orbyn_time_ms);
        b_ms += u128::from(p.baseline_time_ms);
        o_usd += p.orbyn_spend;
        b_usd += p.baseline_spend;
    }
    let (orbyn_rate, base_rate) = if pairs.is_empty() {
        (0.0, 0.0)
    } else {
        (o_ok as f64 / n, b_ok as f64 / n)
    };
    PairSummary {
        baseline_successes: b_ok,
        orbyn_success_rate: orbyn_rate,
        baseline_success_rate: base_rate,
        success_rate_delta: orbyn_rate - base_rate,
        time_ratio: (b_ms > 0).then_some(o_ms as f64 / b_ms as f64),
        cost_ratio: (b_usd > 0.0 && o_usd.is_finite() && b_usd.is_finite())
            .then_some(o_usd / b_usd)
            .filter(|r| r.is_finite()),
    }
}

fn decide_verdict(
    delta: ConfidenceInterval,
    time: ConfidenceInterval,
    cost: ConfidenceInterval,
    t: DecisionThresholds,
) -> ComparisonVerdict {
    if delta.lower >= t.min_success_rate_delta
        && time.upper <= t.max_time_ratio
        && cost.upper <= t.max_cost_ratio
    {
        ComparisonVerdict::Passed
    } else if delta.upper < t.min_success_rate_delta {
        ComparisonVerdict::Failed("success rate delta below threshold".into())
    } else if time.lower > t.max_time_ratio {
        ComparisonVerdict::Failed("time ratio exceeds threshold".into())
    } else if cost.lower > t.max_cost_ratio {
        ComparisonVerdict::Failed("cost ratio exceeds threshold".into())
    } else {
        ComparisonVerdict::Inconclusive("CI straddles pre-registered threshold".into())
    }
}

fn percentile_ci(values: &mut [f64], confidence_level: f64) -> ConfidenceInterval {
    values.sort_by(f64::total_cmp);
    let alpha = (1.0 - confidence_level).clamp(0.0, 1.0);
    let max_idx = values.len().saturating_sub(1);
    let lo = (((alpha / 2.0) * max_idx as f64).floor() as usize).min(max_idx);
    let hi = (((1.0 - alpha / 2.0) * max_idx as f64).ceil() as usize).min(max_idx);
    ConfidenceInterval {
        lower: values[lo],
        upper: values[hi],
    }
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            0
        } else {
            (self.next_u64() % (bound as u64)) as usize
        }
    }
}
