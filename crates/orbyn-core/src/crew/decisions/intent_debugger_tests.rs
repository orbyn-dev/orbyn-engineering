use orbyn_contracts::{
    CrewDecisionScopeInput, DecisionScopeKind, DecisionSourceKind, IntentConstraintValue,
    IntentDebugConsumerInput, IntentDebugObservationInput, IntentDebugPremiseInput,
    IntentDebugRequest, IntentDecisionArm, IntentEpistemicStatus, IntentObligationStatus,
    IntentPremiseStatus, IntentRemovalAssessment, IntentWorkloadMode, RecordDecisionRequest,
    RegisterFeatureHealthRequest, SupersedeDecisionRequest,
};
use orbyn_crew::intent_debugger::{
    ConstraintValue, ConsumerObligation, DecisionArm, DecisionPremise, EpistemicKind,
    ObligationStatus, PremiseStatus, RemovalAssessment, WorkloadMode, WorkloadObservation,
};

use super::intent_trigger::MAX_TRIGGER_REQUESTS;
use super::{InvestigateDecisionInput, match_intent_debug_trigger, phase1b_tests::open_core};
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

#[test]
fn crew_decision_intent_debug_handles_relaxed_offline_unknown_and_missing_citation() {
    let dir = TempDir::new();
    let core = open_core(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "WireIntent", false);
    core.store.trust_project(&project.id, "test").unwrap();

    let cited = core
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
                bound_decision_ids: vec![cited.id.clone()],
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
    let req = IntentDebugRequest {
        decision_id: Some(cited.id.clone()),
        target_revision: None,
        premises: vec![IntentDebugPremiseInput {
            id: "rate-limit".into(),
            description: "Upstream API ceiling".into(),
            original_constraint: IntentConstraintValue::Limit {
                metric: "rate_limit".into(),
                value: 100,
                unit: "req/min".into(),
                upper_bound: true,
            },
            observed_constraint: Some(IntentConstraintValue::Limit {
                metric: "rate_limit".into(),
                value: 1000,
                unit: "req/min".into(),
                upper_bound: true,
            }),
            citation: None,
        }],
        consumer_obligations: vec![IntentDebugConsumerInput {
            consumer_id: "consumer-c".into(),
            requirement: "Undocumented batch reader".into(),
            documented: false,
            citation: None,
            check_id: Some("chk-undocumented".into()),
        }],
        observations: vec![
            IntentDebugObservationInput {
                consumer_id: "consumer-a".into(),
                check_id: "chk-online".into(),
                mode: IntentWorkloadMode::RelaxedConstraint,
                arm: IntentDecisionArm::WithoutDecision,
                passed: true,
                detail: "online workload passes at 1000 req/min".into(),
            },
            IntentDebugObservationInput {
                consumer_id: "consumer-b".into(),
                check_id: "chk-offline".into(),
                mode: IntentWorkloadMode::DisconnectedOffline,
                arm: IntentDecisionArm::WithoutDecision,
                passed: false,
                detail: "offline workload requires local cache".into(),
            },
            IntentDebugObservationInput {
                consumer_id: "consumer-c".into(),
                check_id: "chk-undocumented".into(),
                mode: IntentWorkloadMode::RelaxedConstraint,
                arm: IntentDecisionArm::WithoutDecision,
                passed: true,
                detail: "undocumented consumer observed".into(),
            },
        ],
    };

    let report = core
        .crew_decision_intent_debug(&project.id, &cited.id, req)
        .unwrap();
    assert!(report.human_amendment_required);
    assert_eq!(
        report.rationale_status,
        IntentEpistemicStatus::DocumentedFact
    );
    assert_eq!(
        report.removal_assessment,
        IntentRemovalAssessment::BlockedByObligations
    );
    assert_eq!(report.premise_verdicts.len(), 1);
    assert_eq!(
        report.premise_verdicts[0].status,
        IntentPremiseStatus::Obsolete
    );
    assert_eq!(
        report.remaining_obligations.len(),
        1,
        "only blocking offline obligation remains: {:?}",
        report.remaining_obligations
    );
    assert_eq!(report.remaining_obligations[0].consumer_id, "consumer-b");
    assert_eq!(
        report.remaining_obligations[0].status,
        IntentObligationStatus::Blocking
    );
    assert_eq!(report.unknown_consumers.len(), 1);
    assert_eq!(report.unknown_consumers[0].consumer_id, "consumer-c");
    assert_eq!(
        report.unknown_consumers[0].epistemic,
        IntentEpistemicStatus::Unknown
    );
    assert!(!report.provenance_citations.is_empty());
    assert_eq!(
        before_decisions,
        core.crew_decisions_project(&project.id).unwrap()
    );

    // Mismatched body decisionId is rejected on a trusted, existing decision...
    let bad_req = IntentDebugRequest {
        decision_id: Some("other-decision".into()),
        ..Default::default()
    };
    assert!(matches!(
        core.crew_decision_intent_debug(&project.id, &cited.id, bad_req.clone()),
        Err(CoreError::Invalid(_))
    ));
    // ...but untrusted projects fail at the access gate first without leaking 400.
    let untrusted = fixtures::project(
        &core,
        &dir.path().join("untrusted").to_string_lossy(),
        "UntrustedWire",
        false,
    );
    assert!(matches!(
        core.crew_decision_intent_debug(&untrusted.id, &cited.id, bad_req),
        Err(CoreError::FolderUntrusted)
    ));

    // Missing citation and blank rationale force Unknown rationale_status and zero mutation.
    let mut uncited_req = cache_decision_req(None);
    uncited_req.setting_key = Some("uncited_key".into());
    uncited_req.rationale = Some("   ".into());
    let uncited = core.crew_record_decision(&project.id, uncited_req).unwrap();
    let uncited_report = core
        .crew_decision_intent_debug(&project.id, &uncited.id, IntentDebugRequest::default())
        .unwrap();
    assert!(uncited_report.human_amendment_required);
    assert_eq!(
        uncited_report.rationale_status,
        IntentEpistemicStatus::Unknown
    );
    assert_eq!(uncited_report.rationale_summary, "missing");
}

#[test]
fn match_intent_debug_trigger_detects_manifests_contracts_docs_and_linked_paths() {
    let dir = TempDir::new();
    let core = open_core(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Trigger", false);
    core.store.trust_project(&project.id, "test").unwrap();

    let cache_dec = core
        .crew_record_decision(&project.id, cache_decision_req(Some("docs/adr-042.md")))
        .unwrap();
    let mut ui_req = cache_decision_req(Some("ADR-099"));
    ui_req.setting_key = Some("ui_theme".into());
    ui_req.title = "Keep compact UI density".into();
    ui_req.scopes = Some(vec![CrewDecisionScopeInput {
        scope_kind: DecisionScopeKind::RepoPath,
        scope_value: "web/src/styles/app.css".into(),
    }]);
    let ui_dec = core.crew_record_decision(&project.id, ui_req).unwrap();

    // Unrelated file change matches nothing.
    assert!(
        match_intent_debug_trigger(
            &["src/unrelated/helper.rs".into()],
            &[cache_dec.clone(), ui_dec.clone()]
        )
        .is_empty()
    );

    // Source ref matching enforces path segment boundaries (never substring suffix collisions).
    let mut short_ref_req = cache_decision_req(Some("a.rs"));
    short_ref_req.setting_key = Some("short_ref".into());
    short_ref_req.scopes = None;
    let short_ref_dec = core
        .crew_record_decision(&project.id, short_ref_req)
        .unwrap();
    assert!(
        match_intent_debug_trigger(
            &["src/schema.rs".into()],
            std::slice::from_ref(&short_ref_dec)
        )
        .is_empty()
    );
    let mut nested_ref_req = cache_decision_req(Some("specs/adr-042.md"));
    nested_ref_req.setting_key = Some("nested_ref".into());
    nested_ref_req.scopes = None;
    let nested_ref_dec = core
        .crew_record_decision(&project.id, nested_ref_req)
        .unwrap();
    assert!(
        match_intent_debug_trigger(
            &["archive-specs/adr-042.md".into()],
            std::slice::from_ref(&nested_ref_dec)
        )
        .is_empty()
    );
    let nested_hit = match_intent_debug_trigger(
        &["sub/specs/adr-042.md".into()],
        std::slice::from_ref(&nested_ref_dec),
    );
    assert_eq!(nested_hit.len(), 1);
    assert_eq!(nested_hit[0].trigger_reasons, vec!["decision_source_ref"]);

    // Decision-linked path matches only the linked decision.
    let linked = match_intent_debug_trigger(
        &["src/cache/client.rs".into()],
        &[cache_dec.clone(), ui_dec.clone()],
    );
    assert_eq!(linked.len(), 1);
    assert_eq!(linked[0].decision_id, cache_dec.id);
    assert!(linked[0].read_only);
    assert_eq!(
        linked[0].request.decision_id.as_deref(),
        Some(cache_dec.id.as_str())
    );

    // Manifest / contract / docs changes trigger bounded read-only reevaluation requests.
    for trigger_path in [
        "Cargo.toml",
        "web/package.json",
        "crates/orbyn-contracts/src/crew/reviews/crew_intent_debug.rs",
        "docs/adr-042.md",
    ] {
        let hits = match_intent_debug_trigger(
            &[trigger_path.into(), "src/unrelated/noise.rs".into()],
            &[cache_dec.clone(), ui_dec.clone()],
        );
        assert_eq!(hits.len(), 2, "{trigger_path}");
        for hit in &hits {
            assert!(hit.read_only);
            assert_eq!(hit.matched_paths, vec![trigger_path.to_owned()]);
        }
    }

    // Superseded and deleted decisions are skipped, and output is bounded by MAX_TRIGGER_REQUESTS.
    let superseded = core
        .crew_supersede_decision(
            &project.id,
            &ui_dec.id,
            SupersedeDecisionRequest {
                rule_summary: "New UI policy".into(),
                choice_kind: "policy".into(),
                rationale: None,
                assumptions: None,
                invalidation_conditions: None,
                source_kind: None,
                source_ref_id: None,
                origin_revision: Some("rev-2".into()),
                scopes: None,
            },
        )
        .unwrap();
    let mut deleted = cache_dec.clone();
    deleted.deleted_at = Some("2026-12-29T00:00:00Z".into());
    assert!(match_intent_debug_trigger(&["Cargo.toml".into()], &[deleted]).is_empty());

    let mut superseded_only = superseded;
    if let Some(v) = superseded_only.current_version.as_mut() {
        v.lifecycle_state = orbyn_contracts::DecisionLifecycleState::Superseded;
    }
    assert!(match_intent_debug_trigger(&["Cargo.toml".into()], &[superseded_only]).is_empty());

    let many: Vec<_> = (0..(MAX_TRIGGER_REQUESTS + 5))
        .map(|i| {
            let mut d = cache_dec.clone();
            d.id = format!("dec-{i}");
            d
        })
        .collect();
    let bounded = match_intent_debug_trigger(&["Cargo.toml".into()], &many);
    assert_eq!(bounded.len(), MAX_TRIGGER_REQUESTS);
}
