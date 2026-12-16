//! Replay: late assignment.
//!
//! A worker exists before its shared step is claimed; the claim is replayed twice; downstream
//! work waits for the graph. Baseline: `orbyn_crew::goal::claim` already refuses a duplicate task
//! ID, a second live worker for the same step or affected steps, and a step whose prerequisite
//! has not passed; the plan graph is validated atomically at creation so an incremental import
//! leaves nothing staged. Gaps recorded in evidence: the board is a `CrewGoal`, not a generic
//! task store, and dispatch is proven by the absence of runs/threads rather than a board event.

use serde_json::json;

use super::{HEAD, arc, board, claim_step, crew_child, lighthouse, start_attempt};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::fake::stamper;
use crate::crew::tests::support::harness::{Turn, brief, key};
use crate::error::CoreError;
use crate::store::Admission;

#[tokio::test]
async fn an_uncommitted_graph_stages_nothing_and_launches_no_writer() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;

    // A step whose prerequisite is not in the graph is refused before anything is stored.
    let mut incomplete = board();
    incomplete.steps.push(orbyn_contracts::CrewGoalStep {
        id: "T-late".into(),
        title: "Late checklist item".into(),
        kind: "work".into(),
        depends_on: vec!["T-missing".into()],
        ..Default::default()
    });
    let refused = w
        .core
        .store
        .create_crew_goal(&w.lead, incomplete, None)
        .unwrap_err();
    assert!(
        matches!(refused, CoreError::Invalid(ref message) if message.contains("prerequisites")),
        "{refused:?}"
    );
    assert!(w.core.store.crew_goal(&w.lead).unwrap().is_none());
    assert!(w.core.store.active_runs().unwrap().is_empty());
    assert!(w.core.store.child_threads(&w.lead).unwrap().is_empty());

    // A validated graph is published whole: eight steps, no attempt, no writer launched.
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    assert_eq!(goal.plan.steps.len(), 8);
    assert!(goal.attempts.is_empty(), "a ready row alone claims nothing");
    assert!(w.core.store.child_threads(&w.lead).unwrap().is_empty());
    assert!(w.core.store.active_runs().unwrap().is_empty());
}

#[tokio::test]
async fn a_late_claim_links_one_attempt_and_downstream_waits_for_current_evidence() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();

    // U2 the worker starts before the shared step is claimed: creation and assignment are separate.
    let worker = crew_child(&w, "U2");
    let parent = w.core.store.thread(&w.lead).unwrap();
    let s = stamper();
    let draft = s
        .brief(&brief(json!({ "outcome": "Own the shared controls." })))
        .unwrap();
    let answer_key = s.answer_key(&key(), &draft.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&draft, &answer_key, &crate::util::new_id())
        .unwrap();
    w.core.store.add_crew_run(&task.id, &w.lead, "U2").unwrap();
    w.core
        .store
        .set_crew_worker(&task.id, &worker, &parent.cwd, None)
        .unwrap();
    for step in ["routed", "running"] {
        w.core.store.move_crew_task(&task.id, step, None).unwrap();
    }
    let run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &worker,
            prompt: "Lighthouse shared controls.",
            actor: "crew",
        })
        .unwrap();
    w.core.store.mark_starting(&run.id).unwrap();
    w.core.store.mark_running(&run.id).unwrap();

    // Before the claim: the step is unclaimed and the worker is active, with no link between them.
    let before = w.core.crew_thread_bots(&w.lead).unwrap();
    let goal_before = before
        .goal
        .expect("the board is part of the thread snapshot");
    assert!(goal_before.attempts.is_empty(), "T-controls is unclaimed");
    let u2 = before
        .bots
        .iter()
        .find(|bot| bot.worker_thread_id.as_deref() == Some(worker.as_str()))
        .expect("U2 worker is visible independently");
    assert_eq!(u2.status_label, "Working");
    assert_eq!(
        w.core
            .store
            .crew_run(&task.id)
            .unwrap()
            .unwrap()
            .worker_thread_id
            .as_deref(),
        Some(worker.as_str())
    );

    // Claim once: exactly one attempt links the step, the task and the active worker.
    claim_step(&w, &goal.id, "T-controls", &task.id).unwrap();
    let replayed = claim_step(&w, &goal.id, "T-controls", &task.id).unwrap_err();
    assert!(
        matches!(replayed, CoreError::CrewTaskBusy(ref message) if message.contains("already belongs to an attempt")),
        "{replayed:?}"
    );
    let second_worker = claim_step(&w, &goal.id, "T-controls", "task-second").unwrap_err();
    assert!(
        matches!(second_worker, CoreError::CrewTaskBusy(ref message) if message.contains("already has a worker")),
        "{second_worker:?}"
    );
    let after_claim = w.core.store.crew_goal(&w.lead).unwrap().unwrap();
    assert_eq!(after_claim.attempts.len(), 1);
    assert_eq!(after_claim.attempts[0].task_id, task.id);
    assert_eq!(after_claim.attempts[0].step_id, "T-controls");

    // Before U2's required evidence arrives, zero downstream writers launch.
    for (step, task_id) in [("T-a11y", "task-a11y"), ("T-review", "task-review")] {
        let refused = claim_step(&w, &goal.id, step, task_id).unwrap_err();
        assert!(
            matches!(refused, CoreError::CrewTaskBusy(ref message) if message.contains("Finish prerequisite T-controls")),
            "{step}: {refused:?}"
        );
    }
    assert_eq!(
        w.core.store.child_threads(&w.lead).unwrap(),
        vec![worker.clone()]
    );
    assert_eq!(
        w.core.store.active_runs().unwrap().len(),
        1,
        "only U2's run exists"
    );

    // U2's required check passes for the current revision.
    start_attempt(&w, &task.id);
    w.core
        .store
        .finish_crew_goal_writer(&w.lead, &task.id, HEAD, &format!("Verified HEAD {HEAD}"))
        .unwrap();

    // U3 and U4 become eligible together: both claims are accepted before either finishes.
    claim_step(&w, &goal.id, "T-a11y", "task-a11y").unwrap();
    claim_step(&w, &goal.id, "T-review", "task-review").unwrap();
    let after_u2 = w.core.store.crew_goal(&w.lead).unwrap().unwrap();
    assert_eq!(after_u2.attempts.len(), 3);
    assert!(
        after_u2
            .attempts
            .iter()
            .any(|a| a.step_id == "T-a11y" && a.state == "queued"),
        "{after_u2:?}"
    );

    // U5 waits for both U3 and U4.
    let waiting = claim_step(&w, &goal.id, "T-integrate", "task-integrate").unwrap_err();
    assert!(
        matches!(waiting, CoreError::CrewTaskBusy(ref message) if message.contains("Finish prerequisite T-a11y")),
        "{waiting:?}"
    );
    start_attempt(&w, "task-a11y");
    w.core
        .store
        .finish_crew_goal_writer(&w.lead, "task-a11y", HEAD, &format!("Verified HEAD {HEAD}"))
        .unwrap();
    let still_waiting = claim_step(&w, &goal.id, "T-integrate", "task-integrate").unwrap_err();
    assert!(
        matches!(still_waiting, CoreError::CrewTaskBusy(ref message) if message.contains("Finish prerequisite T-review")),
        "{still_waiting:?}"
    );
    start_attempt(&w, "task-review");
    w.core
        .store
        .finish_crew_goal_writer(
            &w.lead,
            "task-review",
            HEAD,
            &format!("Verified HEAD {HEAD}"),
        )
        .unwrap();
    claim_step(&w, &goal.id, "T-integrate", "task-integrate").unwrap();
    assert_eq!(
        w.core
            .store
            .crew_goal(&w.lead)
            .unwrap()
            .unwrap()
            .attempts
            .len(),
        4
    );

    // No downstream writer was launched by a ready row: only U2's run is active.
    assert_eq!(w.core.store.child_threads(&w.lead).unwrap(), vec![worker]);
    assert_eq!(w.core.store.active_runs().unwrap().len(), 1);
}
