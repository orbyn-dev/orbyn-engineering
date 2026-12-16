//! Edge and race coverage for the Counterexamples ↔ Reality producer.

use super::reality::*;
use super::*;
use crate::crew::counterexamples::reality::RealityCandidateMap;
use orbyn_contracts::{
    RealityCandidateSpec, RealityEvaluationCriteria, RealityRunStatus, StartRealityRunRequest,
};

#[tokio::test]
async fn binding_refuses_mismatched_maps_and_workspace_claims() {
    let fixture = build_fixture(RealityEvaluationCriteria::default(), 900, true);
    let view = run_comparison(&fixture, Mode::TwoValidFixes).await;
    let a = reality_candidate(&fixture.run, "reality/candidate-a");
    let b = reality_candidate(&fixture.run, "reality/candidate-b");
    // Missing a candidate.
    let refused = fixture
        .core
        .crew_counterexample_bind_reality(
            &fixture.project,
            &fixture.run.id,
            &view.comparison.id,
            vec![RealityCandidateMap {
                comparison_candidate_id: "candidate-a".into(),
                reality_candidate_id: a.id.clone(),
            }],
        )
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Invalid(_)), "{refused:?}");
    // Swapped mapping: A comparison candidate mapped to B's Reality candidate.
    let refused = fixture
        .core
        .crew_counterexample_bind_reality(
            &fixture.project,
            &fixture.run.id,
            &view.comparison.id,
            vec![
                RealityCandidateMap {
                    comparison_candidate_id: "candidate-a".into(),
                    reality_candidate_id: b.id.clone(),
                },
                RealityCandidateMap {
                    comparison_candidate_id: "candidate-b".into(),
                    reality_candidate_id: a.id.clone(),
                },
            ],
        )
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Stale(_)), "{refused:?}");
    // No binding was stored for the failed attempts.
    assert!(
        fixture
            .core
            .store
            .counterexample_reality_binding(&fixture.project, &view.comparison.id)
            .is_err()
    );
    // A Reality candidate that declares a different worktree path than the measured workspace.
    let other = build_fixture(RealityEvaluationCriteria::default(), 900, true);
    let other_view = run_comparison(&other, Mode::TwoValidFixes).await;
    let other_a = reality_candidate(&other.run, "reality/candidate-a");
    let other_b = reality_candidate(&other.run, "reality/candidate-b");
    let wrong_run = other
        .core
        .create_reality_run(
            &other.project,
            StartRealityRunRequest {
                title: "Wrong declared workspace".into(),
                requirement: "Must be refused".into(),
                base_revision: other.base.clone(),
                fixture_digest: other.scenario.fixture_digest.clone(),
                criteria: RealityEvaluationCriteria::default(),
                time_budget_secs: 900,
                spend_budget_cents: 100,
                candidates: vec![
                    RealityCandidateSpec {
                        label: "A blank while loading".into(),
                        worktree_branch: "reality/candidate-a".into(),
                        worktree_path: Some(other.b_workspace.clone()),
                    },
                    RealityCandidateSpec {
                        label: "B keep labelled previous review".into(),
                        worktree_branch: "reality/candidate-b".into(),
                        worktree_path: None,
                    },
                ],
            },
            "person",
        )
        .unwrap();
    let wrong_a = reality_candidate(&wrong_run, "reality/candidate-a");
    let wrong_b = reality_candidate(&wrong_run, "reality/candidate-b");
    let refused = other
        .core
        .crew_counterexample_bind_reality(
            &other.project,
            &wrong_run.id,
            &other_view.comparison.id,
            vec![
                RealityCandidateMap {
                    comparison_candidate_id: "candidate-a".into(),
                    reality_candidate_id: wrong_a.id.clone(),
                },
                RealityCandidateMap {
                    comparison_candidate_id: "candidate-b".into(),
                    reality_candidate_id: wrong_b.id.clone(),
                },
            ],
        )
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Stale(_)), "{refused:?}");
    let _ = (other_a, other_b);
}

#[tokio::test]
async fn missing_or_deleted_gate_receipts_block_import() {
    let (fixture, view) = bound_fixture(RealityEvaluationCriteria::default(), 900).await;
    let _ = bind(&fixture, &view).await;
    // Before gates: not ready and refused by the importer source.
    let refused = fixture
        .core
        .crew_counterexample_prepare_reality_import(&fixture.project, &view.comparison.id)
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Stale(_)), "{refused:?}");
    let refused = fixture
        .core
        .import_reality_measurements(
            &fixture.project,
            &fixture.run.id,
            &view.comparison.id,
            &fixture
                .core
                .counterexample_measurement_source(&fixture.run.id),
        )
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Stale(_)), "{refused:?}");
    assert_no_candidate_evaluations(&fixture);
    // Record real gate receipts, prepare, then delete one receipt; import must refuse.
    fixture
        .core
        .crew_counterexample_verify_gates(&fixture.project, &view.comparison.id, &passing_profile())
        .await
        .unwrap();
    fixture
        .core
        .crew_counterexample_prepare_reality_import(&fixture.project, &view.comparison.id)
        .await
        .unwrap();
    let a = reality_candidate(&fixture.run, "reality/candidate-a");
    fixture
        .core
        .store
        .counterexample_delete_gate_receipt(&fixture.project, &view.comparison.id, &a.id)
        .unwrap();
    let refused = fixture
        .core
        .import_counterexample_measurements(&fixture.project, &fixture.run.id, &view.comparison.id)
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Stale(_)), "{refused:?}");
    assert_no_candidate_evaluations(&fixture);
}

#[tokio::test]
async fn partial_repeats_and_a_candidate_failure_are_handled_honestly() {
    let fixture = build_fixture(RealityEvaluationCriteria::default(), 900, true);
    let view = run_comparison(&fixture, Mode::UnstableA).await;
    assert_eq!(view.comparison.state, ComparisonState::NoQuestion);
    let refused = fixture
        .core
        .crew_counterexample_bind_reality(
            &fixture.project,
            &fixture.run.id,
            &view.comparison.id,
            candidate_map(&fixture),
        )
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Stale(_)), "{refused:?}");
    assert_no_candidate_evaluations(&fixture);
}

#[tokio::test]
async fn an_overrun_reality_budget_blocks_binding() {
    let fixture = build_fixture(RealityEvaluationCriteria::default(), 1, true);
    let view = run_comparison(&fixture, Mode::SlowOverrun).await;
    assert_eq!(
        view.comparison.classification,
        Some(ComparisonClassification::Clean)
    );
    assert!(
        view.comparison.elapsed_ms > 1000,
        "{}",
        view.comparison.elapsed_ms
    );
    let refused = fixture
        .core
        .crew_counterexample_bind_reality(
            &fixture.project,
            &fixture.run.id,
            &view.comparison.id,
            candidate_map(&fixture),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, CoreError::Stale(reason) if reason.contains("time budget")),
        "{refused:?}"
    );
    assert_no_candidate_evaluations(&fixture);
}

#[tokio::test]
async fn changed_refs_and_cancelled_runs_leave_no_partial_writes() {
    // Changed candidate branch after preparation: the importer's ref check refuses it.
    let (fixture, view) = bound_fixture(RealityEvaluationCriteria::default(), 900).await;
    import_ready(&fixture, &view).await;
    git(
        &fixture.repo,
        &["branch", "-f", "reality/candidate-a", &fixture.base],
    );
    let refused = fixture
        .core
        .import_counterexample_measurements(&fixture.project, &fixture.run.id, &view.comparison.id)
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Stale(_)), "{refused:?}");
    assert_no_candidate_evaluations(&fixture);
    // Cancelling a bound, prepared run: import is refused and nothing is evaluated.
    let (cancelled, view) = bound_fixture(RealityEvaluationCriteria::default(), 900).await;
    import_ready(&cancelled, &view).await;
    cancelled
        .core
        .cancel_reality_run(&cancelled.project, &cancelled.run.id, "person")
        .unwrap();
    let refused = cancelled
        .core
        .import_counterexample_measurements(
            &cancelled.project,
            &cancelled.run.id,
            &view.comparison.id,
        )
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Stale(_)), "{refused:?}");
    assert_eq!(
        reality_audits(&cancelled, "crew.reality.candidate_evaluated"),
        0
    );
    let run = cancelled
        .core
        .store
        .get_reality_run(&cancelled.project, &cancelled.run.id)
        .unwrap();
    assert_eq!(run.status, RealityRunStatus::Cancelled);
    assert!(run.candidates.iter().all(|candidate| matches!(
        candidate.status,
        orbyn_contracts::RealityCandidateStatus::Queued
            | orbyn_contracts::RealityCandidateStatus::Cancelled
    )));
}

#[tokio::test]
async fn concurrent_imports_are_atomic_and_evaluate_candidates_once() {
    let (fixture, view) = bound_fixture(RealityEvaluationCriteria::default(), 900).await;
    import_ready(&fixture, &view).await;
    let core = fixture.core.clone();
    let project = fixture.project.clone();
    let run_id = fixture.run.id.clone();
    let comparison = view.comparison.id.clone();
    let left = core.import_counterexample_measurements(&project, &run_id, &comparison);
    let right = core.import_counterexample_measurements(&project, &run_id, &comparison);
    let (left, right) = tokio::join!(left, right);
    assert_eq!(
        usize::from(left.is_ok()) + usize::from(right.is_ok()),
        1,
        "exactly one concurrent import succeeds"
    );
    let run = fixture
        .core
        .store
        .get_reality_run(&fixture.project, &fixture.run.id)
        .unwrap();
    assert_eq!(run.status, RealityRunStatus::Compared);
    assert!(
        run.candidates
            .iter()
            .all(|candidate| candidate.status == orbyn_contracts::RealityCandidateStatus::Passed)
    );
    assert_eq!(
        reality_audits(&fixture, "crew.reality.candidate_evaluated"),
        2
    );
}

#[tokio::test]
async fn a_measured_candidate_failure_imports_as_failed_and_the_other_candidate_wins() {
    let fixture = build_fixture(RealityEvaluationCriteria::default(), 900, true);
    let view = run_comparison(&fixture, Mode::Policy).await;
    assert!(matches!(
        view.comparison.classification,
        Some(
            ComparisonClassification::InvestigateA
                | ComparisonClassification::InvestigateB
                | ComparisonClassification::InvestigateBoth
        )
    ));
    let binding = import_ready(&fixture, &view).await;
    assert_eq!(binding.state, orbyn_store::RealityBindingState::Ready);
    let run = fixture
        .core
        .import_counterexample_measurements(&fixture.project, &fixture.run.id, &view.comparison.id)
        .await
        .unwrap();
    assert_eq!(run.status, RealityRunStatus::Compared);
    let a = reality_candidate(&fixture.run, "reality/candidate-a");
    let b = reality_candidate(&fixture.run, "reality/candidate-b");
    let imported_a = run.candidates.iter().find(|c| c.id == a.id).unwrap();
    let imported_b = run.candidates.iter().find(|c| c.id == b.id).unwrap();
    assert_eq!(
        imported_a.status,
        orbyn_contracts::RealityCandidateStatus::Passed
    );
    assert!(imported_a.functional_passed);
    assert_eq!(
        imported_b.status,
        orbyn_contracts::RealityCandidateStatus::Failed
    );
    assert!(!imported_b.functional_passed);
    assert_eq!(run.winning_candidate_id.as_deref(), Some(a.id.as_str()));
    assert!(!run.trade_off_summary.is_empty());
}

#[tokio::test]
async fn criteria_requiring_an_unconfigured_gate_are_refused_before_any_receipt() {
    let criteria = RealityEvaluationCriteria {
        require_offline_compatible: true,
        ..RealityEvaluationCriteria::default()
    };
    let fixture = build_fixture(criteria, 900, true);
    let view = run_comparison(&fixture, Mode::TwoValidFixes).await;
    let _ = bind(&fixture, &view).await;
    let refused = fixture
        .core
        .crew_counterexample_verify_gates(&fixture.project, &view.comparison.id, &passing_profile())
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Invalid(_)), "{refused:?}");
    assert!(
        fixture
            .core
            .store
            .counterexample_gate_receipts(&fixture.project, &view.comparison.id)
            .unwrap()
            .is_empty()
    );
    let refused = fixture
        .core
        .crew_counterexample_prepare_reality_import(&fixture.project, &view.comparison.id)
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Stale(_)), "{refused:?}");
    assert_no_candidate_evaluations(&fixture);
}

#[tokio::test]
async fn a_reverse_merge_is_refused_as_the_wrong_frozen_merge_order() {
    let fixture = build_fixture(RealityEvaluationCriteria::default(), 900, true);
    git(
        &fixture.repo,
        &[
            "checkout",
            "-q",
            "-b",
            "reverse-combined",
            "reality/candidate-b",
        ],
    );
    git(
        &fixture.repo,
        &[
            "merge",
            "--no-ff",
            "-m",
            "reverse merge B then A",
            "reality/candidate-a",
        ],
    );
    let reverse = git(&fixture.repo, &["rev-parse", "HEAD"]);
    let reverse_tree = git(
        &fixture.repo,
        &["rev-parse", &format!("{reverse}^{{tree}}")],
    );
    let reverse_wt = fixture._dir.path().join("wt-reverse");
    git(
        &fixture.repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &reverse_wt.to_string_lossy(),
            &reverse,
        ],
    );
    git(&fixture.repo, &["checkout", "-q", "main"]);
    let mut trees = real_trees(&fixture);
    trees.combined = RealTree {
        commit: reverse,
        tree: reverse_tree,
        workspace: canonical(&reverse_wt),
    };
    let view = run_comparison_with_trees(&fixture, Mode::TwoValidFixes, trees).await;
    assert_eq!(view.comparison.state, ComparisonState::AwaitingDecision);
    let refused = fixture
        .core
        .crew_counterexample_bind_reality(
            &fixture.project,
            &fixture.run.id,
            &view.comparison.id,
            candidate_map(&fixture),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, CoreError::Stale(reason) if reason.contains("merge of A then B")),
        "{refused:?}"
    );
    assert_no_candidate_evaluations(&fixture);
}

#[tokio::test]
async fn verification_requires_declared_checkouts_and_a_live_run() {
    let missing = build_fixture(RealityEvaluationCriteria::default(), 900, false);
    let view = run_comparison(&missing, Mode::TwoValidFixes).await;
    bind(&missing, &view).await;
    let verify = |f: &Fixture, id: &str| f.core.crew_counterexample_gate_receipts(&f.project, id);
    let err = missing
        .core
        .crew_counterexample_verify_gates(&missing.project, &view.comparison.id, &passing_profile())
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Stale(_)));
    assert!(verify(&missing, &view.comparison.id).unwrap().is_empty());

    let (fixture, view) = bound_fixture(RealityEvaluationCriteria::default(), 900).await;
    bind(&fixture, &view).await;
    fixture
        .core
        .cancel_reality_run(&fixture.project, &fixture.run.id, "person")
        .unwrap();
    let err = fixture
        .core
        .crew_counterexample_verify_gates(&fixture.project, &view.comparison.id, &passing_profile())
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Stale(_)));
    assert!(verify(&fixture, &view.comparison.id).unwrap().is_empty());
}

#[tokio::test]
async fn a_changed_result_cannot_reuse_a_comparison_digest() {
    use crate::crew::reality::measured::MeasurementSource;

    let (fixture, view) = bound_fixture(RealityEvaluationCriteria::default(), 900).await;
    import_ready(&fixture, &view).await;
    let source = fixture
        .core
        .counterexample_measurement_source(&fixture.run.id);
    let id = &view.comparison.id;
    source.load(&fixture.project, id).unwrap();
    fixture
        .core
        .store
        .counterexample_transition_comparison(&fixture.project, id, "test.changed", |record| {
            let candidate = &mut record.versions[1];
            candidate.status = ComparisonVersionStatus::ConfirmedFailure;
            candidate.failures = 4;
            Ok(())
        })
        .unwrap();
    assert!(matches!(
        source.load(&fixture.project, id),
        Err(CoreError::Stale(_))
    ));
    assert_no_candidate_evaluations(&fixture);
}

#[tokio::test]
async fn deleting_a_receipt_after_the_second_load_aborts_the_write() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::crew::reality::measured::{MeasurementSource, Measurements, sealed};

    struct RemoveAfterLoad<'a>(&'a Fixture, AtomicUsize);

    impl sealed::TrustedStorage for RemoveAfterLoad<'_> {}

    impl MeasurementSource for RemoveAfterLoad<'_> {
        fn load(&self, project: &str, comparison: &str) -> crate::error::Result<Measurements> {
            let fixture = self.0;
            let snapshot = fixture
                .core
                .counterexample_measurement_source(&fixture.run.id)
                .load(project, comparison)?;
            if self.1.fetch_add(1, Ordering::SeqCst) == 1 {
                fixture
                    .core
                    .store
                    .counterexample_delete_gate_receipts(project, comparison)?;
            }
            Ok(snapshot)
        }
    }

    let (fixture, view) = bound_fixture(RealityEvaluationCriteria::default(), 900).await;
    import_ready(&fixture, &view).await;
    let source = RemoveAfterLoad(&fixture, AtomicUsize::new(0));
    let result = fixture
        .core
        .import_reality_measurements(
            &fixture.project,
            &fixture.run.id,
            &view.comparison.id,
            &source,
        )
        .await;
    assert_eq!(source.1.load(Ordering::SeqCst), 2);
    assert!(matches!(result, Err(CoreError::Stale(_))));
    assert_no_candidate_evaluations(&fixture);
}
