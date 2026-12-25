//! Pure aggregator tests for the outcome, intervention, and cost digest (#4449).

use std::collections::BTreeMap;

use crate::crew::briefing::outcome_digest::{
    CandidateOutcomeEvidence, CandidateOutcomeInput, CandidateOutcomeState,
    aggregate_outcome_digest,
};
use crate::error::CoreError;

const BASE_MS: i64 = 1_760_000_000_000;
const WINDOW_START_MS: i64 = BASE_MS;
const WINDOW_END_MS: i64 = BASE_MS + 3_600_000;

fn make_candidate(
    id: &str,
    started_at_ms: Option<i64>,
    completed_at_ms: i64,
    outcome_state: CandidateOutcomeState,
) -> CandidateOutcomeInput {
    CandidateOutcomeInput {
        candidate_id: id.into(),
        started_at_ms,
        completed_at_ms,
        outcome_state,
        proof_ref: None,
        reverted: false,
        intervention_count: 0,
        intervention_ms: 0,
        intervention_reasons: BTreeMap::new(),
        cost_micros: None,
        billing_unit: None,
        tokens_total: None,
        has_unverified_caveats: false,
        timestamp_invalid: false,
    }
}

#[test]
fn mixed_fixture_reconciles_outcomes_lead_time_interventions_reversals_cost_and_proofs() {
    let mut before = make_candidate(
        "cand-before",
        Some(WINDOW_START_MS - 120_000),
        WINDOW_START_MS - 1,
        CandidateOutcomeState::Verified,
    );
    before.proof_ref = Some("merge:before".into());
    before.cost_micros = Some(9_999_999);
    before.billing_unit = Some("claude".into());

    let mut at_end = make_candidate(
        "cand-at-end",
        Some(WINDOW_END_MS - 60_000),
        WINDOW_END_MS,
        CandidateOutcomeState::Verified,
    );
    at_end.proof_ref = Some("merge:at-end".into());
    at_end.reverted = true;

    let mut v1 = make_candidate(
        "cand-v1",
        Some(WINDOW_START_MS + 100_000),
        WINDOW_START_MS + 200_000,
        CandidateOutcomeState::Verified,
    );
    v1.proof_ref = Some("merge:aaa111".into());
    v1.cost_micros = Some(400_000);
    v1.billing_unit = Some("claude".into());
    v1.tokens_total = Some(1_000);

    let mut v2 = make_candidate(
        "cand-v2-rev",
        Some(WINDOW_START_MS + 300_000),
        WINDOW_START_MS + 600_000,
        CandidateOutcomeState::Verified,
    );
    v2.proof_ref = Some("merge:bbb222".into());
    v2.reverted = true;
    v2.intervention_count = 1;
    v2.intervention_ms = 120_000;
    v2.intervention_reasons.insert("approved_once".into(), 1);
    v2.cost_micros = Some(500_000);
    v2.billing_unit = Some("claude".into());
    v2.tokens_total = Some(2_000);

    let mut v3 = make_candidate(
        "cand-v3-nocost",
        Some(WINDOW_START_MS + 100_000),
        WINDOW_START_MS + 1_000_000,
        CandidateOutcomeState::Verified,
    );
    v3.proof_ref = Some("result:ccc333".into());
    v3.tokens_total = Some(3_000);

    let mut failed = make_candidate(
        "cand-fail",
        Some(WINDOW_START_MS + 50_000),
        WINDOW_START_MS + 1_200_000,
        CandidateOutcomeState::Failed,
    );
    failed.proof_ref = Some("result:ddd444".into());
    failed.reverted = true;
    failed.intervention_count = 2;
    failed.intervention_ms = 180_000;
    failed.intervention_reasons.insert("tripwire".into(), 2);
    failed.cost_micros = Some(200_000);
    failed.billing_unit = Some("claude".into());
    failed.tokens_total = Some(1_500);

    let mut unknown = make_candidate(
        "cand-unknown",
        Some(WINDOW_START_MS + 10_000),
        WINDOW_START_MS + 1_500_000,
        CandidateOutcomeState::Unknown,
    );
    unknown.intervention_count = 1;
    unknown.intervention_ms = 60_000;
    unknown.intervention_reasons.insert("person".into(), 1);

    let mut cancelled = make_candidate(
        "cand-cancel",
        Some(WINDOW_START_MS + 20_000),
        WINDOW_START_MS + 1_800_000,
        CandidateOutcomeState::Cancelled,
    );
    cancelled.cost_micros = Some(100_000);
    cancelled.billing_unit = Some("claude".into());
    cancelled.tokens_total = Some(500);

    let candidates = vec![before, at_end, v1, v2, v3, failed, unknown, cancelled];
    let report =
        aggregate_outcome_digest("proj-1", WINDOW_START_MS, WINDOW_END_MS, &candidates).unwrap();

    assert_eq!(report.total_candidates, 6);
    assert_eq!(report.verified_count, 3);
    assert_eq!(report.failed_count, 1);
    assert_eq!(report.unknown_count, 1);
    assert_eq!(report.cancelled_count, 1);
    // Reversals count reconciles with evidence_links (includes reverted Failed candidate).
    assert_eq!(report.reversals_count, 2);
    assert_eq!(report.verified_reversals_count, 1);

    // Lead times strictly from the 3 verified candidates: [100_000, 300_000, 900_000].
    assert_eq!(report.median_lead_time_ms, Some(300_000));
    assert_eq!(report.p95_lead_time_ms, Some(900_000));

    // Interventions: 3 of 6 intervened -> 5000 bps; reasons broken down cleanly.
    assert_eq!(report.total_intervention_count, 4);
    assert_eq!(report.total_intervention_ms, 360_000);
    assert_eq!(report.intervention_rate_bps, Some(5_000));
    assert_eq!(report.intervention_reasons.get("approved_once"), Some(&1));
    assert_eq!(report.intervention_reasons.get("tripwire"), Some(&2));
    assert_eq!(report.intervention_reasons.get("person"), Some(&1));

    // Partial cost data -> cost_per_verified_micros is None (never disguised as complete).
    assert_eq!(report.known_cost_micros, Some(1_200_000));
    assert_eq!(report.cost_micros_by_unit.get("claude"), Some(&1_200_000));
    assert_eq!(report.known_cost_candidates, 4);
    assert_eq!(report.unknown_cost_candidates, 2);
    assert!(report.partial_cost_data);
    assert_eq!(report.cost_per_verified_micros, None);

    // Token usage: 5 known, 1 missing -> tokens_per_verified is None.
    assert_eq!(report.known_tokens_total, 8_000);
    assert_eq!(report.known_token_candidates, 5);
    assert_eq!(report.unknown_token_candidates, 1);
    assert_eq!(report.tokens_per_verified, None);

    assert!(
        report
            .partial_data_reasons
            .iter()
            .any(|r| r.starts_with("unknown_outcomes:"))
    );
    assert!(
        report
            .partial_data_reasons
            .iter()
            .any(|r| r.starts_with("missing_cost:"))
    );
    assert!(
        report
            .partial_data_reasons
            .iter()
            .any(|r| r.starts_with("missing_tokens:"))
    );

    assert_eq!(report.evidence_links.len(), 6);
    assert_eq!(
        report.evidence_links[0],
        CandidateOutcomeEvidence {
            candidate_id: "cand-v1".into(),
            outcome_state: CandidateOutcomeState::Verified,
            proof_ref: Some("merge:aaa111".into()),
            reverted: false,
            intervention_ms: 0,
            cost_micros: Some(400_000),
            tokens_total: Some(1_000),
        }
    );
}

#[test]
fn complete_single_unit_computes_per_verified_and_mixed_units_never_sum() {
    let mut c1 = make_candidate(
        "c1",
        Some(WINDOW_START_MS),
        WINDOW_START_MS + 10_000,
        CandidateOutcomeState::Verified,
    );
    c1.proof_ref = Some("merge:111".into());
    c1.cost_micros = Some(300_000);
    c1.billing_unit = Some("claude".into());
    c1.tokens_total = Some(1_200);

    let mut c2 = make_candidate(
        "c2",
        Some(WINDOW_START_MS),
        WINDOW_START_MS + 20_000,
        CandidateOutcomeState::Verified,
    );
    c2.proof_ref = Some("merge:222".into());
    c2.cost_micros = Some(500_000);
    c2.billing_unit = Some("claude".into());
    c2.tokens_total = Some(2_800);

    let single = aggregate_outcome_digest(
        "proj-single",
        WINDOW_START_MS,
        WINDOW_END_MS,
        &[c1.clone(), c2.clone()],
    )
    .unwrap();
    assert!(!single.partial_cost_data);
    assert_eq!(single.known_cost_micros, Some(800_000));
    assert_eq!(single.cost_per_verified_micros, Some(400_000));
    assert_eq!(single.known_tokens_total, 4_000);
    assert_eq!(single.tokens_per_verified, Some(2_000));
    assert!(single.partial_data_reasons.is_empty());

    // Switching c2 to a different billing unit must NOT sum across units.
    c2.billing_unit = Some("codex".into());
    let mixed =
        aggregate_outcome_digest("proj-mixed", WINDOW_START_MS, WINDOW_END_MS, &[c1, c2]).unwrap();
    assert!(mixed.partial_cost_data);
    assert_eq!(mixed.known_cost_micros, None);
    assert_eq!(mixed.cost_per_verified_micros, None);
    assert_eq!(mixed.cost_micros_by_unit.get("claude"), Some(&300_000));
    assert_eq!(mixed.cost_micros_by_unit.get("codex"), Some(&500_000));
    assert!(
        mixed
            .partial_data_reasons
            .iter()
            .any(|r| r.starts_with("mixed_billing_units:"))
    );
}

#[test]
fn zero_denominator_duplicate_ids_inverted_window_and_i64_overflow_edges() {
    // Inverted window rejected.
    assert!(matches!(
        aggregate_outcome_digest("proj", WINDOW_END_MS, WINDOW_START_MS, &[]),
        Err(CoreError::Invalid(_))
    ));

    // Duplicate candidate_id rejected.
    let dup = vec![
        make_candidate(
            "same-id",
            None,
            WINDOW_START_MS + 1,
            CandidateOutcomeState::Unknown,
        ),
        make_candidate(
            "same-id",
            None,
            WINDOW_START_MS + 2,
            CandidateOutcomeState::Unknown,
        ),
    ];
    assert!(matches!(
        aggregate_outcome_digest("proj", WINDOW_START_MS, WINDOW_END_MS, &dup),
        Err(CoreError::Invalid(_))
    ));

    // Empty / out-of-window returns None rates without divide by zero.
    let old = vec![make_candidate(
        "old",
        Some(WINDOW_START_MS - 5_000),
        WINDOW_START_MS - 1,
        CandidateOutcomeState::Verified,
    )];
    let empty = aggregate_outcome_digest("proj", WINDOW_START_MS, WINDOW_END_MS, &old).unwrap();
    assert_eq!(empty.total_candidates, 0);
    assert_eq!(empty.median_lead_time_ms, None);
    assert_eq!(empty.p95_lead_time_ms, None);
    assert_eq!(empty.intervention_rate_bps, None);
    assert_eq!(empty.cost_per_verified_micros, None);
    assert_eq!(empty.tokens_per_verified, None);
    assert!(empty.partial_data_reasons.is_empty());

    // Extreme i64 timestamp span must not overflow i64 subtraction.
    let mut extreme = make_candidate(
        "extreme",
        Some(i64::MIN / 2),
        i64::MAX / 2,
        CandidateOutcomeState::Verified,
    );
    extreme.proof_ref = Some("merge:abc".into());
    extreme.timestamp_invalid = true;
    let wide = aggregate_outcome_digest("proj", i64::MIN / 2, i64::MAX, &[extreme]).unwrap();
    assert!(wide.median_lead_time_ms.is_some());
    assert!(
        wide.partial_data_reasons
            .iter()
            .any(|r| r.starts_with("invalid_timestamps:"))
    );
}
