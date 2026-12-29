use orbyn_contracts::{
    CrewDecisionScopeInput, DecisionScopeKind, DecisionSourceKind, RecordDecisionRequest,
    RegisterFeatureHealthRequest,
};
use orbyn_crew::intent_debugger::{
    ConstraintValue, ConsumerObligation, DecisionArm, DecisionPremise, EpistemicKind,
    ObligationStatus, PremiseStatus, RemovalAssessment, WorkloadMode, WorkloadObservation,
};

use super::InvestigateDecisionInput;
use super::phase1b_tests::open_core;
use crate::crew::fixtures;
use crate::error::CoreError;
use crate::testing::TempDir;

fn cache_decision_req(source_ref: Option<&str>) -> RecordDecisionRequest {
    RecordDecisionRequest {
        domain: "caching".into(),
        setting_key: Some("read_cache_ttl".into()),
        title: "Cache reads while upstream limit is 100 req/min".into(),
        rule_summary: "Cache upstream reads locally under 100 req/min ceiling".into(),
        choice_kind: "cache".into(),
        rationale: Some("Upstream API originally enforced 100 req/min ceiling".into()),
        assumptions: Some(vec!["Upstream rate limit stays 100 req/min".into()]),
        invalidation_conditions: Some(vec!["Upstream limit raised >= 1000 req/min".into()]),
        source_kind: Some(DecisionSourceKind::PersonDirect),
        source_ref_id: source_ref.map(str::to_owned),
        origin_revision: Some("rev-1".into()),
        scopes: Some(vec![CrewDecisionScopeInput {
            scope_kind: DecisionScopeKind::RepoPath,
            scope_value: "src/cache/client.rs".into(),
        }]),
    }
}

fn rate_limit(value: u64) -> ConstraintValue {
    ConstraintValue::Limit("rate_limit".into(), value, "req/min".into(), true)
}

fn obs(id: &str, row: (&str, &str, WorkloadMode, DecisionArm, bool)) -> WorkloadObservation {
    WorkloadObservation {
        decision_id: id.into(),
        revision: "rev-1".into(),
        consumer_id: row.0.into(),
        check_id: row.1.into(),
        mode: row.2,
        arm: row.3,
        passed: row.4,
        detail: "measured workload run".into(),
    }
}

#[test]
fn investigates_live_decision_with_bound_watchers_and_never_mutates() {
    use DecisionArm::{WithDecision as With, WithoutDecision as Without};
    use WorkloadMode::{
        DisconnectedOffline as Offline, OriginalConstraint as Orig, RelaxedConstraint as Relaxed,
    };

    let dir = TempDir::new();
    let core = open_core(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "IntentCore", false);
    core.store.trust_project(&project.id, "test").unwrap();
    let dec = core
        .crew_record_decision(&project.id, cache_decision_req(Some("ADR-042")))
        .unwrap();

    for (key, title, chk, uri) in [
        ("consumer-a", "Online API reader", "chk-online", "ci://a"),
        ("consumer-b", "Offline sync reader", "chk-offline", "ci://b"),
    ] {
        core.register_feature_health(
            &project.id,
            RegisterFeatureHealthRequest {
                feature_key: key.into(),
                title: title.into(),
                bound_decision_ids: vec![dec.id.clone()],
                bound_check_ids: vec![chk.into()],
                bound_paths: vec!["src/cache/client.rs".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some(uri.into()),
            },
        )
        .unwrap();
    }

    let before_decisions = core.crew_decisions_project(&project.id).unwrap();
    let before_health = core.crew_maintenance_state(&project.id).unwrap();
    let observations = [
        ("consumer-a", "chk-online", Orig, With, true),
        ("consumer-a", "chk-online", Relaxed, Without, true),
        ("consumer-b", "chk-offline", Offline, With, true),
        ("consumer-b", "chk-offline", Offline, Without, false),
        ("consumer-c", "chk-undocumented", Relaxed, Without, true),
    ]
    .into_iter()
    .map(|row| obs(&dec.id, row))
    .collect();
    let input = InvestigateDecisionInput {
        revision: None,
        premises: vec![DecisionPremise {
            id: "rate-limit".into(),
            description: "Upstream API ceiling".into(),
            original_constraint: rate_limit(100),
            observed_constraint: Some(rate_limit(1000)),
            citation: None,
        }],
        extra_consumers: vec![ConsumerObligation {
            consumer_id: "consumer-c".into(),
            requirement: "Undocumented batch reader".into(),
            documented: false,
            citation: None,
            check_id: Some("chk-undocumented".into()),
        }],
        observations,
    };
    let report = core
        .investigate_crew_decision(&project.id, &dec.id, input)
        .unwrap();

    use EpistemicKind::{DocumentedFact as Doc, MeasuredObservation as Meas, Unknown as Unk};
    use ObligationStatus::{Blocking, Satisfied, UnknownUnverified};

    assert!(report.human_amendment_required);
    assert_eq!(report.rationale_epistemic, Doc);
    assert_eq!(
        report.removal_assessment,
        RemovalAssessment::BlockedByObligations
    );
    assert_eq!(report.premise_findings[0].status, PremiseStatus::Obsolete);
    assert_eq!(report.premise_findings[0].epistemic, Meas);

    let ob = |id: &str| {
        report
            .obligation_findings
            .iter()
            .find(|o| o.consumer_id == id)
            .unwrap()
    };
    let (ob_a, ob_b, ob_c) = (ob("consumer-a"), ob("consumer-b"), ob("consumer-c"));
    assert_eq!(
        (ob_a.status, ob_a.check_id.as_deref()),
        (Satisfied, Some("chk-online"))
    );
    assert_eq!(ob_a.citation.as_ref().unwrap().revision, "rev-1");
    assert_eq!(
        (ob_b.status, ob_b.check_id.as_deref()),
        (Blocking, Some("chk-offline"))
    );
    assert_eq!(ob_b.failing_modes, vec![Offline]);
    assert_eq!((ob_c.status, ob_c.epistemic), (UnknownUnverified, Unk));
    assert_eq!(
        before_decisions,
        core.crew_decisions_project(&project.id).unwrap()
    );
    assert_eq!(
        before_health,
        core.crew_maintenance_state(&project.id).unwrap()
    );
}

#[test]
fn missing_source_ref_forces_unknown_rationale_and_rejects_missing_or_untrusted() {
    let dir = TempDir::new();
    let core = open_core(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "NoCit", false);
    let untrusted = fixtures::project(
        &core,
        &dir.path().join("u").to_string_lossy(),
        "Untrusted",
        false,
    );
    core.store.trust_project(&project.id, "test").unwrap();

    let dec = core
        .crew_record_decision(&project.id, cache_decision_req(None))
        .unwrap();
    let input = InvestigateDecisionInput::default;
    let report = core
        .investigate_crew_decision(&project.id, &dec.id, input())
        .unwrap();
    assert!(report.human_amendment_required);
    assert_eq!(report.rationale_epistemic, EpistemicKind::Unknown);
    assert_eq!(report.rationale_summary, "missing");
    assert!(matches!(
        core.investigate_crew_decision(&project.id, "missing-id", input()),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        core.investigate_crew_decision(&untrusted.id, &dec.id, input()),
        Err(CoreError::FolderUntrusted)
    ));
}
