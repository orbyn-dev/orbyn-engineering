//! Held task read model: a crash-loop `needs_person` task is exposed as `shared_tasks[].state`,
//! its worker stays in attention with an honest held label, and a manual resume clears it so the
//! held queued prompt can suppress and then restore its own Resume without a new contract field.

use super::restore::fixture;
use crate::crew::goal::CrewGoalStore;

#[tokio::test]
async fn held_needs_person_task_reads_held_and_clears_after_manual_resume() {
    let f = fixture().await;
    let (task, _) =
        f.w.core
            .store
            .crew_task_for_worker(&f.worker)
            .unwrap()
            .expect("the attempt has a crew task");
    // Crash-loop hold: the interrupted attempt stays visible and the task now needs a person.
    f.w.core
        .store
        .mark_crew_goal_attempt(
            &f.w.lead,
            &task.id,
            "interrupted",
            Some("The service restarted before this run finished."),
        )
        .unwrap();
    f.w.core
        .store
        .move_crew_task(&task.id, "needs_person", None)
        .unwrap();

    let view = f.w.core.crew_thread_session(&f.w.lead).await.unwrap();
    let shared = view
        .shared_tasks
        .iter()
        .find(|step| step.id == "T-controls")
        .expect("the controls step");
    assert_eq!(shared.state, "needs_person");
    let attempt = shared
        .attempts
        .iter()
        .find(|attempt| attempt.task_id == task.id)
        .expect("the interrupted attempt");
    assert_eq!(attempt.state, "interrupted");
    let worker = view
        .workers
        .iter()
        .find(|worker| worker.worker_thread_id.as_deref() == Some(f.worker.as_str()))
        .expect("the held worker");
    assert_eq!(worker.group, "attention");
    assert_eq!(
        worker.status_label,
        "Needs person · automatic resume paused"
    );
    assert_eq!(worker.task_id.as_deref(), Some(task.id.as_str()));

    // Manual resume clears the hold: the task is live again, no shared task reads needs_person,
    // and the worker returns to its ordinary interrupted reading (old behavior, prompt Resume
    // available again). The interrupted attempt itself is kept until the resumed turn reports.
    f.w.core
        .store
        .move_crew_task(&task.id, "running", None)
        .unwrap();
    let view = f.w.core.crew_thread_session(&f.w.lead).await.unwrap();
    assert!(
        view.shared_tasks
            .iter()
            .all(|step| step.state != "needs_person"),
        "a resumed task is no longer held: {:?}",
        view.shared_tasks
    );
    let shared = view
        .shared_tasks
        .iter()
        .find(|step| step.id == "T-controls")
        .expect("the controls step");
    assert_eq!(shared.state, "pending");
    let worker = view
        .workers
        .iter()
        .find(|worker| worker.worker_thread_id.as_deref() == Some(f.worker.as_str()))
        .expect("the resumed worker");
    assert_eq!(worker.group, "attention");
    assert_eq!(worker.status_label, "Interrupted");
}
