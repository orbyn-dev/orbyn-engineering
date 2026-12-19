use super::*;

#[tokio::test]
async fn failed_repairs_escalate_after_the_limit_and_a_person_can_reauthorize_or_dismiss() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Mismatch)));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Failed);
    let finding: CounterexampleFinding = core
        .crew_counterexample_project(&project)
        .await
        .unwrap()
        .findings
        .remove(0);
    let assigned = core
        .crew_counterexample_assign_repair(
            &project,
            &finding.id,
            AssignRepairRequest {
                owner_bot_id: "builder".into(),
                verifier_bot_id: Some("reviewer".into()),
                note: None,
            },
        )
        .unwrap();
    let failed_once = core
        .crew_counterexample_verify_finding(
            &project,
            &finding.id,
            FindingVerdict {
                digest: assigned.digest.clone(),
                passed: false,
                run_id: None,
                variation_run_id: None,
                note: Some("Still fails the unchanged case.".into()),
            },
        )
        .unwrap();
    assert_eq!(failed_once.attempts, 1);
    assert_eq!(failed_once.state, FindingState::Assigned);
    // Rerunning the same scenario version does not create a second active finding or reset the
    // repair attempts: the recurrence is covered by this finding.
    let rerun = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &rerun.id).await.status,
        RunStatus::Failed
    );
    let findings = core
        .crew_counterexample_project(&project)
        .await
        .unwrap()
        .findings;
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, finding.id);
    assert_eq!(findings[0].attempts, 1);
    let failed_twice = core
        .crew_counterexample_verify_finding(
            &project,
            &finding.id,
            FindingVerdict {
                digest: assigned.digest.clone(),
                passed: false,
                run_id: None,
                variation_run_id: None,
                note: Some("Still fails after the second repair.".into()),
            },
        )
        .unwrap();
    assert_eq!(failed_twice.attempts, 2);
    assert_eq!(failed_twice.state, FindingState::Escalated);
    // A stale digest is refused; the person can re-authorize one more bounded cycle.
    assert!(
        core.crew_counterexample_assign_repair(
            &project,
            &finding.id,
            AssignRepairRequest {
                owner_bot_id: "builder".into(),
                verifier_bot_id: Some("reviewer".into()),
                note: None,
            },
        )
        .is_ok()
    );
    let reactivated = core
        .crew_counterexample_finding(&project, &finding.id)
        .unwrap();
    assert_eq!(reactivated.state, FindingState::Assigned);
    assert_eq!(reactivated.attempts, 0);
    // Dismissal needs the current digest and records no policy.
    assert!(matches!(
        core.crew_counterexample_dismiss_finding(
            &project,
            &finding.id,
            FindingDecision {
                digest: "old".into(),
                reason: None,
            },
        ),
        Err(CoreError::Stale(_))
    ));
    let dismissed = core
        .crew_counterexample_dismiss_finding(
            &project,
            &finding.id,
            FindingDecision {
                digest: reactivated.digest.clone(),
                reason: Some("Two repairs did not resolve it; stop asking.".into()),
            },
        )
        .unwrap();
    assert_eq!(dismissed.state, FindingState::Dismissed);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn unstable_repeats_are_inconclusive_and_never_a_finding() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Alternate)));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Inconclusive);
    let report = run.report.as_ref().expect("a report");
    assert_eq!(report.confidence, orbyn_contracts::Confidence::Unstable);
    let reduced = report.reduced.as_ref().expect("a reduced failure");
    assert!(reduced.failures > 0 && reduced.failures < 3);
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .findings
            .is_empty()
    );
    assert!(run.error.is_some());
}

#[tokio::test]
async fn shrink_finds_the_smallest_failing_sequence_within_budget() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    // Every schedule fails, so shrinking finds the smallest runnable sequence that still fails.
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Mismatch)));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Failed);
    let report = run.report.as_ref().expect("a report");
    let reduced = report.reduced.as_ref().expect("a reduced failure");
    // The base scenario has three steps; the reduced sequence is at most two (open + one select).
    assert!(reduced.steps.len() <= 2, "reduced to {:?}", reduced.steps);
    assert_eq!(reduced.failures, 3);
    let failing = report
        .results
        .iter()
        .find(|result| result.outcome == ScheduleOutcome::Fail)
        .expect("a failing schedule");
    assert_eq!(
        failing.violation,
        Some(orbyn_contracts::ViolationKind::BodyMismatch)
    );
    assert!(failing.earliest.is_some());
}

#[tokio::test]
async fn a_runner_error_is_inconclusive_and_never_a_finding() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Error)));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Inconclusive);
    assert!(run.error.unwrap().contains("fixture"));
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .findings
            .is_empty()
    );
}

#[tokio::test]
async fn cancellation_and_a_changed_scenario_never_yield_a_pass() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Blocked {
        started: started.clone(),
        release: release.clone(),
    })));
    // One live run per project.
    let first = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("the runner started");
    let second = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap_err();
    assert!(matches!(second, CoreError::Invalid(_)), "{second:?}");
    let cancelled = core
        .crew_counterexample_cancel(&project, &first.id)
        .unwrap();
    assert_eq!(cancelled.status, RunStatus::Cancelled);
    let after = wait_run(&core, &project, &first.id).await;
    assert_eq!(after.status, RunStatus::Cancelled);
    assert!(after.report.is_none());
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .findings
            .is_empty()
    );
    // A finished run cannot be cancelled; a fresh run whose scenario changes is stale.
    let second_started = Arc::new(Notify::new());
    let second_release = Arc::new(Notify::new());
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Blocked {
        started: second_started.clone(),
        release: second_release.clone(),
    })));
    let stale_run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), second_started.notified())
        .await
        .expect("the runner started again");
    let mut revised_spec = spec();
    revised_spec.cache = ScenarioCache::Warm;
    core.crew_counterexample_revise(
        &project,
        &scenario.id,
        ScenarioRevise {
            title: "Switching reviews keeps the detail".into(),
            spec: revised_spec,
            digest: scenario.digest.clone(),
        },
    )
    .unwrap();
    second_release.notify_one();
    let stale = wait_run(&core, &project, &stale_run.id).await;
    assert_eq!(stale.status, RunStatus::Stale);
    assert!(stale.report.is_none());
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .findings
            .is_empty()
    );
    // Retiring the scenario while a run is in flight also makes that run stale, never a finding.
    let retiring = create(&core, &project);
    let retire_started = Arc::new(Notify::new());
    let retire_release = Arc::new(Notify::new());
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Blocked {
        started: retire_started.clone(),
        release: retire_release.clone(),
    })));
    let retire_run = core
        .crew_counterexample_start(&project, &retiring.id, start_body(&retiring, None))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), retire_started.notified())
        .await
        .expect("the retiring run started");
    core.crew_counterexample_retire(
        &project,
        &retiring.id,
        ScenarioDecision {
            digest: retiring.digest.clone(),
        },
    )
    .unwrap();
    retire_release.notify_one();
    let retired_run = wait_run(&core, &project, &retire_run.id).await;
    assert_eq!(retired_run.status, RunStatus::Stale);
    assert!(retired_run.report.is_none());
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .findings
            .is_empty()
    );
    assert!(matches!(
        core.crew_counterexample_cancel(&project, &stale_run.id),
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn a_draft_scenario_runs_only_after_acceptance_and_a_retired_one_never_runs() {
    let (_dir, core, project) = setup();
    let draft = core
        .crew_counterexample_create(&project, draft("Draft check"), false)
        .unwrap();
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Pass)));
    // A draft is provisional: it needs a person's acceptance before it can run.
    assert!(matches!(
        core.crew_counterexample_start(&project, &draft.id, start_body(&draft, None))
            .await,
        Err(CoreError::Invalid(_))
    ));
    let accepted = core
        .crew_counterexample_accept(
            &project,
            &draft.id,
            ScenarioDecision {
                digest: draft.digest.clone(),
            },
        )
        .unwrap();
    assert_eq!(accepted.status, orbyn_contracts::ScenarioStatus::Active);
    let run = core
        .crew_counterexample_start(&project, &draft.id, start_body(&accepted, None))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &run.id).await.status,
        RunStatus::Passed
    );
    // A retired scenario cannot run until it is revised or recreated.
    let retired = core
        .crew_counterexample_retire(
            &project,
            &draft.id,
            ScenarioDecision {
                digest: draft.digest.clone(),
            },
        )
        .unwrap();
    assert_eq!(retired.status, orbyn_contracts::ScenarioStatus::Retired);
    assert!(matches!(
        core.crew_counterexample_start(&project, &draft.id, start_body(&retired, None))
            .await,
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn a_malformed_runner_observation_is_inconclusive_and_never_persists_raw_prose() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::RawText)));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Inconclusive);
    let report = run.report.as_ref().expect("a report");
    assert_eq!(report.confidence, orbyn_contracts::Confidence::Inconclusive);
    assert!(report.reduced.is_none());
    assert!(
        report
            .results
            .iter()
            .all(|result| result.outcome == ScheduleOutcome::Inconclusive),
        "every schedule is refused before judging"
    );
    assert!(
        report.results.iter().any(|result| result
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("not part of the scenario"))),
        "{:?}",
        report.results.first().map(|result| &result.reason)
    );
    assert!(report.results.iter().all(|result| result.samples == 0));
    // A rejected observation never becomes a finding or a thread event, and the raw prose never
    // reaches the Local project view.
    let view = core.crew_counterexample_project(&project).await.unwrap();
    assert!(view.findings.is_empty());
    let serialized = serde_json::to_string(&view).unwrap();
    assert!(!serialized.contains("raw repository prose"), "{serialized}");
    assert!(!serialized.contains("must never be stored"), "{serialized}");
}

#[tokio::test]
async fn a_verified_finding_allows_a_new_record_and_an_active_recurrence_keeps_its_attempts() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Mismatch)));
    let first_run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &first_run.id).await.status,
        RunStatus::Failed
    );
    let first = core
        .crew_counterexample_project(&project)
        .await
        .unwrap()
        .findings
        .remove(0);
    core.crew_counterexample_assign_repair(
        &project,
        &first.id,
        AssignRepairRequest {
            owner_bot_id: "builder".into(),
            verifier_bot_id: Some("reviewer".into()),
            note: None,
        },
    )
    .unwrap();
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Pass)));
    let passing = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let passing = wait_run(&core, &project, &passing.id).await;
    assert_eq!(passing.status, RunStatus::Passed);
    let verified = core
        .crew_counterexample_verify_finding(
            &project,
            &first.id,
            FindingVerdict {
                digest: first.digest.clone(),
                passed: true,
                run_id: Some(passing.id.clone()),
                variation_run_id: None,
                note: None,
            },
        )
        .unwrap();
    assert_eq!(verified.state, FindingState::Verified);

    // The defect recurs after the finding was verified: a new open record is created for the
    // same scenario version and digest.
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Mismatch)));
    let again = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &again.id).await.status,
        RunStatus::Failed
    );
    let findings = core
        .crew_counterexample_project(&project)
        .await
        .unwrap()
        .findings;
    assert_eq!(findings.len(), 2);
    let recurrence = findings
        .iter()
        .find(|finding| finding.state == FindingState::Open)
        .expect("a new open finding");
    assert_eq!(recurrence.digest, first.digest);
    assert_eq!(recurrence.attempts, 0);

    // While the recurrence is active, another failing run does not add a third record or reset
    // its attempts (the newest finding for the digest is the active one).
    core.crew_counterexample_assign_repair(
        &project,
        &recurrence.id,
        AssignRepairRequest {
            owner_bot_id: "builder".into(),
            verifier_bot_id: Some("reviewer".into()),
            note: None,
        },
    )
    .unwrap();
    let failed_once = core
        .crew_counterexample_verify_finding(
            &project,
            &recurrence.id,
            FindingVerdict {
                digest: recurrence.digest.clone(),
                passed: false,
                run_id: None,
                variation_run_id: None,
                note: Some("Still fails.".into()),
            },
        )
        .unwrap();
    assert_eq!(failed_once.attempts, 1);
    let third = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &third.id).await.status,
        RunStatus::Failed
    );
    let findings = core
        .crew_counterexample_project(&project)
        .await
        .unwrap()
        .findings;
    assert_eq!(findings.len(), 2, "an active recurrence keeps its record");
    let still = findings
        .iter()
        .find(|finding| finding.id == recurrence.id)
        .expect("the same active finding");
    assert_eq!(still.attempts, 1);
    assert_eq!(still.state, FindingState::Assigned);
}
