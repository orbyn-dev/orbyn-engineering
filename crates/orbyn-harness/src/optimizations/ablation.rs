//! Controlled one-variable-at-a-time ablation comparison and automatic rollback.

use serde::{Deserialize, Serialize};

use crate::optimizations::OptimizationFlags;

/// Maximum tolerated tool-call amplification ratio in basis points (1.25x = 12_500 bps).
pub const MAX_CALL_AMPLIFICATION_BPS: u32 = 12_500;

/// Measured performance, cost (including compaction), correctness, and memory
/// telemetry for one baseline or candidate optimization run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AblationMetric {
    pub median_latency_ms: u64,
    pub p95_latency_ms: u64,
    pub base_cost_micro_usd: u64,
    pub compaction_cost_micro_usd: u64,
    pub total_tasks: u32,
    pub verified_successes: u32,
    pub missed_context: u32,
    pub stale_reads: u32,
    pub tool_calls_total: u32,
    pub peak_memory_bytes: u64,
    pub cached_read_tokens: u64,
}

impl AblationMetric {
    /// Total cost in micro-USD including both base inference and compaction cost.
    pub const fn total_cost_micro_usd(&self) -> u64 {
        self.base_cost_micro_usd
            .saturating_add(self.compaction_cost_micro_usd)
    }
}

/// Reason an ablation candidate was automatically rejected and rolled back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RollbackReason {
    TaskCountMismatch {
        baseline_tasks: u32,
        candidate_tasks: u32,
    },
    VerifiedSuccessRegression {
        baseline: u32,
        candidate: u32,
    },
    StaleReadDetected {
        count: u32,
    },
    MissedContextDetected {
        count: u32,
    },
    CallAmplificationRegression {
        baseline_calls: u32,
        candidate_calls: u32,
        ratio_bps: u32,
    },
    CompactionCostExceedsSavings {
        baseline_total_micro_usd: u64,
        candidate_total_micro_usd: u64,
    },
    TotalCostRegression {
        baseline_total_micro_usd: u64,
        candidate_total_micro_usd: u64,
    },
    LatencyRegression {
        baseline_median_ms: u64,
        candidate_median_ms: u64,
        baseline_p95_ms: u64,
        candidate_p95_ms: u64,
    },
    PeakMemoryRegression {
        baseline_bytes: u64,
        candidate_bytes: u64,
    },
    NoMeasurableImprovement,
}

/// Retain-or-rollback verdict for a controlled ablation comparison.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AblationDecision {
    Retain,
    Rollback { reasons: Vec<RollbackReason> },
}

/// Full comparison report between a baseline run and a candidate optimization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AblationReport {
    pub label: String,
    pub baseline_flags: OptimizationFlags,
    pub candidate_flags: OptimizationFlags,
    pub effective_flags: OptimizationFlags,
    pub decision: AblationDecision,
    pub median_latency_delta_ms: i64,
    pub p95_latency_delta_ms: i64,
    pub total_cost_delta_micro_usd: i64,
    pub peak_memory_delta_bytes: i64,
    pub verified_success_delta: i32,
    pub call_amplification_ratio_bps: u32,
}

impl AblationReport {
    pub fn is_retained(&self) -> bool {
        matches!(self.decision, AblationDecision::Retain)
    }
}

fn saturating_delta_i64(candidate: u64, baseline: u64) -> i64 {
    let fallback = if candidate >= baseline {
        i64::MAX
    } else {
        i64::MIN
    };
    i64::try_from(i128::from(candidate) - i128::from(baseline)).unwrap_or(fallback)
}

fn compute_call_amplification_bps(baseline_calls: u32, candidate_calls: u32) -> u32 {
    if baseline_calls == 0 {
        return if candidate_calls == 0 {
            10_000
        } else {
            u32::MAX
        };
    }
    let scaled = (u64::from(candidate_calls).saturating_mul(10_000)) / u64::from(baseline_calls);
    u32::try_from(scaled).unwrap_or(u32::MAX)
}

/// Compares a baseline run (with default `OptimizationFlags::baseline()`) against
/// one candidate optimization configuration and automatically rolls back on any
/// regression or lack of measurable improvement.
pub fn compare_ablation_candidate(
    label: impl Into<String>,
    candidate_flags: OptimizationFlags,
    baseline: &AblationMetric,
    candidate: &AblationMetric,
) -> AblationReport {
    compare_ablation_candidate_from_baseline(
        label,
        OptimizationFlags::baseline(),
        candidate_flags,
        baseline,
        candidate,
    )
}

/// Compares a baseline configuration (`baseline_flags`) against a candidate
/// configuration (`candidate_flags`). On rollback, restores `baseline_flags`
/// so previously retained optimizations are preserved when a newly added flag regresses.
pub fn compare_ablation_candidate_from_baseline(
    label: impl Into<String>,
    baseline_flags: OptimizationFlags,
    candidate_flags: OptimizationFlags,
    baseline: &AblationMetric,
    candidate: &AblationMetric,
) -> AblationReport {
    let mut reasons = Vec::new();

    if baseline.total_tasks == 0
        || candidate.total_tasks == 0
        || baseline.total_tasks != candidate.total_tasks
    {
        reasons.push(RollbackReason::TaskCountMismatch {
            baseline_tasks: baseline.total_tasks,
            candidate_tasks: candidate.total_tasks,
        });
    }

    let success_rate_regressed = if baseline.total_tasks > 0 && candidate.total_tasks > 0 {
        u64::from(candidate.verified_successes) * u64::from(baseline.total_tasks)
            < u64::from(baseline.verified_successes) * u64::from(candidate.total_tasks)
    } else {
        candidate.verified_successes < baseline.verified_successes
    };
    if success_rate_regressed {
        reasons.push(RollbackReason::VerifiedSuccessRegression {
            baseline: baseline.verified_successes,
            candidate: candidate.verified_successes,
        });
    }

    if candidate.stale_reads > 0 {
        reasons.push(RollbackReason::StaleReadDetected {
            count: candidate.stale_reads,
        });
    }
    if candidate.missed_context > 0 {
        reasons.push(RollbackReason::MissedContextDetected {
            count: candidate.missed_context,
        });
    }

    let call_amplification_ratio_bps =
        compute_call_amplification_bps(baseline.tool_calls_total, candidate.tool_calls_total);
    if candidate.tool_calls_total > baseline.tool_calls_total
        && call_amplification_ratio_bps > MAX_CALL_AMPLIFICATION_BPS
    {
        reasons.push(RollbackReason::CallAmplificationRegression {
            baseline_calls: baseline.tool_calls_total,
            candidate_calls: candidate.tool_calls_total,
            ratio_bps: call_amplification_ratio_bps,
        });
    }

    let baseline_total_cost = baseline.total_cost_micro_usd();
    let candidate_total_cost = candidate.total_cost_micro_usd();

    if candidate_total_cost > baseline_total_cost {
        if candidate.compaction_cost_micro_usd > baseline.compaction_cost_micro_usd {
            reasons.push(RollbackReason::CompactionCostExceedsSavings {
                baseline_total_micro_usd: baseline_total_cost,
                candidate_total_micro_usd: candidate_total_cost,
            });
        } else {
            reasons.push(RollbackReason::TotalCostRegression {
                baseline_total_micro_usd: baseline_total_cost,
                candidate_total_micro_usd: candidate_total_cost,
            });
        }
    }

    if candidate.median_latency_ms > baseline.median_latency_ms
        || candidate.p95_latency_ms > baseline.p95_latency_ms
    {
        reasons.push(RollbackReason::LatencyRegression {
            baseline_median_ms: baseline.median_latency_ms,
            candidate_median_ms: candidate.median_latency_ms,
            baseline_p95_ms: baseline.p95_latency_ms,
            candidate_p95_ms: candidate.p95_latency_ms,
        });
    }

    if candidate.peak_memory_bytes > baseline.peak_memory_bytes {
        reasons.push(RollbackReason::PeakMemoryRegression {
            baseline_bytes: baseline.peak_memory_bytes,
            candidate_bytes: candidate.peak_memory_bytes,
        });
    }

    let improved_latency = candidate.median_latency_ms < baseline.median_latency_ms
        || candidate.p95_latency_ms < baseline.p95_latency_ms;
    let improved_cost = candidate_total_cost < baseline_total_cost;
    let improved_memory = candidate.peak_memory_bytes < baseline.peak_memory_bytes;

    if reasons.is_empty() && !improved_latency && !improved_cost && !improved_memory {
        reasons.push(RollbackReason::NoMeasurableImprovement);
    }

    let (decision, effective_flags) = if reasons.is_empty() {
        (AblationDecision::Retain, candidate_flags)
    } else {
        (AblationDecision::Rollback { reasons }, baseline_flags)
    };

    AblationReport {
        label: label.into(),
        baseline_flags,
        candidate_flags,
        effective_flags,
        decision,
        median_latency_delta_ms: saturating_delta_i64(
            candidate.median_latency_ms,
            baseline.median_latency_ms,
        ),
        p95_latency_delta_ms: saturating_delta_i64(
            candidate.p95_latency_ms,
            baseline.p95_latency_ms,
        ),
        total_cost_delta_micro_usd: saturating_delta_i64(candidate_total_cost, baseline_total_cost),
        peak_memory_delta_bytes: saturating_delta_i64(
            candidate.peak_memory_bytes,
            baseline.peak_memory_bytes,
        ),
        verified_success_delta: (candidate.verified_successes as i32)
            .saturating_sub(baseline.verified_successes as i32),
        call_amplification_ratio_bps,
    }
}
