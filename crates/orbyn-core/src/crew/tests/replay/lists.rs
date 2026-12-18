//! Replay: independent lists.
//!
//! The Chief plan moves 11 -> 11 -> 8 -> 10 entries while the shared board keeps 8 steps and
//! U2 keeps its own 8 local to-dos. Baseline: all three read paths exist and are separate
//! (attached `SessionPlan` on the parent, `CrewGoal` steps and attempts, the worker's last
//! reported plan through the Run page). Gap: there is no single thread-scoped session-panel
//! payload joining them with labelled provenance; callers reading separate surfaces can still
//! sum them. That read model lands with the session-panel slice.

use serde_json::json;

use super::{
    CHIEF_TITLE, HEAD, arc, claim_step, lighthouse, plan_with, replace_plan, start_attempt,
    succeed_attempt,
};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::support::harness::{Turn, brief, key};

const LOCAL_TODOS: usize = 8;

/// U2's own local checklist: 8 items, 2 done, 1 in progress, 5 pending. It is not the board.
fn local_steps() -> Vec<serde_json::Value> {
    (1..=LOCAL_TODOS)
        .map(|n| {
            let status = if n <= 2 {
                "completed"
            } else if n == 3 {
                "in_progress"
            } else {
                "pending"
            };
            json!({ "title": format!("Local checklist item {n}"), "status": status })
        })
        .collect()
}

/// The shared board steps with no attempt whose dependency has not passed: 5 blocked rows.
fn blocked_steps(goal: &orbyn_contracts::CrewGoal) -> Vec<&str> {
    let passed: Vec<&str> = goal
        .attempts
        .iter()
        .filter(|a| a.state == "succeeded" && a.superseded_at.is_none())
        .map(|a| a.step_id.as_str())
        .collect();
    goal.plan
        .steps
        .iter()
        .filter(|step| {
            !goal.attempts.iter().any(|a| a.step_id == step.id)
                && step
                    .depends_on
                    .iter()
                    .any(|dep| !passed.contains(&dep.as_str()))
        })
        .map(|step| step.id.as_str())
        .collect()
}

#[tokio::test]
async fn chief_plan_shared_board_and_worker_todos_stay_three_separate_lists() {
    let w = lighthouse(arc(|_, root| {
        std::fs::write(root.join("src/lighthouse.txt"), "readiness\n").unwrap();
        Turn::Plan(
            json!({ "summary": "U2 local checklist." }),
            vec![json!({ "steps": local_steps() })],
        )
    }))
    .await;

    // 1. The Chief's saved plan: 11 -> 11 -> 8 -> 10 entries, with the revision advancing.
    let p1 = replace_plan(&w, plan_with(11, 2, 3, "Chief step"));
    assert_eq!(
        (p1.revision, p1.plan.as_ref().unwrap().steps.len()),
        (1, 11)
    );
    let p2 = replace_plan(&w, plan_with(11, 2, 3, "Chief step"));
    assert_eq!(
        (p2.revision, p2.plan.as_ref().unwrap().steps.len()),
        (2, 11)
    );
    let p3 = replace_plan(&w, plan_with(8, 2, 2, "Chief step"));
    assert_eq!((p3.revision, p3.plan.as_ref().unwrap().steps.len()), (3, 8));
    let p4 = replace_plan(&w, plan_with(10, 3, 1, "Chief step"));
    assert_eq!(
        (p4.revision, p4.plan.as_ref().unwrap().steps.len()),
        (4, 10)
    );
    let chief = w.core.store.session_plan(&w.lead).unwrap();
    let chief_plan = chief.plan.clone().expect("the Chief plan is attached");
    assert_eq!(chief_plan.title, CHIEF_TITLE);
    assert_eq!(chief_plan.steps.len(), 10);
    assert_eq!(chief_plan.steps.iter().filter(|s| s.completed).count(), 3);
    assert_eq!(
        chief_plan
            .steps
            .iter()
            .filter(|s| s.status.as_deref() == Some("in_progress"))
            .count(),
        1
    );
    assert_eq!(
        chief_plan
            .steps
            .iter()
            .filter(|s| s.status.as_deref() == Some("pending"))
            .count(),
        6
    );

    // 2. U2's own local to-dos: 8 items reported by the worker, read from U2's Run page only.
    let (answer, error) = w
        .start(
            brief(json!({ "outcome": "Own the shared controls." })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let u2_task = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&u2_task, "passed").await;
    let worker = w.worker(&u2_task);
    let page = w.core.crew_flow_run(&u2_task).unwrap();
    let local = page.plan.expect("U2 reported a local checklist");
    assert_eq!(local.len(), LOCAL_TODOS);
    assert_eq!(local.iter().filter(|s| s.status == "completed").count(), 2);
    assert_eq!(local.iter().filter(|s| s.status == "running").count(), 1);
    assert!(
        local.iter().all(|s| s.engine == "alpha"),
        "the local list belongs to U2's engine"
    );
    assert_eq!(local[0].step, "Local checklist item 1");
    assert_eq!(local[7].step, "Local checklist item 8");

    // 3. The shared board: 8 steps. Two complete, U2 in progress on the controls, five waiting.
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, super::board(), None)
        .unwrap();
    assert_eq!(goal.plan.steps.len(), 8);
    for (step, task) in [("T-docs", "task-docs"), ("T-fixtures", "task-fixtures")] {
        claim_step(&w, &goal.id, step, task).unwrap();
        start_attempt(&w, task);
        succeed_attempt(&w, task, HEAD);
    }
    claim_step(&w, &goal.id, "T-controls", "task-controls").unwrap();
    start_attempt(&w, "task-controls");
    let board = w.core.store.crew_goal(&w.lead).unwrap().unwrap();
    assert_eq!(board.plan.steps.len(), 8);
    assert_eq!(board.attempts.len(), 3);
    assert_eq!(
        board
            .attempts
            .iter()
            .filter(|a| a.state == "succeeded")
            .count(),
        2
    );
    assert_eq!(
        board
            .attempts
            .iter()
            .filter(|a| a.state == "running")
            .count(),
        1
    );
    let blocked = blocked_steps(&board);
    assert_eq!(
        blocked,
        vec!["T-a11y", "T-review", "T-integrate", "T-verify", "T-final"]
    );

    // The three lists stay independent: no count is derived by summing or duplicating another.
    let chief_count = chief_plan.steps.len();
    let board_count = board.plan.steps.len();
    let local_count = local.len();
    assert_eq!(
        (chief_count, board_count, local_count),
        (10, 8, LOCAL_TODOS)
    );
    assert_ne!(chief_count, board_count);
    assert_eq!(
        w.core
            .store
            .session_plan(&w.lead)
            .unwrap()
            .plan
            .unwrap()
            .steps
            .len(),
        chief_count,
        "U2's local list did not touch the Chief's saved plan"
    );
    assert!(
        w.core
            .store
            .events_after(&w.lead, 0, 500)
            .unwrap()
            .iter()
            .all(|row| !format!("{:?}", row.event).contains("Local checklist")),
        "U2's local to-dos stay under U2, not in the parent transcript"
    );

    // No skill was read on U2's run, so nothing may claim a verified skill read.
    let run = w.core.store.latest_run(&worker).unwrap().unwrap();
    assert!(
        w.core.store.run_skill_reads(&run.id).unwrap().is_empty(),
        "an unread skill is not a verified delivery"
    );
}
