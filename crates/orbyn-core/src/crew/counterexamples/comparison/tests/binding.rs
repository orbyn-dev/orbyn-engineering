use orbyn_contracts::AgUiEvent;

use super::*;

#[tokio::test]
async fn an_interaction_with_two_valid_fixes_records_versions_and_asks_no_question() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::InteractionQuestion)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    let record = &view.comparison;
    assert_eq!(
        record.classification,
        Some(ComparisonClassification::Interaction)
    );
    assert!(record.interaction_claim);
    assert_eq!(record.state, ComparisonState::NoQuestion);
    assert!(record.question.is_none());
    assert_eq!(
        record.decision.as_ref().map(|decision| decision.outcome),
        Some(ComparisonDecisionOutcome::Inconclusive)
    );
    assert!(!view.can_choose && !view.can_accept_both);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn an_unstable_combined_version_with_two_valid_fixes_asks_no_question() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(
        Mode::UnstableCombinedQuestion,
    )));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    let record = &view.comparison;
    assert_eq!(
        record.classification,
        Some(ComparisonClassification::Inconclusive)
    );
    assert_eq!(record.state, ComparisonState::NoQuestion);
    assert!(record.question.is_none());
    assert!(!view.can_choose && !view.can_accept_both);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn duplicate_variant_trees_are_inconclusive_and_never_ask_a_question() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::DuplicateTree)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::Inconclusive);
    assert!(view.comparison.question.is_none());
    assert!(
        view.comparison
            .error
            .as_deref()
            .is_some_and(|error| error.contains("duplicate variant trees")),
        "{:?}",
        view.comparison.error
    );
    assert!(!view.can_choose && !view.can_accept_both);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn candidates_need_distinct_non_reserved_revisions() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    let mut missing = start_body(&scenario);
    missing.candidates[0].revision = None;
    let mut reserved = start_body(&scenario);
    reserved.candidates[0].revision = Some("runner".into());
    let mut same = start_body(&scenario);
    same.candidates[0].revision = Some(B_COMMIT.into());
    for (body, label) in [(missing, "missing"), (reserved, "reserved"), (same, "same")] {
        let refused = core
            .crew_counterexample_compare_start(&project, body)
            .await
            .unwrap_err();
        assert!(
            matches!(refused, CoreError::Invalid(_)),
            "{label}: {refused:?}"
        );
    }
    assert!(
        core.store
            .counterexample_comparisons(&project)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_git_project_refuses_a_base_tree_that_does_not_match_its_checkout_revision() {
    let dir = TempDir::new();
    let core = open(dir.path());
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "base\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "base"]);
    let project = fixtures::project(&core, &repo.to_string_lossy(), "Git", true);
    core.store.trust_project(&project.id, "test").unwrap();
    let scenario = create(&core, &project.id);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    let started = core
        .crew_counterexample_compare_start(&project.id, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project.id, &started.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::Inconclusive);
    assert!(
        view.comparison.error.as_deref().is_some_and(
            |error| error.contains("base tree does not match the frozen base revision")
        ),
        "{:?}",
        view.comparison.error
    );
    assert!(core.store.list_decisions(&project.id).unwrap().is_empty());
}

#[tokio::test]
async fn runner_diagnostics_are_redacted_bounded_and_the_thread_fallback_is_fixed() {
    let (dir, core, project) = setup();
    let thread = thread(&core, &dir, &project);
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::LeakyCombined)));
    let mut body = start_body(&scenario);
    body.thread_id = Some(thread.id.clone());
    let started = core
        .crew_counterexample_compare_start(&project, body)
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::Inconclusive);
    let error = view
        .comparison
        .error
        .as_deref()
        .expect("an inconclusive error");
    assert!(
        !error.contains("sk-abcdefghijklmnopqrstuvwxyz1234567890"),
        "{error}"
    );
    assert!(!error.contains('\n'), "{error}");
    assert!(error.chars().count() <= 240, "{}", error.chars().count());
    let stored = core.store.counterexample_comparisons(&project).unwrap();
    let stored_error = stored[0].error.as_deref().unwrap_or_default();
    assert!(!stored_error.contains("sk-abcdefghijklmnopqrstuvwxyz1234567890"));
    assert!(!stored_error.contains('\n'));
    // The thread gets a fixed public sentence, not the runner diagnostic.
    let events = core.store.events_after(&thread.id, 0, 100).unwrap();
    let text: String = events
        .iter()
        .filter_map(|one| match &one.event {
            AgUiEvent::TextMessageContent { delta, .. } => Some(delta.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(text.contains("did not produce current evidence"), "{text}");
    assert!(!text.contains("raw page prose"), "{text}");
    assert!(
        !text.contains("sk-abcdefghijklmnopqrstuvwxyz1234567890"),
        "{text}"
    );
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn two_slots_in_one_physical_workspace_are_inconclusive() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::SameWorkspace)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::Inconclusive);
    assert!(view.comparison.question.is_none());
    assert!(
        view.comparison
            .error
            .as_deref()
            .is_some_and(|error| error.contains("duplicate variant workspaces")),
        "{:?}",
        view.comparison.error
    );
    assert!(!view.can_choose && !view.can_accept_both);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}
