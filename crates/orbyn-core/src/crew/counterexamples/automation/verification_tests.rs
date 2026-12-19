//! Verification and bounded-loop tests for automatic finding repair.

use orbyn_contracts::{Confidence, FindingState, NeedsYouKind, RepairAssignment, RunStatus};

use super::automation_tests::{
    finding_of, has_pending_batches, session_plan_has_steps, setup_team, start_body, wait_run,
    wait_until,
};
use super::test_support::{VerifyRunner, plain_core, scenario_draft, trusted_project};
use crate::testing::TempDir;

#[tokio::test]
async fn base_pass_with_only_unseen_variation_failing_fails_verification() {
    let dir = TempDir::new();
    let (core, project, thread) = setup_team(&dir).await;
    let runner = VerifyRunner::new(false, "verify-digest");
    core.set_counterexample_runner_for_test(Some(runner.clone()));
    let scenario = core
        .crew_counterexample_create(
            &project,
            scenario_draft("Switching reviews keeps the detail", None, None),
            true,
        )
        .unwrap();
    let started = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, &thread.id))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &started.id).await.status,
        RunStatus::Failed
    );
    runner.set_pass(true);
    runner.set_fail_unseen(true);
    wait_until(
        || {
            finding_of(&core, &project)
                .verification
                .as_ref()
                .is_some_and(|verification| !verification.passed)
        },
        "the failing unseen variation verdict",
    )
    .await;
    let finding = finding_of(&core, &project);
    assert_ne!(finding.state, FindingState::Verified, "{finding:?}");
    let verification = finding.verification.clone().expect("a verification record");
    let base = core
        .crew_counterexample_run(&project, verification.run_id.as_deref().unwrap())
        .unwrap();
    let variation = core
        .crew_counterexample_run(&project, verification.variation_run_id.as_deref().unwrap())
        .unwrap();
    assert_eq!(base.status, RunStatus::Passed);
    assert_eq!(variation.status, RunStatus::Failed);
    assert_eq!(
        base.report.unwrap().confidence,
        Confidence::Unstable,
        "two disagreeing observations are not Repeatable"
    );
    assert_eq!(
        variation.report.unwrap().confidence,
        Confidence::Unstable,
        "two disagreeing observations are not Repeatable"
    );
    core.runs.shutdown().await;
}

#[tokio::test]
async fn blocked_verification_escalates_with_a_needs_you_row_and_clears_the_claim() {
    let dir = TempDir::new();
    let core = plain_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "blocked");
    let runner = VerifyRunner::new(false, "verify-digest");
    core.set_counterexample_runner_for_test(Some(runner));
    let scenario = core
        .crew_counterexample_create(
            &project,
            scenario_draft("Switching reviews keeps the detail", None, None),
            true,
        )
        .unwrap();
    let started = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, &thread.id))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &started.id).await.status,
        RunStatus::Failed
    );
    let finding = finding_of(&core, &project);
    let finding_id = finding.id.clone();
    let owner_task = "task-owner-blocked";
    let verifier_task = "task-verifier-blocked";
    let assigned = core
        .store
        .counterexample_transition_finding(&project, &finding.id, "test-blocked", |row| {
            row.assignment = Some(RepairAssignment {
                owner_bot_id: "builder".into(),
                verifier_bot_id: Some("reviewer".into()),
                task_id: Some(owner_task.into()),
                verifier_task_id: Some(verifier_task.into()),
                verification_started: false,
                note: None,
                assigned_at: "2026-01-01T00:00:00Z".into(),
            });
            row.state = FindingState::Verifying;
            Ok(())
        })
        .unwrap();
    // The runner is unavailable after the verifier task settled.
    core.set_counterexample_runner_for_test(None);
    core.counterexample_verify_with_runs(&assigned, verifier_task)
        .await
        .unwrap();
    let escalations = core.store.counterexample_escalated_findings().unwrap();
    assert!(
        escalations.iter().any(|finding| finding.id == finding_id),
        "{escalations:?}"
    );
    let finding = finding_of(&core, &project);
    assert_eq!(finding.state, FindingState::Escalated, "{finding:?}");
    let assignment = finding.assignment.expect("an assignment");
    assert!(assignment.verifier_task_id.is_none(), "{assignment:?}");
    assert!(!assignment.verification_started, "{assignment:?}");
    let needs = core.crew_needs_you().unwrap();
    let item = needs
        .items
        .iter()
        .find(|item| item.id == owner_task)
        .expect("a needs-you row for the unverified finding");
    assert!(
        matches!(item.kind, NeedsYouKind::TaskNeedsPerson),
        "{item:?}"
    );
    assert!(!item.dismissible);
    assert_eq!(item.project_id.as_deref(), Some(project.as_str()));
    assert_eq!(item.thread_id.as_deref(), Some(thread.id.as_str()));
    core.runs.shutdown().await;
}

#[tokio::test]
async fn automatic_loop_dispatches_owner_then_verifier_and_escalates_to_need_you_at_the_limit() {
    let dir = TempDir::new();
    let (core, project, thread) = setup_team(&dir).await;
    let runner = VerifyRunner::new(false, "verify-digest");
    core.set_counterexample_runner_for_test(Some(runner));
    let scenario = core
        .crew_counterexample_create(
            &project,
            scenario_draft("Switching reviews keeps the detail", None, None),
            true,
        )
        .unwrap();
    let started = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, &thread.id))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &started.id).await.status,
        RunStatus::Failed
    );
    // A repeatable failure creates the finding and automatically dispatches one repair owner and
    // a different independent verifier from the Ready roster.
    wait_until(
        || {
            let finding = finding_of(&core, &project);
            finding.state == FindingState::Assigned
                && finding.assignment.as_ref().is_some_and(|a| {
                    a.task_id.is_some()
                        && a.owner_bot_id == "builder"
                        && a.verifier_bot_id.as_deref() == Some("reviewer")
                        && a.verifier_task_id.is_none()
                })
        },
        "the automatic repair dispatch",
    )
    .await;
    let first_owner_task = finding_of(&core, &project)
        .assignment
        .unwrap()
        .task_id
        .unwrap();
    wait_until(
        || {
            let finding = finding_of(&core, &project);
            finding.state == FindingState::Verifying
                && finding
                    .assignment
                    .as_ref()
                    .is_some_and(|a| a.verifier_task_id.is_some())
        },
        "the verifier bot dispatch",
    )
    .await;
    let first_verifier_task = finding_of(&core, &project)
        .assignment
        .unwrap()
        .verifier_task_id
        .unwrap();
    assert_ne!(first_owner_task, first_verifier_task);
    let bots = core.crew_thread_bots(&thread.id).unwrap();
    assert!(bots.bots.iter().any(|b| b.bot_id == "builder"), "{bots:?}");
    assert!(bots.bots.iter().any(|b| b.bot_id == "reviewer"), "{bots:?}");

    // The verifier task settles, the fresh runs fail, and before the limit the same owner gets
    // exactly one new bounded repair cycle.
    wait_until(
        || {
            let finding = finding_of(&core, &project);
            finding.state == FindingState::Assigned
                && finding.attempts == 1
                && finding
                    .assignment
                    .as_ref()
                    .is_some_and(|a| a.task_id.is_some() && a.verifier_task_id.is_none())
        },
        "the first failed verification and redispatch",
    )
    .await;
    let second_owner_task = finding_of(&core, &project)
        .assignment
        .unwrap()
        .task_id
        .unwrap();
    assert_ne!(first_owner_task, second_owner_task);
    wait_until(
        || {
            let finding = finding_of(&core, &project);
            finding.state == FindingState::Verifying && finding.attempts == 1
        },
        "the second verifier dispatch",
    )
    .await;
    let second_verifier_task = finding_of(&core, &project)
        .assignment
        .unwrap()
        .verifier_task_id
        .unwrap();
    assert_ne!(first_verifier_task, second_verifier_task);
    wait_until(
        || {
            let finding = finding_of(&core, &project);
            finding.state == FindingState::Escalated && finding.attempts == 2
        },
        "the loop-guard escalation",
    )
    .await;
    let escalated = finding_of(&core, &project);
    let assignment = escalated.assignment.clone().unwrap();
    // The channel-delegated repair task (not a Crew task row) is an Inbox row for the person.
    let needs = core.crew_needs_you().unwrap();
    let item = needs
        .items
        .iter()
        .find(|item| item.id == assignment.task_id.clone().unwrap())
        .expect("the escalated channel repair should be in needs-you");
    assert!(
        matches!(item.kind, NeedsYouKind::TaskNeedsPerson),
        "{item:?}"
    );
    assert!(!item.dismissible);
    assert_eq!(item.project_id.as_deref(), Some(project.as_str()));
    assert_eq!(item.thread_id.as_deref(), Some(thread.id.as_str()));
    assert_eq!(item.checks_undecided, Some(true));
    assert!(
        item.reason
            .as_deref()
            .is_some_and(|reason| reason.contains("still failed")),
        "{item:?}"
    );
    // Nothing loops after escalation: the finding stays escalated with the same final cycle and
    // no policy was written.
    assert_eq!(
        assignment.task_id.as_deref(),
        Some(second_owner_task.as_str())
    );
    assert_eq!(
        assignment.verifier_task_id.as_deref(),
        Some(second_verifier_task.as_str())
    );
    for _ in 0..1000 {
        tokio::task::yield_now().await;
    }
    let settled = finding_of(&core, &project);
    assert_eq!(settled.state, FindingState::Escalated);
    assert_eq!(settled.attempts, 2);
    assert_eq!(settled.assignment, Some(assignment.clone()));
    assert!(
        core.crew_decisions_project(&project)
            .unwrap()
            .decisions
            .is_empty()
    );
    assert!(!has_pending_batches(&core, &thread.id));
    assert!(!session_plan_has_steps(&core, &thread.id));
    core.runs.shutdown().await;
}

#[tokio::test]
async fn failed_redispatch_after_clearing_ids_escalates_with_a_needs_you_row() {
    let dir = TempDir::new();
    let core = plain_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "redispatch-blocked");
    let runner = VerifyRunner::new(false, "verify-digest");
    core.set_counterexample_runner_for_test(Some(runner));
    let scenario = core
        .crew_counterexample_create(
            &project,
            scenario_draft("Switching reviews keeps the detail", None, None),
            true,
        )
        .unwrap();
    let started = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, &thread.id))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &started.id).await.status,
        RunStatus::Failed
    );
    let finding = finding_of(&core, &project);
    core.store
        .counterexample_transition_finding(&project, &finding.id, "test-cleared", |row| {
            row.assignment = Some(RepairAssignment {
                owner_bot_id: "builder".into(),
                verifier_bot_id: Some("reviewer".into()),
                task_id: None,
                verifier_task_id: None,
                verification_started: false,
                note: None,
                assigned_at: "2026-01-01T00:00:00Z".into(),
            });
            row.state = FindingState::Assigned;
            Ok(())
        })
        .unwrap();
    let redeployed = core
        .counterexample_redispatch_owner(&project, &finding.id, Some("task-previous".into()), None)
        .await;
    assert!(redeployed.is_err(), "{redeployed:?}");
    let escalated = finding_of(&core, &project);
    assert_eq!(escalated.state, FindingState::Escalated, "{escalated:?}");
    let assignment = escalated.assignment.expect("an assignment");
    assert_eq!(assignment.task_id.as_deref(), Some("task-previous"));
    let needs = core.crew_needs_you().unwrap();
    let item = needs
        .items
        .iter()
        .find(|item| item.id == "task-previous")
        .expect("a needs-you row for the failed redispatch");
    assert!(
        matches!(item.kind, NeedsYouKind::TaskNeedsPerson),
        "{item:?}"
    );
    assert!(!item.dismissible);
    assert_eq!(item.project_id.as_deref(), Some(project.as_str()));
    assert_eq!(item.thread_id.as_deref(), Some(thread.id.as_str()));
    core.runs.shutdown().await;
}
