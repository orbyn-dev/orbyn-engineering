use super::*;

#[tokio::test]
async fn two_valid_fixes_that_differ_observably_ask_the_question_with_recorded_frames() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    let runner = VariantRunner::new(Mode::TwoValidFixes);
    core.set_counterexample_runner_for_test(Some(runner.clone()));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    assert_eq!(started.comparison.state, ComparisonState::Running);
    assert!(
        !started.can_choose,
        "running comparisons cannot be answered"
    );
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    let record = &view.comparison;
    assert_eq!(record.state, ComparisonState::AwaitingDecision);
    assert_eq!(record.versions.len(), 4);
    assert_eq!(
        record
            .versions
            .iter()
            .map(|version| (version.variant, version.outcome, version.status))
            .collect::<Vec<_>>(),
        vec![
            (
                ComparisonVariant::Base,
                ScheduleOutcome::Pass,
                ComparisonVersionStatus::Pass
            ),
            (
                ComparisonVariant::A,
                ScheduleOutcome::Pass,
                ComparisonVersionStatus::Pass
            ),
            (
                ComparisonVariant::B,
                ScheduleOutcome::Pass,
                ComparisonVersionStatus::Pass
            ),
            (
                ComparisonVariant::Combined,
                ScheduleOutcome::Pass,
                ComparisonVersionStatus::Pass
            ),
        ]
    );
    assert_eq!(record.classification, Some(ComparisonClassification::Clean));
    assert!(!record.interaction_claim);
    let decision = record.decision.as_ref().expect("a decision report");
    assert_eq!(decision.outcome, ComparisonDecisionOutcome::Needed);
    let question = decision.question.as_ref().expect("a paired question");
    assert_eq!(question.target, "new");
    assert_eq!(question.first.label, "Blank while loading");
    assert_eq!(question.second.label, "Keep #41, labelled");
    assert_eq!(question.difference.index, 1);
    let first_frame = question.difference.first.as_ref().expect("fix 1 frame");
    assert_eq!(first_frame.selected.as_deref(), Some("new"));
    assert!(first_frame.loading);
    assert!(first_frame.detail.is_none() && first_frame.body.is_none());
    let second_frame = question.difference.second.as_ref().expect("fix 2 frame");
    assert_eq!(second_frame.selected.as_deref(), Some("new"));
    assert_eq!(second_frame.detail.as_deref(), Some("old"));
    assert_eq!(second_frame.body.as_deref(), Some("old"));
    assert!(second_frame.actions.is_empty());
    assert_eq!(question.first.frames.len(), 3);
    assert_eq!(question.second.frames.len(), 3);
    // The recorded frames of the first replay are kept for each version; no state is invented.
    let a = &record.versions[1];
    assert_eq!(a.label, "Blank while loading");
    assert_eq!(a.candidate_id.as_deref(), Some("bot-a"));
    assert_eq!(a.repeats, 4);
    assert_eq!(a.failures, 0);
    assert_eq!(a.timeline.len(), 3);
    assert!(a.timeline[1].loading && a.timeline[1].detail.is_none());
    let b = &record.versions[2];
    assert_eq!(b.timeline[1].detail.as_deref(), Some("old"));
    // A neutral fallback question names both fixes and the selected item.
    let question = record.question.as_ref().expect("a display question");
    assert!(question.contains("#42"), "{question}");
    assert!(question.contains("Blank while loading"), "{question}");
    assert!(question.contains("Keep #41, labelled"), "{question}");
    assert_eq!(record.revision, "runner");
    assert_eq!(record.digest.len(), 64);
    // Every variant was observed with three fresh repeats through variant-aware requests.
    assert_eq!(runner.calls("base"), 4);
    assert_eq!(runner.calls("a"), 4);
    assert_eq!(runner.calls("b"), 4);
    assert_eq!(runner.calls("combined"), 4);
    assert_eq!(runner.calls("plain"), 0);
    assert!(!view.stale);
    assert!(view.can_choose && view.can_accept_both && view.can_defer && view.can_dismiss);
    assert!(record.answer.is_none());
}

#[tokio::test]
async fn a_person_question_is_used_and_the_pair_that_ran_is_the_highest_relevant_one() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    let mut body = start_body(&scenario);
    body.question =
        Some("While #42 loads, should the previous review stay visible with its own label?".into());
    body.candidates = vec![
        candidate(
            "bot-a",
            "Blank while loading",
            "web/src/features/reviews/List.tsx",
        ),
        candidate(
            "bot-b",
            "Keep #41, labelled",
            "web/src/features/reviews/Detail.tsx",
        ),
        ComparisonCandidate {
            id: "bot-c".into(),
            label: "Unrelated work".into(),
            paths: vec!["web/src/features/issues/List.tsx".into()],
            behaviors: vec!["issues.identity".into()],
            revision: Some("bot-c-unused".into()),
        },
    ];
    // bot-c shares no behavior or path with the others: only the relevant pair is selected.
    let started = core
        .crew_counterexample_compare_start(&project, body)
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    let record = &view.comparison;
    assert_eq!(
        record.question.as_deref(),
        Some("While #42 loads, should the previous review stay visible with its own label?")
    );
    assert_eq!(record.pair_selection.candidates, 3);
    assert_eq!(record.pair_selection.overlapping_pairs, 1);
    assert_eq!(record.pair_selection.skipped_unrelated, 2);
    assert!(!record.pair_selection.truncated);
    assert!(!record.pair_selection.exhaustive);
    let executed = record
        .pair_selection
        .executed
        .as_ref()
        .expect("an executed pair");
    assert_eq!(
        (executed.a.as_str(), executed.b.as_str()),
        ("bot-a", "bot-b")
    );
    assert_eq!(record.versions[1].candidate_id.as_deref(), Some("bot-a"));
}

#[tokio::test]
async fn interaction_needs_a_repeatable_combined_only_failure_and_asks_no_question() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    let runner = VariantRunner::new(Mode::Interaction);
    core.set_counterexample_runner_for_test(Some(runner.clone()));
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
    assert!(
        record.interaction_claim,
        "combined-only repeatable failure is an interaction"
    );
    assert_eq!(record.state, ComparisonState::NoQuestion);
    assert!(record.question.is_none());
    assert!(record.error.is_none());
    let decision = record.decision.as_ref().expect("a decision report");
    assert_eq!(
        decision.outcome,
        ComparisonDecisionOutcome::NoObservableDifference
    );
    assert!(decision.question.is_none());
    assert!(!view.can_choose && !view.can_accept_both && !view.can_defer && !view.can_dismiss);
    let combined = &record.versions[3];
    assert_eq!(combined.outcome, ScheduleOutcome::Fail);
    assert_eq!(combined.status, ComparisonVersionStatus::ConfirmedFailure);
    assert_eq!(combined.violation, Some(ViolationKind::BodyMismatch));
    assert_eq!(combined.failures, 4);
    assert!(combined.timeline.iter().any(|frame| {
        frame.detail.as_deref() == Some("new") && frame.body.as_deref() == Some("old")
    }));
    assert_eq!(runner.calls("combined"), 4);
}

#[tokio::test]
async fn a_pre_existing_base_failure_is_labelled_not_attributed_and_policy_skips_the_question() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::PreExisting)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let record = wait_comparison(&core, &project, &started.comparison.id)
        .await
        .comparison;
    assert_eq!(
        record.classification,
        Some(ComparisonClassification::PreExisting)
    );
    assert!(!record.interaction_claim);
    assert_eq!(
        record.versions[0].status,
        ComparisonVersionStatus::ConfirmedFailure
    );
    // Base already fails: the four versions are recorded, but the person is not asked to choose
    // between fixes from a non-clean comparison (the classification stays visible in the card).
    assert_eq!(record.state, ComparisonState::NoQuestion);
    assert!(record.question.is_none());
    assert_eq!(
        record.decision.as_ref().map(|decision| decision.outcome),
        Some(ComparisonDecisionOutcome::Inconclusive)
    );
    assert!(!record.interaction_claim);

    // A failing candidate fix is resolved by the rule: no question is put to the person.
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::Policy)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let record = wait_comparison(&core, &project, &started.comparison.id)
        .await
        .comparison;
    assert_eq!(
        record.classification,
        Some(ComparisonClassification::InvestigateB)
    );
    assert_eq!(record.state, ComparisonState::NoQuestion);
    assert!(record.question.is_none());
    assert_eq!(
        record.decision.as_ref().map(|decision| decision.outcome),
        Some(ComparisonDecisionOutcome::ResolvedByPolicy)
    );
    assert_eq!(
        record.versions[2].status,
        ComparisonVersionStatus::ConfirmedFailure
    );
}

#[tokio::test]
async fn an_unstable_combined_failure_is_inconclusive_not_an_interaction_claim() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::UnstableCombined)));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let record = wait_comparison(&core, &project, &started.comparison.id)
        .await
        .comparison;
    assert_eq!(
        record.versions[3].confidence,
        orbyn_contracts::Confidence::Unstable
    );
    assert_eq!(
        record.versions[3].status,
        ComparisonVersionStatus::UnconfirmedFailure
    );
    assert_eq!(record.versions[3].failures, 1);
    assert_eq!(record.versions[3].repeats, 4);
    assert_eq!(
        record.classification,
        Some(ComparisonClassification::Inconclusive)
    );
    assert!(!record.interaction_claim);
    assert_eq!(record.state, ComparisonState::NoQuestion);
    assert!(record.error.is_none());
}

#[tokio::test]
async fn a_runner_failure_is_inconclusive_and_never_a_pass() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    let runner = VariantRunner::new(Mode::ErrorCombined);
    core.set_counterexample_runner_for_test(Some(runner.clone()));
    let started = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    let record = &view.comparison;
    assert_eq!(record.state, ComparisonState::Inconclusive);
    assert!(
        record
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("combined build did not start")
    );
    assert_eq!(
        record.classification,
        Some(ComparisonClassification::Inconclusive)
    );
    assert!(!record.interaction_claim);
    assert!(record.question.is_none());
    assert!(record.decision.is_none());
    assert_eq!(record.versions.len(), 4);
    assert_eq!(
        record.versions[3].status,
        ComparisonVersionStatus::Inconclusive
    );
    assert_eq!(record.versions[3].outcome, ScheduleOutcome::Inconclusive);
    assert!(record.versions[3].timeline.is_empty());
    assert_eq!(runner.calls("combined"), 1);
    assert!(!view.can_choose && !view.can_accept_both && !view.can_defer && !view.can_dismiss);
    // The inconclusive comparison is still recorded and readable.
    assert_eq!(
        core.store
            .counterexample_comparisons(&project)
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn only_relevant_overlapping_pairs_are_selected_and_at_most_four() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    // Six candidates all touching the same behavior: fifteen overlapping pairs exist, but
    // relevance selection is capped at four and is never exhaustive.
    let mut body = start_body(&scenario);
    body.candidates = (0..6)
        .map(|index| {
            candidate(
                &format!("bot-{index}"),
                &format!("Fix {index}"),
                &format!("web/src/features/reviews/File{index}.tsx"),
            )
        })
        .collect();
    let started = core
        .crew_counterexample_compare_start(&project, body)
        .await
        .unwrap();
    let record = wait_comparison(&core, &project, &started.comparison.id)
        .await
        .comparison;
    assert_eq!(record.pair_selection.candidates, 6);
    assert_eq!(record.pair_selection.overlapping_pairs, 15);
    assert_eq!(record.pair_selection.skipped_unrelated, 0);
    assert_eq!(
        record.pair_selection.pairs.len(),
        4,
        "never more than four pairs"
    );
    assert!(record.pair_selection.truncated);
    assert!(!record.pair_selection.exhaustive);
    let executed = record
        .pair_selection
        .executed
        .as_ref()
        .expect("an executed pair");
    assert_eq!(
        (executed.a.as_str(), executed.b.as_str()),
        ("bot-0", "bot-1")
    );

    // Unrelated changes are skipped and start no comparison at all.
    let unrelated = vec![
        ComparisonCandidate {
            id: "bot-a".into(),
            label: "Reviews work".into(),
            paths: vec!["web/src/features/reviews/List.tsx".into()],
            behaviors: vec!["reviews.identity".into()],
            revision: None,
        },
        ComparisonCandidate {
            id: "bot-b".into(),
            label: "Issues work".into(),
            paths: vec!["web/src/features/issues/List.tsx".into()],
            behaviors: vec!["issues.identity".into()],
            revision: None,
        },
    ];
    let mut body = start_body(&scenario);
    body.candidates = unrelated;
    let error = core
        .crew_counterexample_compare_start(&project, body)
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::Invalid(_)), "{error:?}");
    assert_eq!(
        core.store
            .counterexample_comparisons(&project)
            .unwrap()
            .len(),
        1,
        "a skipped comparison is not recorded"
    );
}

#[tokio::test]
async fn a_comparison_needs_a_variant_runner_a_current_scenario_and_safe_candidates() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    // No runner configured.
    let error = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::Invalid(_)), "{error:?}");
    // A runner that cannot build the variants refuses instead of comparing the current tree.
    core.set_counterexample_runner_for_test(Some(VariantRunner::with_variants(
        Mode::TwoValidFixes,
        false,
    )));
    let error = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap_err();
    let CoreError::Invalid(reason) = &error else {
        panic!("expected an invalid start, got {error:?}");
    };
    assert!(reason.contains("variants"), "{reason}");
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    let mut stale = start_body(&scenario);
    stale.digest = "not-the-digest".into();
    assert!(matches!(
        core.crew_counterexample_compare_start(&project, stale)
            .await,
        Err(CoreError::Stale(_))
    ));
    let mut one = start_body(&scenario);
    one.candidates.truncate(1);
    assert!(matches!(
        core.crew_counterexample_compare_start(&project, one).await,
        Err(CoreError::Invalid(_))
    ));
    let mut duplicate = start_body(&scenario);
    duplicate.candidates[1].id = duplicate.candidates[0].id.clone();
    assert!(matches!(
        core.crew_counterexample_compare_start(&project, duplicate)
            .await,
        Err(CoreError::Invalid(_))
    ));
    let mut escaping = start_body(&scenario);
    escaping.candidates[0].paths = vec!["../secret".into()];
    assert!(matches!(
        core.crew_counterexample_compare_start(&project, escaping)
            .await,
        Err(CoreError::Invalid(_))
    ));
    let mut secret = start_body(&scenario);
    secret.candidates[0].label = "token sk-abcdefghijklmnopqrstuvwxyz1234567890".into();
    assert!(matches!(
        core.crew_counterexample_compare_start(&project, secret)
            .await,
        Err(CoreError::Invalid(_))
    ));
    assert!(
        core.store
            .counterexample_comparisons(&project)
            .unwrap()
            .is_empty()
    );
    // Retired scenarios cannot be compared.
    let retired = core
        .crew_counterexample_retire(
            &project,
            &scenario.id,
            orbyn_contracts::ScenarioDecision {
                digest: scenario.digest.clone(),
            },
        )
        .unwrap();
    assert_eq!(retired.status, orbyn_contracts::ScenarioStatus::Retired);
    let error = core
        .crew_counterexample_compare_start(&project, start_body(&scenario))
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::Invalid(_)), "{error:?}");
}
