//! Round-4 hardening regression: dismissing an escalated finding stops its waiting Crew task.
use orbyn_contracts::{FindingDecision, FindingState, FindingVerdict};

use super::test_support::{
    crew_task, finding, repair_assignment, save_team_profile, stub_core, trusted_project,
};
use crate::error::CoreError;
use crate::testing::TempDir;

#[tokio::test]
async fn dismissing_an_escalated_finding_stops_its_linked_waiting_task() {
    let dir = TempDir::new();
    let core = stub_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "dismiss-stop");
    save_team_profile(&core, &project).await;
    let task_id = crew_task(&core, &thread.id, "Repair the reviews identity mismatch");
    let row = finding(
        &project,
        Some(&thread.id),
        FindingState::Assigned,
        Some(repair_assignment("builder", "reviewer", Some(&task_id))),
        0,
        "find-dismiss-stop",
    );
    core.store.counterexample_insert_finding(&row).unwrap();
    // Escalation moves the linked task to the person's queue.
    for _ in 0..2 {
        core.crew_counterexample_verify_finding(
            &project,
            "find-dismiss-stop",
            FindingVerdict {
                digest: "digest-find-dismiss-stop".into(),
                passed: false,
                run_id: None,
                note: None,
            },
        )
        .unwrap();
    }
    let escalated = core
        .crew_counterexample_finding(&project, "find-dismiss-stop")
        .unwrap();
    assert_eq!(escalated.state, FindingState::Escalated);
    assert_eq!(
        core.store.crew_task(&task_id).unwrap().unwrap().state,
        "needs_person"
    );
    let dismissed = core
        .crew_counterexample_dismiss_finding(
            &project,
            "find-dismiss-stop",
            FindingDecision {
                digest: escalated.digest.clone(),
                reason: Some("Stop this repair.".into()),
            },
        )
        .unwrap();
    assert_eq!(dismissed.state, FindingState::Dismissed);
    assert_eq!(
        core.store.crew_task(&task_id).unwrap().unwrap().state,
        "stopped"
    );
    // The assignment is not re-authorised automatically.
    assert!(
        core.crew_needs_you()
            .unwrap()
            .items
            .iter()
            .all(|item| item.id != task_id)
    );
}

#[tokio::test]
async fn a_person_deletes_a_dismissed_finding_and_not_a_missing_one() {
    let dir = TempDir::new();
    let core = stub_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "delete-finding");
    let row = finding(
        &project,
        Some(&thread.id),
        FindingState::Dismissed,
        Some(repair_assignment("builder", "reviewer", None)),
        0,
        "find-delete",
    );
    core.store.counterexample_insert_finding(&row).unwrap();
    core.crew_counterexample_delete_finding(&project, "find-delete")
        .unwrap();
    assert!(matches!(
        core.crew_counterexample_delete_finding(&project, "find-delete"),
        Err(CoreError::NotFound(_))
    ));
}
