use orbyn_contracts::{
    ComparisonChoice, ComparisonDecideRequest, ComparisonState, RealityEvaluationCriteria,
};

use super::*;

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
