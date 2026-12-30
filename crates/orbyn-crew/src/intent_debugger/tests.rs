use super::*;
use DecisionArm::{WithDecision as W, WithoutDecision as Wo};
use EpistemicKind::{DocumentedFact, MeasuredObservation, Unknown};
use WorkloadMode::{
    DisconnectedOffline as Off, OriginalConstraint as Orig, RelaxedConstraint as Rel,
};
use {
    ObligationStatus::*,
    PremiseStatus::{Holds, Obsolete},
    RemovalAssessment::*,
};

fn cit(r: &str, ex: &str) -> SourceCitation {
    SourceCitation {
        revision: "rev-1".into(),
        reference: r.into(),
        excerpt: ex.into(),
    }
}

fn obs(cid: &str, m: WorkloadMode, a: DecisionArm, p: bool) -> WorkloadObservation {
    WorkloadObservation {
        decision_id: "ADR-042".into(),
        revision: "rev-1".into(),
        consumer_id: cid.into(),
        check_id: format!("chk-{cid}"),
        mode: m,
        arm: a,
        passed: p,
        detail: "m".into(),
    }
}

fn lim(v: u64) -> ConstraintValue {
    ConstraintValue::Limit("rate_limit".into(), v, "req/min".into(), true)
}

fn c(id: &str, r: Option<&str>) -> ConsumerObligation {
    ConsumerObligation {
        consumer_id: id.into(),
        requirement: format!("req-{id}"),
        documented: r.is_some(),
        citation: r.map(|x| cit(x, &format!("spec-{id}"))),
        check_id: r.map(|_| format!("chk-{id}")),
    }
}

fn pilot_record() -> DecisionRecord {
    let adr = cit("ADR-042", "Cache reads while limit is 100 req/min");
    DecisionRecord {
        decision_id: "ADR-042".into(),
        revision: "rev-1".into(),
        rationale: "Mitigate 100 req/min limit".into(),
        source_citation: Some(adr.clone()),
        premises: vec![DecisionPremise {
            id: "rate-limit".into(),
            description: "100 req/min ceiling".into(),
            original_constraint: lim(100),
            observed_constraint: Some(lim(1000)),
            citation: Some(adr),
        }],
        consumers: vec![c("a", Some("SA")), c("b", Some("SB")), c("c", None)],
    }
}

#[test]
fn pilot_6021_obsolete_premise_blocking_offline_and_unknown_consumer() {
    let list = [
        obs("a", Rel, Wo, true),
        obs("b", Off, W, true),
        obs("b", Off, Wo, false),
    ];
    let r = investigate_decision(&pilot_record(), &list).expect("pilot");
    let m = MeasuredObservation;
    assert!(r.human_amendment_required && r.rationale_epistemic == DocumentedFact);
    assert_eq!(r.removal_assessment, BlockedByObligations);
    let p = &r.premise_findings[0];
    assert_eq!((p.status, p.epistemic), (Obsolete, m));
    let f = &r.obligation_findings;
    assert_eq!((f[0].status, f[0].epistemic), (Satisfied, m));
    assert_eq!((f[1].status, f[1].epistemic), (Blocking, m));
    assert_eq!(f[1].failing_modes, vec![Off]);
    assert_eq!((f[2].status, f[2].epistemic), (UnknownUnverified, Unknown));
    assert_eq!(r.traced_observations.len(), 3);
    let ok = |t: &ObservationTrace| (t.epistemic, &*t.observation.decision_id) == (m, "ADR-042");
    assert!(r.traced_observations.iter().all(ok));
}

#[test]
fn edge_cases_review_candidate_controls_and_roundtrip() {
    let run = |r: &DecisionRecord, o: &[WorkloadObservation]| investigate_decision(r, o).unwrap();
    let ok_a = [obs("a", Orig, Wo, true)];
    let mut rec = pilot_record();
    rec.consumers.truncate(1);
    let cand = run(&rec, &ok_a);
    assert_eq!(cand.removal_assessment, CandidateForHumanReview);
    let j = serde_json::to_string(&cand).unwrap();
    assert_eq!(cand, serde_json::from_str(&j).unwrap());
    rec.rationale = "   ".into();
    assert_eq!(run(&rec, &ok_a).rationale_epistemic, Unknown);
    rec.rationale = "ok".into();
    rec.source_citation = None;
    rec.premises[0].citation = None;
    let r = run(&rec, &[]);
    assert!(r.rationale_epistemic == Unknown && r.verdict.contains("unknown"));
    rec = pilot_record();
    rec.premises[0].observed_constraint = Some(lim(50));
    rec.consumers.clear();
    assert_eq!(run(&rec, &[]).premise_findings[0].status, Holds);
    rec.premises[0].observed_constraint = Some(lim(1000));
    assert_eq!(run(&rec, &[]).removal_assessment, UncertainMissingEvidence);
    let mix = [obs("x", Orig, Wo, true), obs("y", Off, Wo, false)];
    let mf = &run(&rec, &mix).obligation_findings;
    assert!(mf[0].status == UnknownUnverified && mf[0].epistemic == Unknown);
    assert_eq!(mf[1].status, Blocking);
    let secret = format!("sk_test_{}", "a1b2c3d4e5f6g7h8i9j0k1l2");
    assert!(cit("ADR-042", &secret).validate().is_err());
    rec.rationale = "\n  ".into();
    assert!(investigate_decision(&rec, &[]).is_err());
    rec.rationale = secret;
    assert!(investigate_decision(&rec, &[]).is_err());
}
