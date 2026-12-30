use orbyn_contracts::{
    AlwaysOnObservationKind, AttachDecisionEvidenceRequest, CrewDecisionScopeInput,
    DecisionEvidenceCheckKind, DecisionEvidenceResult, DecisionScopeKind, DecisionSourceKind,
    IntentDebugObservationInput, IntentDebugRequest, IntentDecisionArm, IntentEpistemicStatus,
    IntentObligationStatus, IntentPremiseStatus, IntentWorkloadMode, RecordDecisionRequest,
    RecordObservationRequest, RegisterFeatureHealthRequest,
};

use super::super::phase1b_tests::open_core;
use crate::crew::fixtures;
use crate::testing::TempDir;

fn setup_git_project_repo(root: &std::path::Path) -> (String, String) {
    let repo = root.join("repo");
    fixtures::git(&repo, &["init", "-q"]);
    std::fs::create_dir_all(repo.join("src/cache")).unwrap();
    std::fs::create_dir_all(repo.join("docs")).unwrap();
    std::fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n[dependencies]\ntokio = { version = \"1.20.0\", features = [\"rt\"] }\n",
    )
    .unwrap();
    std::fs::write(
        repo.join("package.json"),
        r#"{"name":"demo-ui","dependencies":{"react":"^18.2.0"}}"#,
    )
    .unwrap();
    std::fs::write(repo.join("src/cache/client.rs"), "// v1\n").unwrap();
    std::fs::write(repo.join("docs/adr-042.md"), "# ADR-042\n").unwrap();
    fixtures::git(&repo, &["add", "."]);
    fixtures::git(&repo, &["commit", "-m", "init"]);
    let rev1 = fixtures::git(&repo, &["rev-parse", "HEAD"]);

    std::fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n[dependencies]\ntokio = { version = \"1.40.0\", features = [\"full\", \"rt\"] }\n",
    )
    .unwrap();
    std::fs::write(
        repo.join("package.json"),
        r#"{"name":"demo-ui","dependencies":{"react":"^19.0.0"}}"#,
    )
    .unwrap();
    std::fs::write(repo.join("src/cache/client.rs"), "// v2\n").unwrap();
    fixtures::git(&repo, &["add", "."]);
    fixtures::git(&repo, &["commit", "-m", "bump deps and client"]);
    let rev2 = fixtures::git(&repo, &["rev-parse", "HEAD"]);
    (rev1, rev2)
}

fn scope(kind: DecisionScopeKind, val: &str) -> CrewDecisionScopeInput {
    CrewDecisionScopeInput {
        scope_kind: kind,
        scope_value: val.into(),
    }
}

fn dec_req(
    key: &str,
    ref_id: Option<&str>,
    rev: &str,
    scopes: Vec<CrewDecisionScopeInput>,
) -> RecordDecisionRequest {
    RecordDecisionRequest {
        domain: "runtime".into(),
        setting_key: Some(key.into()),
        title: "Pin tokio 1.20.0 and react ^18.2.0 for offline cache".into(),
        rule_summary: "Require tokio 1.20.0 and react ^18.2.0".into(),
        choice_kind: "pin".into(),
        rationale: ref_id.map(|_| "Offline sync relies on tokio 1.20.0 behavior".into()),
        assumptions: Some(vec!["tokio pinned to 1.20.0".into()]),
        invalidation_conditions: Some(vec!["tokio upgraded past 1.20.0".into()]),
        source_kind: Some(DecisionSourceKind::AdrImport),
        source_ref_id: ref_id.map(str::to_owned),
        origin_revision: Some(rev.into()),
        scopes: Some(scopes),
    }
}

#[test]
fn auto_discovers_git_manifests_watchers_and_obligations_without_manual_inputs() {
    let dir = TempDir::new();
    let (rev1, rev2) = setup_git_project_repo(dir.path());
    let repo_path = dir.path().join("repo").to_string_lossy().into_owned();
    let core = open_core(dir.path());
    let project = fixtures::project(&core, &repo_path, "AutoDiscover", true);
    core.store.trust_project(&project.id, "test").unwrap();

    let dec = core
        .crew_record_decision(
            &project.id,
            dec_req(
                "async_runtime_pin",
                Some("docs/adr-042.md"),
                &rev1,
                vec![
                    scope(DecisionScopeKind::RepoPath, "src/cache/client.rs"),
                    scope(DecisionScopeKind::Dependency, "tokio=1.20.0"),
                    scope(DecisionScopeKind::Dependency, "react=^18.2.0"),
                ],
            ),
        )
        .unwrap();

    core.register_feature_health(
        &project.id,
        RegisterFeatureHealthRequest {
            feature_key: "offline-sync".into(),
            title: "Offline cache sync consumer".into(),
            bound_decision_ids: vec![dec.id.clone()],
            bound_check_ids: vec!["chk-offline".into()],
            bound_paths: vec!["src/cache/client.rs".into()],
            bound_design_frames: vec![],
            verified_revision: Some(rev1),
            watcher_enabled: Some(true),
            evidence_uri: Some("ci://offline-sync".into()),
        },
    )
    .unwrap();
    for (kind, key, dedup, sum, path, uri) in [
        (
            AlwaysOnObservationKind::DependencyCompat,
            "tokio",
            "dep:tokio:rev2",
            "tokio upgraded to 1.40.0",
            "Cargo.toml",
            "ci://dep-tokio",
        ),
        (
            AlwaysOnObservationKind::CiFailure,
            "ci-offline-suite",
            "ci:offline:rev2",
            "Offline integration suite failed",
            "src/cache/client.rs",
            "ci://run-99",
        ),
    ] {
        core.record_always_on_observation(
            &project.id,
            RecordObservationRequest {
                kind,
                source_key: key.into(),
                revision: rev2.clone(),
                dedup_key: dedup.into(),
                summary: sum.into(),
                owned_paths: vec![path.into()],
                evidence_uri: Some(uri.into()),
                status: None,
            },
            None,
        )
        .unwrap();
    }
    core.crew_attach_decision_evidence(
        &project.id,
        &dec.id,
        AttachDecisionEvidenceRequest {
            version_id: None,
            check_id: "chk-counterfactual".into(),
            check_kind: DecisionEvidenceCheckKind::CounterexampleComparison,
            tested_revision: rev2.clone(),
            config_digest: "cfg-2".into(),
            result: DecisionEvidenceResult::Fail,
            evidence_uri: Some("ci://cx-fail".into()),
        },
    )
    .unwrap();

    let before_decisions = core.crew_decisions_project(&project.id).unwrap();
    let before_health = core.crew_maintenance_state(&project.id).unwrap();
    let report = core
        .crew_decision_intent_debug(&project.id, &dec.id, IntentDebugRequest::default())
        .unwrap();

    assert!(report.human_amendment_required);
    assert_eq!(report.revision, rev2);
    assert_eq!(
        report.rationale_status,
        IntentEpistemicStatus::DocumentedFact
    );
    assert_eq!(report.premise_verdicts.len(), 2);
    assert!(report.premise_verdicts.iter().all(|p| {
        p.status == IntentPremiseStatus::Obsolete
            && p.epistemic == IntentEpistemicStatus::MeasuredObservation
    }));
    assert!(
        report
            .remaining_obligations
            .iter()
            .any(|o| o.consumer_id == "offline-sync")
    );
    assert!(
        report
            .remaining_obligations
            .iter()
            .any(|o| o.consumer_id == "ci_failure:ci-offline-suite")
    );
    assert!(report.remaining_obligations.iter().any(|o| {
        o.consumer_id == "chk-counterfactual" && o.status == IntentObligationStatus::Blocking
    }));
    for expected in [
        format!("git:head:{rev2}"),
        "git:changed:src/cache/client.rs".into(),
        "manifest:Cargo.toml:cargo:tokio@1.40.0[full,rt]".into(),
        "manifest:package.json:npm:react@^19.0.0".into(),
    ] {
        assert!(
            report
                .auto_discovered_sources
                .iter()
                .any(|s| s == &expected),
            "missing {expected}"
        );
    }
    assert!(
        report
            .provenance_citations
            .iter()
            .any(|c| c.reference == "ci://run-99")
    );
    assert_eq!(
        before_decisions,
        core.crew_decisions_project(&project.id).unwrap()
    );
    assert_eq!(
        before_health,
        core.crew_maintenance_state(&project.id).unwrap()
    );

    let auto_reports = core
        .crew_decisions_auto_debug_for_change(
            &project.id,
            &["Cargo.toml".into(), "src/cache/client.rs".into()],
        )
        .unwrap();
    assert_eq!(auto_reports.len(), 1);
    assert_eq!(
        (&auto_reports[0].decision_id, &auto_reports[0].revision),
        (&dec.id, &rev2)
    );
    assert!(auto_reports[0].human_amendment_required);
    assert_eq!(
        before_decisions,
        core.crew_decisions_project(&project.id).unwrap()
    );
}

#[test]
fn missing_citation_stays_unknown_explicit_observations_win_and_paths_stay_confined() {
    let dir = TempDir::new();
    let (_, rev2) = setup_git_project_repo(dir.path());
    let repo = dir.path().join("repo");
    let outside_secret = dir.path().join("outside-package.json");
    std::fs::write(&outside_secret, r#"{"dependencies":{"evil":"9.9.9"}}"#).unwrap();
    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(repo.join("package.json"));
        std::os::unix::fs::symlink(&outside_secret, repo.join("package.json")).unwrap();
    }

    let core = open_core(dir.path());
    let project = fixtures::project(&core, &repo.to_string_lossy(), "UncitedGit", true);
    core.store.trust_project(&project.id, "test").unwrap();

    let uncited = core
        .crew_record_decision(
            &project.id,
            dec_req(
                "uncited_dep",
                None,
                &rev2,
                vec![
                    scope(DecisionScopeKind::Dependency, "tokio=1.20.0"),
                    scope(DecisionScopeKind::Dependency, "evil=1.0.0"),
                    scope(DecisionScopeKind::RepoPath, "../outside-package.json"),
                ],
            ),
        )
        .unwrap();

    let report = core
        .crew_decision_intent_debug(&project.id, &uncited.id, IntentDebugRequest::default())
        .unwrap();
    assert!(report.human_amendment_required);
    assert_eq!(report.rationale_status, IntentEpistemicStatus::Unknown);
    assert_eq!(report.rationale_summary, "missing");
    assert_eq!(report.premise_verdicts.len(), 1);
    assert_eq!(
        report.premise_verdicts[0].status,
        IntentPremiseStatus::Unknown
    );
    assert_eq!(
        report.premise_verdicts[0].epistemic,
        IntentEpistemicStatus::Unknown
    );
    assert!(
        !report
            .auto_discovered_sources
            .iter()
            .any(|s| s.contains("evil"))
    );

    let cited = core
        .crew_record_decision(
            &project.id,
            dec_req("cited_explicit", Some("docs/adr-042.md"), &rev2, vec![]),
        )
        .unwrap();
    core.register_feature_health(
        &project.id,
        RegisterFeatureHealthRequest {
            feature_key: "explicit-consumer".into(),
            title: "Explicit consumer".into(),
            bound_decision_ids: vec![cited.id.clone()],
            bound_check_ids: vec!["chk-explicit".into()],
            bound_paths: vec![],
            bound_design_frames: vec![],
            verified_revision: Some(rev2),
            watcher_enabled: Some(true),
            evidence_uri: Some("ci://explicit".into()),
        },
    )
    .unwrap();
    let explicit_req = IntentDebugRequest {
        observations: vec![IntentDebugObservationInput {
            consumer_id: "explicit-consumer".into(),
            check_id: "chk-explicit".into(),
            mode: IntentWorkloadMode::RelaxedConstraint,
            arm: IntentDecisionArm::WithoutDecision,
            passed: true,
            detail: "caller-supplied without-decision pass".into(),
        }],
        ..Default::default()
    };
    let merged = core
        .crew_decision_intent_debug(&project.id, &cited.id, explicit_req)
        .unwrap();
    assert!(merged.remaining_obligations.is_empty());
}

#[test]
fn preserves_counterfactual_failure_on_shared_check_id_honors_target_rev_and_degrades_git() {
    let dir = TempDir::new();
    let (rev1, rev2) = setup_git_project_repo(dir.path());
    let repo = dir.path().join("repo");
    std::fs::write(
        repo.join("package.json"),
        r#"{"name":"demo-ui","dependencies":{"@acme/sdk":"^1.0.0"}}"#,
    )
    .unwrap();
    fixtures::git(&repo, &["add", "package.json"]);
    fixtures::git(&repo, &["commit", "-m", "scoped npm"]);
    let rev3 = fixtures::git(&repo, &["rev-parse", "HEAD"]);

    let core = open_core(dir.path());
    let project = fixtures::project(&core, &repo.to_string_lossy(), "Regression4", true);
    core.store.trust_project(&project.id, "test").unwrap();

    let dec = core
        .crew_record_decision(
            &project.id,
            dec_req(
                "shared_chk_and_scoped_npm",
                Some("docs/adr-042.md"),
                &rev1,
                vec![scope(DecisionScopeKind::Dependency, "@acme/sdk@^1.0.0")],
            ),
        )
        .unwrap();

    // Watcher verified at rev3 AND failing CounterexampleComparison sharing "chk-shared".
    core.register_feature_health(
        &project.id,
        RegisterFeatureHealthRequest {
            feature_key: "shared-consumer".into(),
            title: "Shared check consumer".into(),
            bound_decision_ids: vec![dec.id.clone()],
            bound_check_ids: vec!["chk-shared".into()],
            bound_paths: vec![],
            bound_design_frames: vec![],
            verified_revision: Some(rev3.clone()),
            watcher_enabled: Some(true),
            evidence_uri: Some("ci://shared-watcher".into()),
        },
    )
    .unwrap();
    for (chk, rev, res) in [
        ("chk-shared", rev3.as_str(), DecisionEvidenceResult::Fail),
        ("chk-shared", rev1.as_str(), DecisionEvidenceResult::Pass),
        ("chk-rev2-only", rev2.as_str(), DecisionEvidenceResult::Fail),
    ] {
        core.crew_attach_decision_evidence(
            &project.id,
            &dec.id,
            AttachDecisionEvidenceRequest {
                version_id: None,
                check_id: chk.into(),
                check_kind: DecisionEvidenceCheckKind::CounterexampleComparison,
                tested_revision: rev.into(),
                config_digest: format!("cfg-{rev}"),
                result: res,
                evidence_uri: Some(format!("ci://{chk}-{rev}")),
            },
        )
        .unwrap();
    }

    // 1) At HEAD (rev3): WithDecision watcher + WithoutDecision counterfactual failure share
    //    ("shared-consumer", "chk-shared") -> failure MUST NOT be dropped; scoped npm holds.
    let at_head = core
        .crew_decision_intent_debug(&project.id, &dec.id, IntentDebugRequest::default())
        .unwrap();
    assert_eq!(at_head.revision, rev3);
    assert_eq!(
        at_head.premise_verdicts[0].status,
        IntentPremiseStatus::Holds
    );
    assert!(at_head.remaining_obligations.iter().any(|o| {
        o.consumer_id == "shared-consumer"
            && o.check_id.as_deref() == Some("chk-shared")
            && o.status == IntentObligationStatus::Blocking
    }));

    // 2) Explicit targetRevision (rev1 != HEAD rev3): discovery filters against rev1 only.
    let at_rev1 = core
        .crew_decision_intent_debug(
            &project.id,
            &dec.id,
            IntentDebugRequest {
                target_revision: Some(rev1.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(at_rev1.revision, rev1);
    assert!(at_rev1.remaining_obligations.is_empty());

    // 3) Missing .git on an is_git=true project degrades gracefully without aborting.
    std::fs::remove_dir_all(repo.join(".git")).unwrap();
    let degraded = core
        .crew_decision_intent_debug(&project.id, &dec.id, IntentDebugRequest::default())
        .unwrap();
    assert_eq!(degraded.revision, rev1);
    assert_eq!(
        degraded.premise_verdicts[0].status,
        IntentPremiseStatus::Holds
    );
}
