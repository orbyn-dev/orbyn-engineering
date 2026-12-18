//! Order 4 Slice B store-seeded idle edges: legacy/corrupted stored goals that the normal
//! create/claim/mark path refuses or auto-settles, so the public store record helper seeds the
//! exact edge and `check_idle_goal` must pause with closed advance codes, no wake and no task.
use orbyn_contracts::{CrewGoal, CrewGoalAttempt, CrewGoalPlan};

use super::*;

fn stored_goal(id: &str, plan: CrewGoalPlan, attempts: Vec<CrewGoalAttempt>) -> CrewGoal {
    serde_json::from_value(json!({
        "id": id,
        "state": "active",
        "baseline_head": "",
        "checks": [],
        "created_at": "2026-12-18T00:00:00Z",
        "updated_at": "2026-12-18T00:00:01Z",
        "plan": plan,
        "attempts": attempts
    }))
    .unwrap()
}

fn stored_attempt(step: &str, task: &str, state: &str) -> CrewGoalAttempt {
    serde_json::from_value(json!({
        "task_id": task,
        "step_id": step,
        "bot_id": "builder",
        "bot_name": "Builder",
        "reason": "work",
        "state": state,
        "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z",
        "ended_at": "2026-12-18T00:00:02Z",
        "evidence": "failed"
    }))
    .unwrap()
}

/// Seed an active goal that the normal claim path cannot create and assert the idle check
/// pauses it with a closed code, no corrective wake, no queue item and no fabricated attempt.
async fn assert_store_edge_pauses(w: &World, goal: CrewGoal, needle: &str) {
    let goal_id = goal.id.clone();
    let before_attempts = goal.attempts.len();
    let before_steps = goal.plan.steps.len();
    w.core
        .store
        .insert_crew_goal_record(&w.thread_id, None, goal)
        .unwrap();
    w.core.check_idle_goal(&w.thread_id, cap(w));
    let paused = wait_goal(w, |goal| goal.state == "paused").await;
    let summary = paused.summary.clone().unwrap_or_default();
    assert!(
        summary.contains(needle),
        "summary should name {needle}: {summary}"
    );
    assert_eq!(paused.id, goal_id, "the stored goal is paused in place");
    assert_eq!(
        paused.attempts.len(),
        before_attempts,
        "no task or attempt fabricated"
    );
    assert_eq!(
        paused.plan.steps.len(),
        before_steps,
        "no plan step invented"
    );
    assert_eq!(
        w.driver.starts.load(Ordering::SeqCst),
        0,
        "no corrective wake"
    );
    assert!(w.core.store.list_queue(&w.thread_id).unwrap().is_empty());
    w.core.runs.shutdown().await;
}

/// A legacy/corrupted stored plan with an unknown dependency (creation validates the topology,
/// so this can only be a stored-record edge) pauses with `advance=invalid_plan; code=...`.
#[tokio::test]
async fn invalid_stored_plan_pauses_with_closed_advance_code() {
    let dir = TempDir::new();
    let w = world(dir, None).await;
    let bad_plan: CrewGoalPlan = serde_json::from_value(json!({
        "objective": "Correct dates",
        "acceptance": "Midnight is respected",
        "delivery": "patch",
        "steps": [
            {"id":"dates","title":"Correct dates","kind":"work","depends_on":[]},
            {"id":"verify","title":"Run tests","kind":"check","depends_on":["missing"]},
            {"id":"review","title":"Review","kind":"review","depends_on":["dates"]}
        ]
    }))
    .unwrap();
    assert_store_edge_pauses(
        &w,
        stored_goal("goal-invalid", bad_plan, Vec::new()),
        "advance=invalid_plan; code=unknown_dependency",
    )
    .await;
}

/// A live running attempt whose step prerequisites are not current (a stored stale wait; the
/// claim path refuses starting `verify` before `dates` passed) pauses with stale_wait.
#[tokio::test]
async fn stale_wait_attempt_pauses_with_closed_advance_code() {
    let dir = TempDir::new();
    let w = world(dir, None).await;
    let attempts = vec![stored_attempt("verify", "task-stale", "running")];
    assert_store_edge_pauses(
        &w,
        stored_goal("goal-stale", patch_plan(), attempts),
        "advance=blocked; reason=stale_wait; steps=[verify]",
    )
    .await;
}

/// An active goal whose step already spent three unsuccessful attempts (normal mark/settle would
/// store it as `exhausted`; this is the legacy active-budget edge) pauses with advance=exhausted.
#[tokio::test]
async fn attempt_budget_exhausted_pauses_with_closed_advance_code() {
    let dir = TempDir::new();
    let w = world(dir, None).await;
    let attempts = vec![
        stored_attempt("dates", "task-1", "failed"),
        stored_attempt("dates", "task-2", "failed"),
        stored_attempt("dates", "task-3", "failed"),
    ];
    assert_store_edge_pauses(
        &w,
        stored_goal("goal-exhausted", patch_plan(), attempts),
        "advance=exhausted; failed=[dates]",
    )
    .await;
}
