//! Order 4 Slice F1 acceptance fixtures: opt-in CI-recheck wake suppression, live guards,
//! cadence/budget non-consumption, durable skip event and rollback identity. Deterministic; all
//! timer tests use Tokio paused time and explicit advances (no real sleeps).
mod defensive;
mod guards;
mod matrix;
mod runtime;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use orbyn_contracts::{AgUiEvent, CrewGoal, PermissionMode, RunState};
use serde_json::{Value, json};

use super::TempDir;
use super::wake_observation::{
    CountingDriver, add_project_thread, ci_wait_attempt as ci_attempt, core_with_driver,
    wait_for_wake_runs as wait_wake,
};
use crate::app::Core;
use crate::crew::channel_runner::wake_observation::{WakeEdge, WakeObservationSnapshot};

fn core_with(dir: &TempDir, starts: Arc<AtomicUsize>) -> Arc<Core> {
    core_with_driver(dir, Arc::new(CountingDriver { starts }))
}

async fn setup(core: &Arc<Core>, dir: &TempDir, checks: Vec<String>) -> (String, String) {
    add_project_thread(core, dir, "project", checks).await
}

fn work_succeeded() -> Value {
    json!({
        "task_id": "work-1", "step_id": "work-1", "bot_id": "builder", "bot_name": "Builder",
        "reason": "work", "state": "succeeded", "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z", "ended_at": "2026-12-18T00:00:02Z"
    })
}
fn check_succeeded() -> Value {
    json!({
        "task_id": "check-1", "step_id": "check-1", "bot_id": "builder", "bot_name": "Builder",
        "reason": "check", "state": "succeeded", "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z", "ended_at": "2026-12-18T00:00:02Z"
    })
}
fn review_succeeded() -> Value {
    json!({
        "task_id": "review-1", "step_id": "review-1", "bot_id": "builder", "bot_name": "Builder",
        "reason": "review", "state": "succeeded", "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z", "ended_at": "2026-12-18T00:00:02Z"
    })
}
fn work_running() -> Value {
    json!({
        "task_id": "work-2", "step_id": "work-1", "bot_id": "builder", "bot_name": "Builder",
        "reason": "work", "state": "running", "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z"
    })
}
/// Attempts for every non-delivery step succeeding: a CI-only wait (only `deliver` running).
fn done_steps() -> Vec<Value> {
    vec![work_succeeded(), check_succeeded(), review_succeeded()]
}
/// Reachable B-valid goal: work + check + review + delivery, with the delivery step waiting on CI.
/// B's plan validator requires check and review to depend on work and delivery to depend on all of
/// them; a two-step merge plan would fail `invalid_plan_code` if idle::check ever ran on it. A
/// `patch` delivery cannot carry the CI delivery attempt, so `merge` (one delivery step) is used.
fn goal(attempts: Vec<Value>, checks: Vec<&str>) -> CrewGoal {
    let goal: CrewGoal = serde_json::from_value(json!({
        "id": "goal-f1",
        "state": "active",
        "baseline_head": "a".repeat(40),
        "checks": checks,
        "created_at": "2026-12-18T00:00:00Z",
        "updated_at": "2026-12-18T00:00:01Z",
        "plan": {
            "objective": "wake only on meaningful change",
            "acceptance": "checks pass",
            "delivery": "merge",
            "steps": [
                {"id": "work-1", "title": "Work", "kind": "work", "depends_on": []},
                {"id": "check-1", "title": "Check", "kind": "check", "depends_on": ["work-1"]},
                {"id": "review-1", "title": "Review", "kind": "review", "depends_on": ["work-1"]},
                {"id": "deliver", "title": "Deliver", "kind": "delivery", "depends_on": ["work-1", "check-1", "review-1"]}
            ]
        },
        "attempts": attempts
    }))
    .unwrap();
    assert!(
        crate::crew::goal::plan::validate(&goal.plan).is_ok(),
        "wake_suppression fixtures must use a B-valid plan"
    );
    goal
}
/// Yields enough times for synchronous store writes, spawned timer callbacks and silent run
/// settlement to finish without advancing paused time.
async fn settle(times: usize) {
    for _ in 0..times {
        tokio::task::yield_now().await;
    }
}
/// Advances Tokio paused time and lets the timer callback finish its synchronous work.
async fn tick(seconds: u64) {
    tokio::time::advance(Duration::from_secs(seconds)).await;
    settle(8).await;
    // A second tiny paused-time advance lets Tokio process the now-due timer without a real
    // sleep; 1 ms is far before the next 60/120 s recheck timer, so no cadence step is skipped.
    tokio::time::advance(Duration::from_millis(1)).await;
    settle(60).await;
}
/// Establishes the Slice A baseline with an actual CI-recheck wake at the current plan state.
/// The test seam records one enqueued observation exactly like a prior real CI wake; no engine
/// run is started here. Counters are asserted as deltas from this seed.
async fn seed_ci_baseline(core: &Core, thread: &str) {
    let pending = core.observe_wake_before(thread, WakeEdge::CiRecheck);
    core.commit_wake_observation(pending, true);
    settle(8).await;
}
fn ci_count(core: &Core, thread: &str) -> Option<usize> {
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .goal_ci_rechecks
        .get(thread)
        .map(|(_, count)| *count)
}
fn consecutive(core: &Core, thread: &str) -> u32 {
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .wake
        .consecutive_wakes_for(thread)
}
fn snapshot(core: &Core, project: &str) -> WakeObservationSnapshot {
    core.wake_observation_snapshot(project)
}
fn skip_events(core: &Core, thread: &str) -> Vec<Value> {
    core.store
        .thread_event_tail(thread, 50)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == "crew.wake_suppressed" => Some(value),
            _ => None,
        })
        .collect()
}
fn goal_state(core: &Core, thread: &str) -> String {
    core.store
        .crew_goal(thread)
        .unwrap()
        .expect("goal record")
        .state
}
fn record(
    core: &Core,
    project: &str,
) -> crate::crew::channel_runner::wake_observation::RecordedWakeObservation {
    snapshot(core, project)
        .records
        .last()
        .cloned()
        .expect("observation record")
}
