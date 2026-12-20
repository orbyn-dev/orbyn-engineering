use async_trait::async_trait;
use orbyn_contracts::{
    ComparisonChoice, ComparisonClassification, ComparisonDecideRequest, ComparisonState,
    CounterexampleFixture, RealityEvaluationCriteria, RunnerCapabilities, RunnerFixture,
    RunnerRequest, RunnerResponse,
};
use tokio::sync::watch;

use super::*;

/// A variant-capable runner that waits until the core signals cancellation, then reports a
/// runner failure, as the real process runner does when its tree is stopped.
struct WaitingRunner;

#[async_trait]
impl ScenarioRunner for WaitingRunner {
    async fn capabilities(&self) -> std::result::Result<RunnerCapabilities, RunnerFailure> {
        Ok(RunnerCapabilities {
            name: "waiting-runner".into(),
            version: "1".into(),
            digest: "waiting-runner-digest".into(),
            fixtures: vec![RunnerFixture {
                fixture: CounterexampleFixture::ReviewsSwitchIdentity,
                version: "1".into(),
                digest: fixture_digest(CounterexampleFixture::ReviewsSwitchIdentity).into(),
            }],
            max_schedules: 8,
            budget_ms: 120_000,
            supports_variants: true,
        })
    }

    async fn run(
        &self,
        _request: &RunnerRequest,
        _timeout: Duration,
        mut cancel: watch::Receiver<bool>,
    ) -> std::result::Result<RunnerResponse, RunnerFailure> {
        if !*cancel.borrow() {
            let _ = cancel.changed().await;
        }
        Err(RunnerFailure {
            reason: "The replay was cancelled.".into(),
            timed_out: false,
        })
    }
}

#[tokio::test]
async fn cancelling_a_running_comparison_marks_it_inconclusive_and_ignores_a_late_result() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(Arc::new(WaitingRunner)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let cancelled = core
        .crew_counterexample_cancel_comparison(&project, &started.comparison.id)
        .await
        .unwrap();
    assert_eq!(cancelled.comparison.state, ComparisonState::Inconclusive);
    assert!(
        cancelled
            .comparison
            .error
            .as_deref()
            .is_some_and(|error| error.contains("cancelled"))
    );
    assert_eq!(
        cancelled.comparison.classification,
        Some(ComparisonClassification::Inconclusive)
    );
    assert!(cancelled.comparison.question.is_none());
    assert!(!cancelled.can_choose && !cancelled.can_accept_both);
    // Cancelling again is harmless and returns the same cancelled comparison.
    let again = core
        .crew_counterexample_cancel_comparison(&project, &started.comparison.id)
        .await
        .unwrap();
    assert_eq!(again.comparison.state, ComparisonState::Inconclusive);
    // The finishing task settles without overwriting the cancellation or emitting a question.
    let mut settled = false;
    for _ in 0..10_000 {
        if !core.crew.counterexamples.cancel(&started.comparison.id) {
            settled = true;
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(settled, "the comparison finishing task should settle");
    let after = core
        .crew_counterexample_comparison(&project, &started.comparison.id)
        .await
        .unwrap();
    assert_eq!(after.comparison.state, ComparisonState::Inconclusive);
    assert!(after.comparison.answer.is_none());
    assert!(core.store.list_decisions(&project).unwrap().is_empty());

    // A finished comparison refuses cancellation.
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    let settled = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &settled.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::AwaitingDecision);
    assert!(matches!(
        core.crew_counterexample_cancel_comparison(&project, &settled.comparison.id)
            .await,
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn calibration_fixture_is_refused_for_variants_before_execution() {
    let (_dir, core, project) = setup();
    let mut calibration = draft("Calibration: broken Reviews page");
    calibration.spec.fixture = CounterexampleFixture::ReviewsSwitchIdentityFixture;
    let scenario = core
        .crew_counterexample_create(&project, calibration, true)
        .unwrap();
    let runner = VariantRunner::new(Mode::TwoValidFixes);
    core.set_counterexample_runner_for_test(Some(runner.clone()));
    let error = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap_err();
    let CoreError::Invalid(message) = error else {
        panic!("expected an invalid comparison refusal: {error:?}");
    };
    assert!(message.contains("calibration"), "{message}");
    assert!(
        core.store
            .counterexample_comparisons(&project)
            .unwrap()
            .is_empty()
    );
    assert_eq!(runner.calls("base"), 0);
}

#[tokio::test]
async fn a_checkout_revision_change_after_the_comparison_blocks_choosing() {
    let fixture = super::reality::build_fixture(RealityEvaluationCriteria::default(), 900, true);
    let view = super::reality::run_comparison(&fixture, Mode::TwoValidFixes).await;
    assert_eq!(view.comparison.state, ComparisonState::AwaitingDecision);
    assert_eq!(view.comparison.revision.len(), 40, "a real Git revision");
    super::reality::git(
        &fixture.repo,
        &["commit", "--allow-empty", "-qm", "new revision"],
    );
    let refused = fixture
        .core
        .crew_counterexample_decide(
            &fixture.project,
            &view.comparison.id,
            ComparisonDecideRequest {
                digest: view.comparison.digest.clone(),
                choice: ComparisonChoice::ChooseFix2,
                reason: None,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Stale(_)), "{refused:?}");
    assert!(
        fixture
            .core
            .store
            .list_decisions(&fixture.project)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn choosing_on_an_unchanged_git_checkout_records_the_rule() {
    let fixture = super::reality::build_fixture(RealityEvaluationCriteria::default(), 900, true);
    let view = super::reality::run_comparison(&fixture, Mode::TwoValidFixes).await;
    assert_eq!(view.comparison.state, ComparisonState::AwaitingDecision);
    assert_eq!(view.comparison.revision.len(), 40, "a real Git revision");
    let chosen = fixture
        .core
        .crew_counterexample_decide(
            &fixture.project,
            &view.comparison.id,
            ComparisonDecideRequest {
                digest: view.comparison.digest.clone(),
                choice: ComparisonChoice::ChooseFix2,
                reason: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(chosen.comparison.state, ComparisonState::Decided);
    assert_eq!(
        fixture
            .core
            .store
            .list_decisions(&fixture.project)
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_version_that_fails_after_its_first_replay_keeps_the_recorded_trace() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::MismatchThenError)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::Inconclusive);
    assert!(
        view.comparison
            .error
            .as_deref()
            .is_some_and(|error| error.contains("failed after its first replay")),
        "{:?}",
        view.comparison.error
    );
    let a = view
        .comparison
        .versions
        .iter()
        .find(|version| version.variant == ComparisonVariant::A)
        .expect("A slot");
    assert_eq!(a.status, ComparisonVersionStatus::Inconclusive);
    assert_eq!(a.outcome, ScheduleOutcome::Inconclusive);
    assert!(a.observed_tree.is_none());
    assert_eq!(a.timeline.len(), 3);
    assert_eq!(
        a.earliest
            .as_ref()
            .and_then(|sample| sample.body.as_deref()),
        Some("old")
    );
    assert_eq!(a.violation, Some(ViolationKind::BodyMismatch));
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}
