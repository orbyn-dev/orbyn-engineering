//! Goal readiness uses the durable graph and the live batch together.
use super::{BotWakeOutcome, ChannelWakeCoordinator};
use crate::goal::{self, Claim};
use orbyn_contracts::{CrewGoal, RunState};
use serde_json::json;

fn fixture() -> (ChannelWakeCoordinator, CrewGoal) {
    let plan = serde_json::from_value(json!({
        "objective":"Export invoices", "acceptance":"CSV export works", "delivery":"patch",
        "steps":[
            {"id":"a","title":"Define CSV format","kind":"work","depends_on":[]},
            {"id":"b","title":"Add download button","kind":"work","depends_on":[]},
            {"id":"c","title":"Write CSV serializer","kind":"work","depends_on":["a"]},
            {"id":"test","title":"Run checks","kind":"check","depends_on":["b","c"]},
            {"id":"review","title":"Review patch","kind":"review","depends_on":["b","c"]}
        ]
    }))
    .unwrap();
    let mut goal = goal::new(plan, None).unwrap();
    let mut wake = ChannelWakeCoordinator::default();
    for id in ["a", "b"] {
        claim(&mut goal, id);
        wake.register_delegation("parent", "turn", id);
    }
    goal::mark(&mut goal, "a", "succeeded", Some("CSV format defined")).unwrap();
    (wake, goal)
}

fn claim(goal: &mut CrewGoal, id: &str) {
    goal::claim(
        goal,
        Claim {
            step_id: id,
            task_id: id,
            bot_id: id,
            bot_name: id,
            reason: "Owns the module",
            bot: None,
        },
    )
    .unwrap();
    goal::mark(goal, id, "running", None).unwrap();
}

fn done(id: &str) -> BotWakeOutcome {
    BotWakeOutcome {
        bot_id: id.into(),
        bot_name: id.into(),
        task_id: id.into(),
        status: "Done".into(),
        summary: Some(format!("finished {id}")),
        review_notice: None,
        error: None,
    }
}

#[test]
fn goal_releases_a_to_start_c_while_b_runs_and_never_repeats_a_after_restart() {
    for parent_first in [true, false] {
        let (mut wake, mut goal) = fixture();
        if parent_first {
            wake.on_parent_run_ended("parent", "turn", RunState::Completed, 2);
        }
        assert!(wake.on_bot_settled("parent", done("a"), 2).ready.is_none());
        if !parent_first {
            assert!(wake.take_goal_progress("parent", &goal, 2).is_none());
            wake.on_parent_run_ended("parent", "turn", RunState::Completed, 2);
        }
        let first = wake.take_goal_progress("parent", &goal, 2).unwrap();
        assert!(first.prompt.contains("finished a"));
        assert!(!first.prompt.contains("finished b"));
        assert!(first.includes_goal(&goal));
        assert!(wake.take_goal_progress("parent", &goal, 2).is_none());
        let mut restored = ChannelWakeCoordinator::from_persisted(wake.snapshot());
        assert!(!restored.on_bot_settled("parent", done("a"), 2).changed);
        assert!(restored.take_goal_progress("parent", &goal, 2).is_none());
        claim(&mut goal, "c");
        assert!(
            goal.attempts
                .iter()
                .any(|a| a.step_id == "b" && a.state == "running")
        );
        let last = restored
            .on_bot_settled("parent", done("b"), 2)
            .ready
            .unwrap();
        assert!(!last.prompt.contains("finished a"));
        assert!(last.prompt.contains("finished b"));
        assert_eq!(restored.consecutive_wakes_for("parent"), 2);
        assert!(!restored.has_pending_batches("parent"));
    }
}

#[test]
fn goal_progress_requires_a_ready_successor_and_an_active_goal_with_budget() {
    let (mut wake, mut goal) = fixture();
    wake.on_parent_run_ended("parent", "turn", RunState::Completed, 2);
    wake.on_bot_settled("parent", done("a"), 2);
    goal.plan.steps[2].depends_on.push("b".into());
    assert!(wake.take_goal_progress("parent", &goal, 2).is_none());
    goal.plan.steps[2].depends_on.pop();
    goal.attempts[0].superseded_at = Some("old".into());
    assert!(wake.take_goal_progress("parent", &goal, 2).is_none());
    goal.attempts[0].superseded_at = None;
    goal::control(&mut goal, "pause", None).unwrap();
    assert!(wake.take_goal_progress("parent", &goal, 2).is_none());
    goal::control(&mut goal, "resume", None).unwrap();
    assert!(wake.reserve_batch_wake("parent", 1));
    assert!(wake.take_goal_progress("parent", &goal, 1).is_none());
    claim(&mut goal, "c");
    assert!(wake.take_goal_progress("parent", &goal, 2).is_none());
    let full = wake.on_bot_settled("parent", done("b"), 2).ready.unwrap();
    assert!(full.prompt.contains("finished a") && full.prompt.contains("finished b"));
}

#[test]
fn goal_progress_enqueue_failure_restores_results_without_reviving_cancelled_work() {
    let (mut wake, goal) = fixture();
    wake.on_parent_run_ended("parent", "turn", RunState::Completed, 1);
    wake.on_bot_settled("parent", done("a"), 1);
    let ready = wake.take_goal_progress("parent", &goal, 1).unwrap();
    wake.rollback_failed_wake("parent", ready, true);
    assert_eq!(wake.consecutive_wakes_for("parent"), 0);
    let retry = wake.take_goal_progress("parent", &goal, 1).unwrap();
    assert!(retry.prompt.contains("finished a"));
    wake.discard_goal_tasks("parent", &["a", "b"].into_iter().collect());
    wake.rollback_failed_wake("parent", retry, true);
    assert!(!wake.has_pending_batches("parent"));
    assert!(!wake.on_bot_settled("parent", done("b"), 1).changed);
}

#[test]
fn goal_followup_and_batch_wakes_have_separate_persisted_counters() {
    let mut wake = ChannelWakeCoordinator::default();
    assert!(wake.reserve_goal_wake("parent", 1));
    assert!(!wake.reserve_goal_wake("parent", 1));
    assert_eq!(wake.goal_wakes_for("parent"), 1);
    assert_eq!(wake.batch_wakes_for("parent"), 0);
    wake.register_delegation("parent", "lead", "work");
    wake.on_parent_run_ended("parent", "lead", RunState::Completed, 1);
    let batch = wake.on_bot_settled("parent", done("work"), 1).ready;
    assert!(
        batch.is_some(),
        "a goal follow-up wake must not consume the batch allowance"
    );
    assert_eq!(wake.batch_wakes_for("parent"), 1);
    let mut restored = ChannelWakeCoordinator::from_persisted(wake.snapshot());
    assert_eq!(restored.goal_wakes_for("parent"), 1);
    assert_eq!(restored.batch_wakes_for("parent"), 1);
    assert!(restored.on_human_message("parent"));
    assert_eq!(restored.goal_wakes_for("parent"), 0);
    assert_eq!(restored.batch_wakes_for("parent"), 0);
}
