//! Pure, deterministic outcome, intervention, and cost digest aggregator (#4449).
//!
//! Reconciles all metrics strictly to the same candidate set and half-open time
//! window `[window_start_ms, window_end_ms)`. Tasks that merely ended without
//! verification proof are reported as [`CandidateOutcomeState::Unknown`] and
//! never counted as verified; failed, unknown, and cancelled candidates stay in
//! the explicit denominator (`total_candidates`). Partial cost/token data, mixed
//! billing units, missing lead-time timestamps, unlinked proof, invalid
//! timestamps, and unknown outcomes are surfaced explicitly in
//! `partial_cost_data`, `unknown_cost_candidates`, and `partial_data_reasons`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

/// Classification of a single candidate's outcome within the reporting window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateOutcomeState {
    /// Completed with explicit passing verification evidence.
    Verified,
    /// Failed verification, failed checks, broken post-merge watch, or stopped due to failure.
    Failed,
    /// Ended or still open without verified or failed proof (never counted as verified).
    Unknown,
    /// Explicitly cancelled before completion.
    Cancelled,
}

/// Normalized per-candidate input consumed by [`aggregate_outcome_digest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateOutcomeInput {
    pub candidate_id: String,
    pub started_at_ms: Option<i64>,
    pub completed_at_ms: i64,
    pub outcome_state: CandidateOutcomeState,
    pub proof_ref: Option<String>,
    pub reverted: bool,
    pub intervention_count: u64,
    pub intervention_ms: u64,
    #[serde(default)]
    pub intervention_reasons: BTreeMap<String, u64>,
    pub cost_micros: Option<u64>,
    #[serde(default)]
    pub billing_unit: Option<String>,
    #[serde(default)]
    pub tokens_total: Option<u64>,
    #[serde(default)]
    pub has_unverified_caveats: bool,
    #[serde(default)]
    pub timestamp_invalid: bool,
}

/// Per-candidate evidence record linking digest counts back to durable proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateOutcomeEvidence {
    pub candidate_id: String,
    pub outcome_state: CandidateOutcomeState,
    pub proof_ref: Option<String>,
    pub reverted: bool,
    pub intervention_ms: u64,
    pub cost_micros: Option<u64>,
    pub tokens_total: Option<u64>,
}

/// Deterministic digest reconciling verified outcomes, reversals, lead time,
/// human intervention, and usage/cost to the exact same candidate set and window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeDigestReport {
    pub project_id: String,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub total_candidates: u64,
    pub verified_count: u64,
    pub failed_count: u64,
    pub unknown_count: u64,
    pub cancelled_count: u64,
    pub reversals_count: u64,
    pub verified_reversals_count: u64,
    pub median_lead_time_ms: Option<u64>,
    pub p95_lead_time_ms: Option<u64>,
    pub total_intervention_count: u64,
    pub total_intervention_ms: u64,
    pub intervention_rate_bps: Option<u32>,
    pub intervention_reasons: BTreeMap<String, u64>,
    /// Populated only when all known-cost candidates share a single billing unit.
    pub known_cost_micros: Option<u64>,
    /// Per-engine / billing-unit cost totals; never summed across different units.
    pub cost_micros_by_unit: BTreeMap<String, u64>,
    pub known_cost_candidates: u64,
    pub unknown_cost_candidates: u64,
    pub partial_cost_data: bool,
    /// Populated only when `verified_count > 0`, `!partial_cost_data`, and single billing unit.
    pub cost_per_verified_micros: Option<u64>,
    pub known_tokens_total: u64,
    pub known_token_candidates: u64,
    pub unknown_token_candidates: u64,
    /// Populated only when `verified_count > 0` and all in-window candidates have token usage.
    pub tokens_per_verified: Option<u64>,
    pub partial_data_reasons: Vec<String>,
    pub evidence_links: Vec<CandidateOutcomeEvidence>,
}

/// Aggregates candidate outcomes strictly within `[window_start_ms, window_end_ms)`.
///
/// Pure and deterministic: takes no clock, store, or environment input.
/// Rejects inverted windows (`window_end_ms < window_start_ms`) and duplicate
/// `candidate_id` entries.
pub fn aggregate_outcome_digest(
    project_id: impl Into<String>,
    window_start_ms: i64,
    window_end_ms: i64,
    candidates: &[CandidateOutcomeInput],
) -> Result<OutcomeDigestReport> {
    if window_end_ms < window_start_ms {
        return Err(CoreError::Invalid(
            "window_end_ms must be greater than or equal to window_start_ms".into(),
        ));
    }

    let mut seen_ids = BTreeSet::new();
    for candidate in candidates {
        if !seen_ids.insert(candidate.candidate_id.as_str()) {
            return Err(CoreError::Invalid(format!(
                "duplicate candidate_id in outcome digest: {}",
                candidate.candidate_id
            )));
        }
    }

    let mut in_window: Vec<&CandidateOutcomeInput> = candidates
        .iter()
        .filter(|c| c.completed_at_ms >= window_start_ms && c.completed_at_ms < window_end_ms)
        .collect();
    in_window.sort_by(|a, b| {
        a.completed_at_ms
            .cmp(&b.completed_at_ms)
            .then_with(|| a.candidate_id.cmp(&b.candidate_id))
    });

    let mut verified_count = 0u64;
    let mut failed_count = 0u64;
    let mut unknown_count = 0u64;
    let mut cancelled_count = 0u64;
    let mut reversals_count = 0u64;
    let mut verified_reversals_count = 0u64;
    let mut verified_lead_times_ms: Vec<u64> = Vec::new();
    let mut missing_lead_time_verified = 0u64;
    let mut unlinked_proof_verified = 0u64;
    let mut unverified_caveats_verified = 0u64;
    let mut invalid_timestamp_candidates = 0u64;
    let mut total_intervention_count = 0u64;
    let mut total_intervention_ms = 0u64;
    let mut intervened_candidates = 0u64;
    let mut intervention_reasons: BTreeMap<String, u64> = BTreeMap::new();
    let mut cost_micros_by_unit: BTreeMap<String, u64> = BTreeMap::new();
    let mut known_cost_candidates = 0u64;
    let mut unknown_cost_candidates = 0u64;
    let mut known_tokens_total = 0u64;
    let mut known_token_candidates = 0u64;
    let mut unknown_token_candidates = 0u64;
    let mut evidence_links = Vec::with_capacity(in_window.len());

    for candidate in &in_window {
        if candidate.reverted {
            reversals_count += 1;
        }
        if candidate.timestamp_invalid {
            invalid_timestamp_candidates += 1;
        }

        match candidate.outcome_state {
            CandidateOutcomeState::Verified => {
                verified_count += 1;
                if candidate.reverted {
                    verified_reversals_count += 1;
                }
                match candidate.started_at_ms {
                    Some(start) if candidate.completed_at_ms >= start => {
                        let diff = i128::from(candidate.completed_at_ms) - i128::from(start);
                        let lead = u64::try_from(diff).unwrap_or(u64::MAX);
                        verified_lead_times_ms.push(lead);
                    }
                    _ => {
                        missing_lead_time_verified += 1;
                    }
                }
                if candidate
                    .proof_ref
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
                {
                    unlinked_proof_verified += 1;
                }
                if candidate.has_unverified_caveats {
                    unverified_caveats_verified += 1;
                }
            }
            CandidateOutcomeState::Failed => failed_count += 1,
            CandidateOutcomeState::Unknown => unknown_count += 1,
            CandidateOutcomeState::Cancelled => cancelled_count += 1,
        }

        total_intervention_count =
            total_intervention_count.saturating_add(candidate.intervention_count);
        total_intervention_ms = total_intervention_ms.saturating_add(candidate.intervention_ms);
        if candidate.intervention_count > 0 || candidate.intervention_ms > 0 {
            intervened_candidates += 1;
        }
        for (reason, count) in &candidate.intervention_reasons {
            if *count > 0 {
                let entry = intervention_reasons.entry(reason.clone()).or_insert(0);
                *entry = entry.saturating_add(*count);
            }
        }

        match candidate.cost_micros {
            Some(micros) => {
                let unit = candidate
                    .billing_unit
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("unspecified")
                    .to_owned();
                let entry = cost_micros_by_unit.entry(unit).or_insert(0);
                *entry = entry.saturating_add(micros);
                known_cost_candidates += 1;
            }
            None => {
                unknown_cost_candidates += 1;
            }
        }

        match candidate.tokens_total {
            Some(tokens) => {
                known_tokens_total = known_tokens_total.saturating_add(tokens);
                known_token_candidates += 1;
            }
            None => {
                unknown_token_candidates += 1;
            }
        }

        evidence_links.push(CandidateOutcomeEvidence {
            candidate_id: candidate.candidate_id.clone(),
            outcome_state: candidate.outcome_state,
            proof_ref: candidate.proof_ref.clone(),
            reverted: candidate.reverted,
            intervention_ms: candidate.intervention_ms,
            cost_micros: candidate.cost_micros,
            tokens_total: candidate.tokens_total,
        });
    }

    let total_candidates = verified_count + failed_count + unknown_count + cancelled_count;
    verified_lead_times_ms.sort_unstable();
    let median_lead_time_ms = median_u64(&verified_lead_times_ms);
    let p95_lead_time_ms = p95_u64(&verified_lead_times_ms);

    let intervention_rate_bps = if total_candidates == 0 {
        None
    } else {
        let bps = (u128::from(intervened_candidates) * 10_000) / u128::from(total_candidates);
        Some(u32::try_from(bps).unwrap_or(10_000))
    };

    let mixed_billing_units = cost_micros_by_unit.len() > 1;
    let known_cost_micros = if cost_micros_by_unit.len() == 1 {
        cost_micros_by_unit.values().next().copied()
    } else {
        None
    };
    let partial_cost_data = unknown_cost_candidates > 0 || mixed_billing_units;
    let cost_per_verified_micros = if verified_count > 0 && !partial_cost_data {
        known_cost_micros.map(|total| total / verified_count)
    } else {
        None
    };

    let tokens_per_verified =
        if verified_count > 0 && unknown_token_candidates == 0 && known_token_candidates > 0 {
            Some(known_tokens_total / verified_count)
        } else {
            None
        };

    let mut partial_data_reasons = Vec::new();
    if unknown_count > 0 {
        partial_data_reasons.push(format!(
            "unknown_outcomes: {unknown_count} of {total_candidates} candidate(s) ended without verified or failed outcome"
        ));
    }
    if unknown_cost_candidates > 0 {
        partial_data_reasons.push(format!(
            "missing_cost: {unknown_cost_candidates} of {total_candidates} candidate(s) missing cost_micros"
        ));
    }
    if mixed_billing_units {
        let units: Vec<&str> = cost_micros_by_unit.keys().map(String::as_str).collect();
        partial_data_reasons.push(format!(
            "mixed_billing_units: cost_micros spans {} engine units ({}); single total omitted",
            units.len(),
            units.join(", ")
        ));
    }
    if unknown_token_candidates > 0 {
        partial_data_reasons.push(format!(
            "missing_tokens: {unknown_token_candidates} of {total_candidates} candidate(s) missing token usage"
        ));
    }
    if missing_lead_time_verified > 0 {
        partial_data_reasons.push(format!(
            "missing_lead_time: {missing_lead_time_verified} verified candidate(s) missing valid start/completion timestamps"
        ));
    }
    if unlinked_proof_verified > 0 {
        partial_data_reasons.push(format!(
            "unlinked_proof: {unlinked_proof_verified} verified candidate(s) missing proof_ref"
        ));
    }
    if unverified_caveats_verified > 0 {
        partial_data_reasons.push(format!(
            "unverified_scope: {unverified_caveats_verified} verified candidate(s) carry not_verified caveats"
        ));
    }
    if invalid_timestamp_candidates > 0 {
        partial_data_reasons.push(format!(
            "invalid_timestamps: {invalid_timestamp_candidates} candidate(s) had unparseable timestamps"
        ));
    }

    Ok(OutcomeDigestReport {
        project_id: project_id.into(),
        window_start_ms,
        window_end_ms,
        total_candidates,
        verified_count,
        failed_count,
        unknown_count,
        cancelled_count,
        reversals_count,
        verified_reversals_count,
        median_lead_time_ms,
        p95_lead_time_ms,
        total_intervention_count,
        total_intervention_ms,
        intervention_rate_bps,
        intervention_reasons,
        known_cost_micros,
        cost_micros_by_unit,
        known_cost_candidates,
        unknown_cost_candidates,
        partial_cost_data,
        cost_per_verified_micros,
        known_tokens_total,
        known_token_candidates,
        unknown_token_candidates,
        tokens_per_verified,
        partial_data_reasons,
        evidence_links,
    })
}

fn median_u64(sorted: &[u64]) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        let a = sorted[mid - 1];
        let b = sorted[mid];
        Some(a / 2 + b / 2 + (a % 2 + b % 2) / 2)
    } else {
        Some(sorted[mid])
    }
}

fn p95_u64(sorted: &[u64]) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = sorted.len().saturating_mul(95).div_ceil(100).max(1) - 1;
    Some(sorted[rank.min(sorted.len() - 1)])
}
