use orbyn_contracts::{
    ComparisonChoice, ComparisonDecideRequest, ScenarioDecision, ScenarioRunStart,
};

use super::*;

#[tokio::test]
async fn an_unstable_fix_withholds_the_question_and_no_rule_can_be_saved() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::UnstableA)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    let record = &view.comparison;
    assert_eq!(record.state, ComparisonState::NoQuestion);
    assert!(record.question.is_none());
    let decision = record.decision.as_ref().expect("a decision report");
    assert_eq!(decision.outcome, ComparisonDecisionOutcome::Inconclusive);
    assert!(decision.question.is_none());
    assert_eq!(
        record.classification,
        Some(ComparisonClassification::Inconclusive)
    );
    let a = record
        .versions
        .iter()
        .find(|version| version.variant == ComparisonVariant::A)
        .expect("A was observed");
    assert_eq!(a.outcome, ScheduleOutcome::Pass);
    assert_eq!(a.status, ComparisonVersionStatus::Inconclusive);
    assert_eq!(a.failures, 3);
    assert!(
        a.reason
            .as_deref()
            .is_some_and(|reason| reason.contains("3 of 3 fresh repeats failed")),
        "{:?}",
        a.reason
    );
    assert!(!view.can_choose && !view.can_accept_both && !view.can_defer && !view.can_dismiss);
    let refused = core
        .crew_counterexample_decide(
            &project,
            &record.id,
            ComparisonDecideRequest {
                digest: record.digest.clone(),
                choice: ComparisonChoice::ChooseFix1,
                reason: None,
            },
        )
        .await;
    assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
    let stored = core.store.counterexample_comparisons(&project).unwrap();
    assert!(stored.iter().all(|comparison| comparison.answer.is_none()));
}

#[tokio::test]
async fn a_malformed_variant_observation_is_inconclusive_and_never_persists_raw_prose() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::RawTextA)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    let record = &view.comparison;
    assert_eq!(record.state, ComparisonState::Inconclusive);
    assert!(record.question.is_none());
    let a = record
        .versions
        .iter()
        .find(|version| version.variant == ComparisonVariant::A)
        .expect("A slot");
    assert_eq!(a.status, ComparisonVersionStatus::Inconclusive);
    assert!(a.observed_tree.is_none());
    assert!(
        record
            .versions
            .iter()
            .filter(|version| version.variant != ComparisonVariant::A)
            .all(|version| version.status == ComparisonVersionStatus::Pass)
    );
    assert!(
        record
            .error
            .as_deref()
            .is_some_and(|error| error.contains("not part of the scenario"))
    );
    let stored =
        serde_json::to_string(&core.store.counterexample_comparisons(&project).unwrap()).unwrap();
    assert!(!stored.contains("raw repository prose"), "{stored}");
    assert!(
        !stored.contains("raw repository prose in a comparison"),
        "{stored}"
    );
    let project_view = core.crew_counterexample_project(&project).await.unwrap();
    let serialized = serde_json::to_string(&project_view).unwrap();
    assert!(!serialized.contains("raw repository prose"), "{serialized}");
    assert!(
        project_view
            .comparisons
            .iter()
            .all(|view| view.comparison.answer.is_none())
    );
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn a_draft_scenario_cannot_be_compared() {
    let (_dir, core, project) = setup();
    let draft_scenario = core
        .crew_counterexample_create(&project, draft("Draft compare"), false)
        .unwrap();
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    let refused = core
        .crew_counterexample_compare_start(&project, start_body(&draft_scenario))
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Invalid(_)), "{refused:?}");
    assert!(
        core.store
            .counterexample_comparisons(&project)
            .unwrap()
            .is_empty()
    );
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .comparisons
            .is_empty()
    );
}

#[tokio::test]
async fn retiring_a_scenario_after_the_question_blocks_choosing_but_not_deferring() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::AwaitingDecision);
    let id = view.comparison.id.clone();
    let digest = view.comparison.digest.clone();
    core.crew_counterexample_retire(
        &project,
        &scenario.id,
        ScenarioDecision {
            digest: scenario.digest.clone(),
        },
    )
    .unwrap();
    let after = core
        .crew_counterexample_comparison(&project, &id)
        .await
        .unwrap();
    assert!(after.stale);
    assert!(!after.can_choose && !after.can_accept_both);
    assert!(after.can_defer && after.can_dismiss);
    for choice in [ComparisonChoice::ChooseFix1, ComparisonChoice::AcceptBoth] {
        let refused = core
            .crew_counterexample_decide(
                &project,
                &id,
                ComparisonDecideRequest {
                    digest: digest.clone(),
                    choice,
                    reason: None,
                },
            )
            .await;
        assert!(matches!(refused, Err(CoreError::Stale(_))), "{refused:?}");
    }
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
    let deferred = core
        .crew_counterexample_decide(
            &project,
            &id,
            ComparisonDecideRequest {
                digest,
                choice: ComparisonChoice::DecideLater,
                reason: Some("Wait for a fresh scenario.".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(deferred.comparison.state, ComparisonState::Deferred);
    assert!(
        deferred
            .comparison
            .answer
            .as_ref()
            .is_some_and(|answer| answer.rule_decision_id.is_none())
    );
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn one_live_experiment_per_project_blocks_a_second_comparison_and_a_run() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::Slow)));
    let first = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    assert_eq!(first.comparison.state, ComparisonState::Running);
    let second = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap_err();
    assert!(matches!(second, CoreError::Invalid(_)), "{second:?}");
    let run = core
        .crew_counterexample_start(
            &project,
            &scenario.id,
            ScenarioRunStart {
                digest: scenario.digest.clone(),
                thread_id: None,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(run, CoreError::Invalid(_)), "{run:?}");
    let settled = wait_comparison(&core, &project, &first.comparison.id).await;
    assert_eq!(settled.comparison.state, ComparisonState::NoQuestion);
}

#[tokio::test]
async fn candidate_paths_cannot_escape_with_windows_or_unc_syntax() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    for path in [
        "..\\\\..\\\\secret",
        "C:\\\\Windows\\\\x",
        "\\\\\\\\server\\\\share\\\\x",
        "/absolute/path",
        "web/../../outside",
    ] {
        let mut body = start_body(&scenario);
        body.candidates[0].paths = vec![path.to_owned()];
        let refused = core
            .crew_counterexample_compare_start(&project, body)
            .await
            .unwrap_err();
        assert!(
            matches!(refused, CoreError::Invalid(_)),
            "{path}: {refused:?}"
        );
        assert!(
            core.store
                .counterexample_comparisons(&project)
                .unwrap()
                .is_empty()
        );
    }
    // A normal repository-relative path is still accepted.
    let accepted = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &accepted.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::AwaitingDecision);
}

#[tokio::test]
async fn retiring_during_a_comparison_makes_it_inconclusive_and_asks_nothing() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::Slow)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    core.crew_counterexample_retire(
        &project,
        &scenario.id,
        ScenarioDecision {
            digest: scenario.digest.clone(),
        },
    )
    .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::Inconclusive);
    assert!(view.comparison.question.is_none());
    assert!(
        view.comparison
            .error
            .as_deref()
            .is_some_and(|error| { error.contains("changed") || error.contains("retired") })
    );
    assert!(view.stale);
    assert!(!view.can_choose && !view.can_accept_both);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn variant_evidence_records_each_observed_tree_and_frozen_candidate_revisions() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    let mut body = start_body(&scenario);
    body.candidates[0].revision = Some(A_COMMIT.into());
    body.candidates[1].revision = Some(B_COMMIT.into());
    let started = core
        .crew_counterexample_compare_start(&project, body)
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::AwaitingDecision);
    let trees: Vec<_> = view
        .comparison
        .versions
        .iter()
        .map(|version| {
            let tree = version.observed_tree.as_ref().expect("an observed tree");
            assert!(tree.clean);
            assert_eq!(tree.commit.len(), 40);
            assert_eq!(tree.tree.len(), 40);
            assert!(tree.tree.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert!(tree.workspace.starts_with("/tmp/cx-workspace/"));
            assert_eq!(tree.tree_digest.len(), 64);
            assert!(
                tree.tree_digest
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
            );
            assert_eq!(tree.binary_digest, "b".repeat(64));
            assert_eq!(tree.ui_digest, "u".repeat(64));
            let stamp = tree.build_stamp.as_ref().expect("a retained build stamp");
            assert_eq!(stamp.builder, "fake-builder");
            assert_eq!(stamp.tree_digest, tree.tree_digest);
            assert_eq!(stamp.tree, tree.tree);
            assert_eq!(stamp.commit, tree.commit);
            tree.commit.clone()
        })
        .collect();
    assert_eq!(trees, [BASE_COMMIT, A_COMMIT, B_COMMIT, COMBINED_COMMIT]);
    let digests: Vec<&str> = view
        .comparison
        .versions
        .iter()
        .map(|version| version.observed_tree.as_ref().unwrap().tree_digest.as_str())
        .collect();
    assert_eq!(digests.len(), 4);
    assert_eq!(
        digests
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        4
    );
    let workspaces: Vec<&str> = view
        .comparison
        .versions
        .iter()
        .map(|version| version.observed_tree.as_ref().unwrap().workspace.as_str())
        .collect();
    assert_eq!(
        workspaces
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        4
    );
    let stored = core.store.counterexample_comparisons(&project).unwrap();
    assert!(
        stored[0]
            .versions
            .iter()
            .all(|version| version.observed_tree.is_some())
    );
}

#[tokio::test]
async fn a_variant_run_without_an_observed_tree_is_inconclusive() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::MissingTree)));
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
            .is_some_and(|error| error.contains("did not identify the candidate tree")),
        "{:?}",
        view.comparison.error
    );
    assert!(view.comparison.versions.iter().all(|version| version.status
        == ComparisonVersionStatus::Inconclusive
        && version.observed_tree.is_none()));
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn a_missing_or_mismatched_build_stamp_is_inconclusive() {
    for (mode, expected) in [
        (
            Mode::MissingBuildStamp,
            "did not retain the candidate build stamp",
        ),
        (
            Mode::MismatchedBuildStamp,
            "build stamp does not match the observed tree",
        ),
        (Mode::MalformedBuilder, "malformed variant builder"),
    ] {
        let (_dir, core, project) = setup();
        let scenario = create(&core, &project);
        core.set_counterexample_runner_for_test(Some(VariantRunner::new(mode)));
        let started = core
            .crew_counterexample_compare_start(&project, start_body(&scenario))
            .await
            .unwrap();
        let view = wait_comparison(&core, &project, &started.comparison.id).await;
        assert_eq!(view.comparison.state, ComparisonState::Inconclusive);
        let error = view.comparison.error.as_deref().unwrap_or_default();
        assert!(error.contains(expected), "{error}");
        assert!(
            view.comparison
                .versions
                .iter()
                .all(|version| version.observed_tree.is_none())
        );
        assert!(core.store.list_decisions(&project).unwrap().is_empty());
    }
}

#[test]
fn an_old_observed_tree_without_a_build_stamp_still_reads() {
    let tree: RunnerTree = serde_json::from_str(r#"{"commit":"1111111111111111111111111111111111111111","tree":"2222222222222222222222222222222222222222","treeDigest":"t","clean":true,"workspace":"/tmp/cx-workspace/base","binaryDigest":"b","uiDigest":"u"}"#).unwrap();
    assert!(tree.build_stamp.is_none());
}

#[tokio::test]
async fn a_dirty_candidate_tree_is_refused_before_it_can_answer_a_question() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::DirtyTree)));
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
            .is_some_and(|error| error.contains("dirty candidate tree")),
        "{:?}",
        view.comparison.error
    );
    assert!(!view.can_choose && !view.can_accept_both);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn a_candidate_tree_must_match_its_frozen_revision() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::MismatchedTree)));
    let mut body = start_body(&scenario);
    body.candidates[0].revision = Some(A_COMMIT.into());
    let started = core
        .crew_counterexample_compare_start(&project, body)
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    assert_eq!(view.comparison.state, ComparisonState::Inconclusive);
    assert!(
        view.comparison
            .error
            .as_deref()
            .is_some_and(|error| error.contains("frozen candidate revision")),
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
    assert!(a.observed_tree.is_none());
    assert!(
        view.comparison
            .versions
            .iter()
            .filter(|version| version.variant != ComparisonVariant::A)
            .all(|version| version.status == ComparisonVersionStatus::Pass
                && version.observed_tree.is_some())
    );
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn a_candidate_tree_change_between_repeats_is_inconclusive() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::ShiftingTree)));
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
            .is_some_and(|error| error.contains("candidate tree changed during the comparison")),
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
    assert!(a.observed_tree.is_none());
    // The first replay was really recorded: keep its trace and earliest frame for inspection
    // while the version stays inconclusive and no tree identity is accepted.
    assert_eq!(a.timeline.len(), 2);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn a_single_schedule_runner_falls_back_to_its_only_schedule() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::SingleSchedule)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    // No reversed-replies schedule exists with maxSchedules=1: the baseline is used and
    // recorded as the compared schedule, and the four-version question still works.
    assert_eq!(view.comparison.schedule.label, "baseline");
    assert_eq!(view.comparison.schedule.id, 1);
    assert_eq!(view.comparison.state, ComparisonState::AwaitingDecision);
    assert_eq!(
        view.comparison.classification,
        Some(ComparisonClassification::Clean)
    );
    assert!(
        view.comparison
            .versions
            .iter()
            .all(|version| version.status == ComparisonVersionStatus::Pass
                && version.observed_tree.is_some())
    );
    assert_eq!(
        view.comparison
            .decision
            .as_ref()
            .map(|decision| decision.outcome),
        Some(ComparisonDecisionOutcome::Needed)
    );
}
