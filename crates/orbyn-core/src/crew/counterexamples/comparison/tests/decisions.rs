use orbyn_contracts::{
    AgUiEvent, ComparisonChoice, ComparisonDecideRequest, ComparisonState,
    CounterexampleComparisonView, CounterexampleScenario, DecisionEvidenceCheckKind,
    DecisionEvidenceResult, DecisionScopeKind, DecisionSourceKind, FindingDecision, RunStatus,
    ScenarioCache, ScenarioRevise, ScenarioRunStart,
};

use super::*;

async fn settled(
    core: &Arc<Core>,
    project: &str,
    scenario: &CounterexampleScenario,
    mode: Mode,
) -> CounterexampleComparisonView {
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(mode)));
    let started = core
        .crew_counterexample_compare_start(project, start_body(scenario))
        .await
        .unwrap();
    wait_comparison(core, project, &started.comparison.id).await
}

fn decide_body(
    view: &CounterexampleComparisonView,
    choice: ComparisonChoice,
) -> ComparisonDecideRequest {
    ComparisonDecideRequest {
        digest: view.comparison.digest.clone(),
        choice,
        reason: None,
    }
}

#[tokio::test]
async fn choosing_fix_2_saves_one_project_rule_and_blocks_other_answers() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    let view = settled(&core, &project, &scenario, Mode::TwoValidFixes).await;
    let id = view.comparison.id.clone();
    let digest = view.comparison.digest.clone();
    let saved = core
        .crew_counterexample_decide(
            &project,
            &id,
            decide_body(&view, ComparisonChoice::ChooseFix2),
        )
        .await
        .unwrap();
    assert_eq!(saved.comparison.state, ComparisonState::Decided);
    let answer = saved.comparison.answer.as_ref().expect("an answer");
    assert_eq!(answer.choice, ComparisonChoice::ChooseFix2);
    assert!(answer.rule_decision_id.is_some());
    let rule_summary = answer.rule_summary.as_deref().expect("a saved rule");
    assert!(rule_summary.contains("#42"), "{rule_summary}");
    assert!(
        rule_summary.contains("Keep #41, labelled"),
        "{rule_summary}"
    );
    assert!(rule_summary.contains("stays visible"), "{rule_summary}");
    assert!(!saved.can_choose && !saved.can_accept_both && !saved.can_defer && !saved.can_dismiss);
    assert!(!saved.stale);

    let decisions = core.store.list_decisions(&project).unwrap();
    assert_eq!(decisions.len(), 1, "exactly one project decision");
    let decision = &decisions[0];
    assert_eq!(decision.domain, "product_behavior");
    assert_eq!(
        decision.setting_key.as_deref(),
        Some("counterexample.reviews.switch-identity.v1")
    );
    assert_eq!(decision.title, view.comparison.question.clone().unwrap());
    let version = decision
        .current_version
        .as_ref()
        .expect("a current version");
    assert_eq!(version.choice_kind, "custom");
    assert_eq!(
        version.source_kind,
        DecisionSourceKind::CounterexampleComparison
    );
    assert_eq!(version.source_ref_id.as_deref(), Some(id.as_str()));
    assert_eq!(version.approved_by, "person");
    assert_eq!(version.rule_summary, rule_summary);
    assert_eq!(version.origin_revision, "runner");
    assert_eq!(version.evidence.len(), 1);
    assert_eq!(
        version.evidence[0].check_kind,
        DecisionEvidenceCheckKind::CounterexampleComparison
    );
    assert_eq!(version.evidence[0].result, DecisionEvidenceResult::Pass);
    assert_eq!(version.evidence[0].check_id, format!("counterexample:{id}"));
    assert_eq!(version.evidence[0].tested_revision, "runner");
    assert_eq!(version.evidence[0].config_digest, digest);
    for path in [
        "web/src/features/reviews/Detail.tsx",
        "web/src/features/reviews/List.tsx",
    ] {
        assert!(
            version
                .scopes
                .iter()
                .any(|scope| scope.scope_kind == DecisionScopeKind::RepoPath
                    && scope.scope_value == path),
            "the saved rule is scoped to {path}"
        );
    }
    assert!(
        version
            .scopes
            .iter()
            .any(|scope| scope.scope_kind == DecisionScopeKind::SettingKey)
    );
    // The rule resolves deterministically for a future task owning one of those paths.
    let resolution = crate::crew::decisions::resolve_for_task(
        &decisions,
        "Update the review detail loading state",
        &["web/src/features/reviews/Detail.tsx".to_owned()],
        &[],
        Some("runner"),
        &mut std::collections::HashSet::new(),
    );
    assert!(
        resolution
            .matches
            .iter()
            .any(|one| one.decision_id == decision.id),
        "the chosen rule resolves for a later change: {resolution:?}"
    );

    // Repeating the identical answer is harmless and writes no second decision.
    let repeated = core
        .crew_counterexample_decide(
            &project,
            &id,
            decide_body(&view, ComparisonChoice::ChooseFix2),
        )
        .await
        .unwrap();
    assert_eq!(repeated.comparison.answer, saved.comparison.answer);
    assert_eq!(core.store.list_decisions(&project).unwrap().len(), 1);

    // One person decision: no other answer can overwrite it.
    for choice in [
        ComparisonChoice::ChooseFix1,
        ComparisonChoice::AcceptBoth,
        ComparisonChoice::DecideLater,
        ComparisonChoice::Dismiss,
    ] {
        let error = core
            .crew_counterexample_decide(&project, &id, decide_body(&view, choice))
            .await
            .unwrap_err();
        assert!(
            matches!(error, CoreError::Invalid(_)),
            "{choice:?}: {error:?}"
        );
    }
    assert_eq!(core.store.list_decisions(&project).unwrap().len(), 1);

    let audit = core.store.list_audit(None, 200).unwrap();
    for action in [
        "crew.counterexamples.comparison.start",
        "crew.counterexamples.comparison.finish",
        "crew.counterexamples.comparison.choose",
        "crew.decisions.record",
    ] {
        assert!(
            audit.iter().any(|row| row.action == action),
            "an audit row for {action}"
        );
    }
}

#[tokio::test]
async fn accept_both_decide_later_and_dismiss_record_no_policy() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    // Decide later keeps the question open and records no policy.
    let view = settled(&core, &project, &scenario, Mode::TwoValidFixes).await;
    let id = view.comparison.id.clone();
    let deferred = core
        .crew_counterexample_decide(
            &project,
            &id,
            decide_body(&view, ComparisonChoice::DecideLater),
        )
        .await
        .unwrap();
    assert_eq!(deferred.comparison.state, ComparisonState::Deferred);
    assert!(deferred.can_choose && deferred.can_defer && deferred.can_dismiss);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
    // The same open question can be answered later; accept both records no project rule.
    let accepted = core
        .crew_counterexample_decide(
            &project,
            &id,
            decide_body(&view, ComparisonChoice::AcceptBoth),
        )
        .await
        .unwrap();
    assert_eq!(accepted.comparison.state, ComparisonState::AcceptedBoth);
    assert_eq!(
        accepted
            .comparison
            .answer
            .as_ref()
            .map(|answer| answer.choice),
        Some(ComparisonChoice::AcceptBoth)
    );
    assert!(
        accepted
            .comparison
            .answer
            .as_ref()
            .unwrap()
            .rule_decision_id
            .is_none()
    );
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
    assert!(!accepted.can_choose && !accepted.can_defer && !accepted.can_dismiss);
    assert!(matches!(
        core.crew_counterexample_decide(
            &project,
            &id,
            decide_body(&view, ComparisonChoice::ChooseFix1)
        )
        .await,
        Err(CoreError::Invalid(_))
    ));

    // Dismiss closes the question and records no policy either.
    let second = settled(&core, &project, &scenario, Mode::TwoValidFixes).await;
    let dismissed = core
        .crew_counterexample_decide(
            &project,
            &second.comparison.id,
            decide_body(&second, ComparisonChoice::Dismiss),
        )
        .await
        .unwrap();
    assert_eq!(dismissed.comparison.state, ComparisonState::Dismissed);
    assert!(
        dismissed
            .comparison
            .answer
            .as_ref()
            .unwrap()
            .rule_decision_id
            .is_none()
    );
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
    let audit = core.store.list_audit(None, 200).unwrap();
    assert!(
        audit
            .iter()
            .any(|row| row.action == "crew.counterexamples.comparison.defer")
    );
    assert!(
        audit
            .iter()
            .any(|row| row.action == "crew.counterexamples.comparison.accept-both")
    );
    assert!(
        audit
            .iter()
            .any(|row| row.action == "crew.counterexamples.comparison.dismiss")
    );
    assert!(
        !audit
            .iter()
            .any(|row| row.action == "crew.counterexamples.comparison.choose")
    );
    assert!(
        !audit
            .iter()
            .any(|row| row.action == "crew.decisions.record")
    );
}

#[tokio::test]
async fn a_stale_comparison_blocks_choosing_but_still_allows_defer_and_dismiss() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    let view = settled(&core, &project, &scenario, Mode::TwoValidFixes).await;
    let id = view.comparison.id.clone();
    assert!(!view.stale);
    // Revising the scenario makes the comparison stale; the old replay stays readable.
    let mut revised_spec = scenario.spec.clone();
    revised_spec.cache = ScenarioCache::Warm;
    let revised = core
        .crew_counterexample_revise(
            &project,
            &scenario.id,
            ScenarioRevise {
                title: scenario.title.clone(),
                spec: revised_spec,
                digest: scenario.digest.clone(),
            },
        )
        .unwrap();
    assert_eq!(revised.version, 2);
    let stale = core
        .crew_counterexample_comparison(&project, &id)
        .await
        .unwrap();
    assert!(stale.stale);
    assert!(
        stale
            .stale_reason
            .as_deref()
            .unwrap_or_default()
            .contains("scenario changed")
    );
    assert!(!stale.can_choose && !stale.can_accept_both);
    assert!(
        stale.can_defer && stale.can_dismiss,
        "decide later and dismiss remain available"
    );
    assert_eq!(
        stale.comparison.versions.len(),
        4,
        "the old replay stays readable"
    );
    // Choosing is refused while stale, and no policy is recorded.
    for choice in [ComparisonChoice::ChooseFix1, ComparisonChoice::AcceptBoth] {
        let error = core
            .crew_counterexample_decide(&project, &id, decide_body(&stale, choice))
            .await
            .unwrap_err();
        assert!(
            matches!(error, CoreError::Stale(_)),
            "{choice:?}: {error:?}"
        );
    }
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
    // Decide later and dismiss still work and record no rule.
    let deferred = core
        .crew_counterexample_decide(
            &project,
            &id,
            decide_body(&stale, ComparisonChoice::DecideLater),
        )
        .await
        .unwrap();
    assert_eq!(deferred.comparison.state, ComparisonState::Deferred);
    assert!(deferred.stale);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
    let still_stale = core
        .crew_counterexample_comparison(&project, &id)
        .await
        .unwrap();
    assert!(matches!(
        core.crew_counterexample_decide(
            &project,
            &id,
            decide_body(&still_stale, ComparisonChoice::ChooseFix2)
        )
        .await,
        Err(CoreError::Stale(_))
    ));
    let dismissed = core
        .crew_counterexample_decide(
            &project,
            &id,
            decide_body(&still_stale, ComparisonChoice::Dismiss),
        )
        .await
        .unwrap();
    assert_eq!(dismissed.comparison.state, ComparisonState::Dismissed);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn choosing_fix_1_names_the_blank_behavior_and_binds_the_comparison_digest() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    let view = settled(&core, &project, &scenario, Mode::TwoValidFixes).await;
    let id = view.comparison.id.clone();
    let wrong = ComparisonDecideRequest {
        digest: "0".repeat(64),
        choice: ComparisonChoice::ChooseFix1,
        reason: None,
    };
    assert!(matches!(
        core.crew_counterexample_decide(&project, &id, wrong).await,
        Err(CoreError::Stale(_))
    ));
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
    let saved = core
        .crew_counterexample_decide(
            &project,
            &id,
            ComparisonDecideRequest {
                digest: view.comparison.digest.clone(),
                choice: ComparisonChoice::ChooseFix1,
                reason: Some("Wait for the next review.".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(saved.comparison.state, ComparisonState::Decided);
    let answer = saved.comparison.answer.as_ref().unwrap();
    assert_eq!(answer.choice, ComparisonChoice::ChooseFix1);
    assert_eq!(answer.reason.as_deref(), Some("Wait for the next review."));
    let rule = answer.rule_summary.as_deref().expect("a saved rule");
    assert!(rule.contains("stays blank"), "{rule}");
    assert!(rule.contains("Blank while loading"), "{rule}");
    assert!(rule.contains("#42"), "{rule}");
    assert_eq!(core.store.list_decisions(&project).unwrap().len(), 1);
    // The chosen behavior is what a later change must follow; the other fix is not preferred.
    assert!(!rule.contains("Keep #41, labelled"));
}

#[tokio::test]
async fn a_linked_finding_shows_the_question_in_its_chief_thread_and_must_be_live() {
    let (dir, core, project) = setup();
    let scenario = create(&core, &project);
    let chief = thread(&core, &dir, &project);
    // A normal mismatching run creates the finding in the Chief thread.
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::MismatchPlain)));
    let run = core
        .crew_counterexample_start(
            &project,
            &scenario.id,
            ScenarioRunStart {
                digest: scenario.digest.clone(),
                thread_id: Some(chief.id.clone()),
            },
        )
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Failed);
    let finding = core
        .store
        .counterexample_finding_for_run(&project, &run.id)
        .unwrap()
        .expect("a finding");
    assert_eq!(finding.thread_id.as_deref(), Some(chief.id.as_str()));

    // The comparison linked to the finding inherits its Chief thread and appends one card event.
    core.set_counterexample_runner_for_test(Some(VariantRunner::new(Mode::TwoValidFixes)));
    let mut body = start_body(&scenario);
    body.finding_id = Some(finding.id.clone());
    let started = core
        .crew_counterexample_compare_start(&project, body)
        .await
        .unwrap();
    let view = wait_comparison(&core, &project, &started.comparison.id).await;
    assert_eq!(
        view.comparison.finding_id.as_deref(),
        Some(finding.id.as_str())
    );
    assert_eq!(
        view.comparison.thread_id.as_deref(),
        Some(chief.id.as_str())
    );
    assert_eq!(view.comparison.state, ComparisonState::AwaitingDecision);
    let events = core.store.events_after(&chief.id, 0, 100).unwrap();
    let custom = events
        .iter()
        .find_map(|one| match &one.event {
            AgUiEvent::Custom { name, value } if name == "crew.counterexample_comparison" => {
                Some(value)
            }
            _ => None,
        })
        .expect("a crew.counterexample_comparison event");
    assert_eq!(custom["comparisonId"], view.comparison.id);
    assert_eq!(custom["findingId"], finding.id);
    assert_eq!(custom["state"], "awaitingDecision");
    assert_eq!(
        custom["question"],
        view.comparison.question.clone().unwrap()
    );
    assert_eq!(
        custom["messageId"],
        format!("crew-counterexample-comparison-{}", view.comparison.id)
    );
    assert!(events.iter().any(|one| matches!(
        &one.event,
        AgUiEvent::TextMessageContent { delta, .. } if delta.contains("Counterexample question")
    )));

    // A dismissed finding cannot carry a new question.
    core.crew_counterexample_dismiss_finding(
        &project,
        &finding.id,
        FindingDecision {
            digest: finding.digest.clone(),
            reason: None,
        },
    )
    .unwrap();
    let mut body = start_body(&scenario);
    body.finding_id = Some(finding.id.clone());
    let error = core
        .crew_counterexample_compare_start(&project, body)
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::Invalid(_)), "{error:?}");
}

#[tokio::test]
async fn the_project_view_lists_comparisons_and_other_projects_cannot_read_or_answer() {
    let (_dir, core, project) = setup();
    let other = fixtures::project(&core, "/tmp/other-comparison-project", "Other", false);
    core.store.trust_project(&other.id, "test").unwrap();
    let scenario = create(&core, &project);
    let view = settled(&core, &project, &scenario, Mode::TwoValidFixes).await;
    let project_view = core.crew_counterexample_project(&project).await.unwrap();
    assert_eq!(project_view.comparisons.len(), 1);
    assert_eq!(
        project_view.comparisons[0].comparison.id,
        view.comparison.id
    );
    assert!(!project_view.comparisons[0].stale);
    assert!(matches!(
        core.crew_counterexample_comparison(&other.id, &view.comparison.id)
            .await,
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        core.crew_counterexample_decide(
            &other.id,
            &view.comparison.id,
            decide_body(&view, ComparisonChoice::ChooseFix1),
        )
        .await,
        Err(CoreError::NotFound(_))
    ));
    // Another project's scenario cannot be compared there either.
    assert!(matches!(
        core.crew_counterexample_compare_start(&other.id, start_body(&scenario))
            .await,
        Err(CoreError::NotFound(_))
    ));
    assert!(core.store.list_decisions(&other.id).unwrap().is_empty());
    // An untrusted project can neither read, start nor answer a comparison.
    core.store.untrust_project_for_test(&project);
    assert!(matches!(
        core.crew_counterexample_comparison(&project, &view.comparison.id)
            .await,
        Err(CoreError::FolderUntrusted)
    ));
    assert!(matches!(
        core.crew_counterexample_decide(
            &project,
            &view.comparison.id,
            decide_body(&view, ComparisonChoice::ChooseFix1),
        )
        .await,
        Err(CoreError::FolderUntrusted)
    ));
    assert!(matches!(
        core.crew_counterexample_compare_start(&project, start_body(&scenario))
            .await,
        Err(CoreError::FolderUntrusted)
    ));
}
