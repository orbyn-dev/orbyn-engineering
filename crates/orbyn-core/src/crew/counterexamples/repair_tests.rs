//! Repair dispatch and escalation: one Person-assigned owner is routed through the existing Crew
//! delegation path; a second failed verification escalates to needs-you (or wakes the Chief
//! thread) and never loops.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    AgUiEvent, AssignRepairRequest, FindingState, FindingVerdict, NeedsYouKind, WorkspaceSetup,
};
use serde_json::{Value, json};

use super::test_support::{
    binding, crew_task, finding, repair_assignment, save_team_profile, stub_core, trusted_project,
};
use crate::Core;
use crate::error::CoreError;
use crate::testing::TempDir;
use crate::tools::mcp::McpBinding;

const TOOL: &str = "crew_counterexample_dispatch";

fn verify(digest: &str) -> FindingVerdict {
    FindingVerdict {
        digest: digest.to_owned(),
        passed: false,
        run_id: None,
        variation_run_id: None,
        note: None,
    }
}

async fn call(core: &Arc<Core>, binding: &McpBinding, args: &Value) -> (Value, bool) {
    let (text, failed) = core.crew_tool_text(binding, TOOL, args).await;
    (
        serde_json::from_str(&text).unwrap_or_else(|_| json!(text)),
        failed,
    )
}

fn error_message(reply: &Value) -> String {
    reply["message"].as_str().unwrap_or_default().to_owned()
}

fn insert_finding(core: &Arc<Core>, project: &str, value: &orbyn_contracts::CounterexampleFinding) {
    let mut row = value.clone();
    row.project_id = project.to_owned();
    core.store.counterexample_insert_finding(&row).unwrap();
}

async fn wait_event_contains(core: &Arc<Core>, thread_id: &str, marker: &str) -> bool {
    for _ in 0..300 {
        if let Ok(events) = core.store.events_after(thread_id, 0, 200)
            && events.iter().any(|row| match &row.event {
                AgUiEvent::TextMessageContent { delta, .. } => delta.contains(marker),
                AgUiEvent::Custom { value, .. } => value.to_string().contains(marker),
                _ => false,
            })
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

async fn wait_bot_result(core: &Arc<Core>, thread_id: &str, task_id: &str) -> Value {
    for _ in 0..300 {
        if let Ok(events) = core.store.events_after(thread_id, 0, 200)
            && let Some(value) = events.iter().find_map(|row| match &row.event {
                AgUiEvent::Custom { name, value }
                    if name == "crew.bot_result" && value["taskId"] == task_id =>
                {
                    Some(value.clone())
                }
                _ => None,
            })
        {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the repair bot result never reached the Chief thread");
}

#[tokio::test]
async fn dispatch_routes_one_task_to_the_assigned_owner_and_records_the_task_id() {
    let dir = TempDir::new();
    let core = stub_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "repair-dispatch");
    save_team_profile(&core, &project).await;
    let library = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(library.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    insert_finding(
        &core,
        &project,
        &finding(
            &project,
            Some(&thread.id),
            FindingState::Assigned,
            Some(repair_assignment("builder", "reviewer", None)),
            0,
            "find-dispatch",
        ),
    );
    let binding = binding(&thread, "run-cos-dispatch");
    let (reply, failed) = call(&core, &binding, &json!({ "finding_id": "find-dispatch" })).await;
    assert!(!failed, "{reply}");
    assert_eq!(reply["dispatched"], true);
    assert_eq!(reply["owner_bot_id"], "builder");
    assert_eq!(reply["verifier_bot_id"], "reviewer");
    assert_eq!(reply["state"], "assigned");
    let task_id = reply["task_id"].as_str().unwrap().to_owned();
    assert!(task_id.starts_with("task-"), "{task_id}");

    let stored = core
        .crew_counterexample_finding(&project, "find-dispatch")
        .unwrap();
    assert_eq!(stored.state, FindingState::Assigned);
    let assignment = stored.assignment.as_ref().unwrap();
    assert_eq!(assignment.owner_bot_id, "builder");
    assert_eq!(assignment.verifier_bot_id.as_deref(), Some("reviewer"));
    assert_eq!(assignment.task_id.as_deref(), Some(task_id.as_str()));

    // Exactly one bot session was queued: the owner, never the verifier.
    let bots = core.crew_thread_bots(&thread.id).unwrap();
    assert_eq!(
        bots.bots
            .iter()
            .filter(|bot| bot.bot_id == "builder")
            .count(),
        1,
        "{bots:?}"
    );
    assert!(
        !bots.bots.iter().any(|bot| bot.bot_id == "reviewer"),
        "{bots:?}"
    );

    // The bot's result reaches the Chief thread with the recorded task id.
    let result = wait_bot_result(&core, &thread.id, &task_id).await;
    assert_eq!(result["botId"], "builder");
    assert_eq!(result["taskId"], task_id);

    // A second dispatch of the same assignment is refused and queues nothing.
    let (again, failed) = call(&core, &binding, &json!({ "finding_id": "find-dispatch" })).await;
    assert!(failed, "{again}");
    assert!(error_message(&again).contains("already"), "{again}");
    let bots = core.crew_thread_bots(&thread.id).unwrap();
    assert_eq!(
        bots.bots
            .iter()
            .filter(|bot| bot.bot_id == "builder")
            .count(),
        1
    );
    core.runs.shutdown().await;
}

#[tokio::test]
async fn dispatch_refuses_missing_conflicting_or_escalated_assignments() {
    let dir = TempDir::new();
    let core = stub_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "repair-refuse");
    save_team_profile(&core, &project).await;
    let binding = binding(&thread, "run-cos-refuse");

    insert_finding(
        &core,
        &project,
        &finding(
            &project,
            Some(&thread.id),
            FindingState::Open,
            None,
            0,
            "find-unassigned",
        ),
    );
    insert_finding(
        &core,
        &project,
        &finding(
            &project,
            Some(&thread.id),
            FindingState::Assigned,
            Some(repair_assignment("builder", "builder", None)),
            0,
            "find-same",
        ),
    );
    insert_finding(
        &core,
        &project,
        &finding(
            &project,
            Some(&thread.id),
            FindingState::Assigned,
            Some(repair_assignment("ghost", "reviewer", None)),
            0,
            "find-ghost",
        ),
    );
    insert_finding(
        &core,
        &project,
        &finding(
            &project,
            Some(&thread.id),
            FindingState::Assigned,
            Some(repair_assignment("builder", "missing-verifier", None)),
            0,
            "find-no-verifier",
        ),
    );
    insert_finding(
        &core,
        &project,
        &finding(
            &project,
            Some(&thread.id),
            FindingState::Escalated,
            Some(repair_assignment("builder", "reviewer", Some("task-old"))),
            2,
            "find-escalated",
        ),
    );
    insert_finding(
        &core,
        &project,
        &finding(
            &project,
            Some("another-thread"),
            FindingState::Assigned,
            Some(repair_assignment("builder", "reviewer", None)),
            0,
            "find-elsewhere",
        ),
    );

    for (id, expected) in [
        ("find-unassigned", "assign"),
        ("find-same", "different"),
        ("find-ghost", "enabled specialist"),
        ("find-no-verifier", "enabled specialist"),
        ("find-escalated", "person"),
        ("find-elsewhere", "conversation"),
        ("no-such-finding", "finding"),
    ] {
        let (reply, failed) = call(&core, &binding, &json!({ "finding_id": id })).await;
        assert!(failed, "{id}: {reply}");
        assert!(
            error_message(&reply).to_lowercase().contains(expected)
                || error_message(&reply).to_lowercase().contains("not found"),
            "{id}: expected '{expected}' in {reply}"
        );
    }
    // Extra arguments are refused rather than silently ignored.
    let (reply, failed) = call(
        &core,
        &binding,
        &json!({ "finding_id": "find-unassigned", "owner": "builder" }),
    )
    .await;
    assert!(failed, "{reply}");
    assert!(error_message(&reply).contains("not an argument"), "{reply}");

    // None of the refusals queued a bot session.
    let bots = core.crew_thread_bots(&thread.id).unwrap();
    assert!(bots.bots.is_empty(), "{bots:?}");
}

#[tokio::test]
async fn second_failed_verification_escalates_the_linked_crew_task_to_needs_you_without_looping() {
    let dir = TempDir::new();
    let core = stub_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "repair-escalate");
    save_team_profile(&core, &project).await;
    let task_id = crew_task(&core, &thread.id, "Repair the reviews identity mismatch");
    insert_finding(
        &core,
        &project,
        &finding(
            &project,
            Some(&thread.id),
            FindingState::Assigned,
            Some(repair_assignment("builder", "reviewer", Some(&task_id))),
            0,
            "find-linked",
        ),
    );

    // First failed verification: back to the owner, no needs-you item yet.
    let first = core
        .crew_counterexample_verify_finding(&project, "find-linked", verify("digest-find-linked"))
        .unwrap();
    assert_eq!(first.state, FindingState::Assigned);
    assert_eq!(first.attempts, 1);
    assert_eq!(
        core.store.crew_task(&task_id).unwrap().unwrap().state,
        "verifying"
    );
    assert!(
        !core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .any(|item| item.id == task_id)
    );

    // Second failed verification: escalate once, move the linked task to needs_person.
    let second = core
        .crew_counterexample_verify_finding(&project, "find-linked", verify("digest-find-linked"))
        .unwrap();
    assert_eq!(second.state, FindingState::Escalated);
    assert_eq!(second.attempts, 2);
    assert_eq!(
        core.store.crew_task(&task_id).unwrap().unwrap().state,
        "needs_person"
    );
    let needs = core.crew_needs_you().unwrap();
    let item = needs
        .items
        .iter()
        .find(|item| item.id == task_id)
        .expect("the escalated repair task should be in needs-you");
    assert!(
        matches!(item.kind, NeedsYouKind::TaskNeedsPerson),
        "{item:?}"
    );
    assert_eq!(item.project_id.as_deref(), Some(project.as_str()));
    assert_eq!(item.thread_id.as_deref(), Some(thread.id.as_str()));
    assert!(
        !item.dismissible,
        "a person answers it, it is not dismissible"
    );
    assert!(
        item.name
            .as_deref()
            .is_some_and(|name| name.contains("Repair the reviews identity mismatch")),
        "{item:?}"
    );

    // A third verification is refused and writes nothing: no loop, no second task.
    let third = core
        .crew_counterexample_verify_finding(&project, "find-linked", verify("digest-find-linked"))
        .unwrap_err();
    assert!(matches!(third, CoreError::Invalid(_)), "{third:?}");
    let unchanged = core
        .crew_counterexample_finding(&project, "find-linked")
        .unwrap();
    assert_eq!(unchanged.state, FindingState::Escalated);
    assert_eq!(unchanged.attempts, 2);
    let again = core.crew_needs_you().unwrap();
    assert_eq!(
        again.items.iter().filter(|item| item.id == task_id).count(),
        1
    );
    // Escalation wrote no policy.
    assert!(
        core.crew_decisions_project(&project)
            .unwrap()
            .decisions
            .is_empty()
    );

    // The person can authorize another bounded cycle; attempts reset and the old task link clears.
    let reassigned = core
        .crew_counterexample_assign_repair(
            &project,
            "find-linked",
            AssignRepairRequest {
                owner_bot_id: "builder".into(),
                verifier_bot_id: Some("reviewer".into()),
                note: Some("Try the other approach.".into()),
            },
        )
        .unwrap();
    assert_eq!(reassigned.state, FindingState::Assigned);
    assert_eq!(reassigned.attempts, 0);
    assert_eq!(reassigned.assignment.as_ref().unwrap().task_id, None);
    // The superseded repair task is stopped, so the needs-you inbox no longer keeps a
    // non-dismissible row for an owner the person replaced.
    assert_eq!(
        core.store.crew_task(&task_id).unwrap().unwrap().state,
        "stopped"
    );
    assert!(
        !core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .any(|item| item.id == task_id),
        "the superseded repair should leave needs-you"
    );

    // Re-assignment is refused while a dispatched task is still linked.
    insert_finding(
        &core,
        &project,
        &finding(
            &project,
            Some(&thread.id),
            FindingState::Assigned,
            Some(repair_assignment("builder", "reviewer", Some(&task_id))),
            0,
            "find-busy",
        ),
    );
    let refused = core
        .crew_counterexample_assign_repair(
            &project,
            "find-busy",
            AssignRepairRequest {
                owner_bot_id: "reviewer".into(),
                verifier_bot_id: Some("builder".into()),
                note: None,
            },
        )
        .unwrap_err();
    assert!(matches!(refused, CoreError::Invalid(_)), "{refused:?}");
}

#[tokio::test]
async fn escalation_without_a_crew_task_wakes_the_chief_thread_and_writes_no_task_or_policy() {
    let dir = TempDir::new();
    let core = stub_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "repair-note");
    save_team_profile(&core, &project).await;
    // A workspace lets the note's run be admitted, so the note reaches the thread events.
    let library = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(library.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    insert_finding(
        &core,
        &project,
        &finding(
            &project,
            Some(&thread.id),
            FindingState::Assigned,
            Some(repair_assignment(
                "builder",
                "reviewer",
                Some("task-channel-bot"),
            )),
            0,
            "find-note",
        ),
    );
    let first = core
        .crew_counterexample_verify_finding(&project, "find-note", verify("digest-find-note"))
        .unwrap();
    assert_eq!(first.state, FindingState::Assigned);
    let second = core
        .crew_counterexample_verify_finding(&project, "find-note", verify("digest-find-note"))
        .unwrap();
    assert_eq!(second.state, FindingState::Escalated);

    // A channel-delegated bot task is not a Crew task row: no fake task is created for it.
    assert!(
        core.store
            .crew_task("task-channel-bot")
            .ok()
            .flatten()
            .is_none()
    );
    // The channel-delegated repair task is not a Crew task row, so it has no task_needs_person
    // item of its own; the escalated finding surfaces one Inbox row for that channel task with the
    // finding's title, reason and Chief thread, and it is answered by re-assigning or dismissing.
    let needs = core.crew_needs_you().unwrap();
    let item = needs
        .items
        .iter()
        .find(|item| item.id == "task-channel-bot")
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
        item.name
            .as_deref()
            .is_some_and(|name| name.contains("Switching reviews keeps the detail")),
        "{item:?}"
    );
    assert!(
        item.reason
            .as_deref()
            .is_some_and(|reason| reason.contains("still failed")),
        "{item:?}"
    );
    assert!(
        !needs.items.iter().any(|item| item.id == "find-note"),
        "the finding id itself is never a needs-you id"
    );
    // The Chief thread is also woken with a bounded escalation note.
    assert!(
        wait_event_contains(
            &core,
            &thread.id,
            "<crew-counterexample-escalated finding=\"find-note\""
        )
        .await,
        "the escalation note should reach the Chief thread"
    );
    assert!(
        core.crew_decisions_project(&project)
            .unwrap()
            .decisions
            .is_empty()
    );
    core.runs.shutdown().await;
}
