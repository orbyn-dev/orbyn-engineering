use super::*;

use crate::crew::rerun::fixtures::task_for_lead;

/// Design row "Direct bot messages": a Human-origin bot outcome is not registered in any wake
/// batch, so the real settlement callback records no candidate and changes no wake state.
#[tokio::test]
async fn direct_bot_message_outcome_records_no_candidate() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    let wake_before = core.crew.channel_runs.lock().unwrap().wake.snapshot();
    let persisted_before = core.store.crew_channel_wake_state().unwrap();
    core.record_cos_wake_outcome(
        &thread_id,
        &project_id,
        outcome("direct-human-task", "Done"),
    );
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.counters.automatic_candidates, 0);
    assert_eq!(snapshot.records.len(), 0);
    assert_eq!(snapshot.baselines, 0);
    assert_eq!(
        core.crew.channel_runs.lock().unwrap().wake.snapshot(),
        wake_before,
        "a direct bot outcome never registers in the wake coordinator"
    );
    assert_eq!(
        core.store.crew_channel_wake_state().unwrap(),
        persisted_before
    );
    assert!(core.store.list_queue(&thread_id).unwrap().is_empty());
    core.runs.shutdown().await;
}

/// Design row "User direction": the real review hook (`tell_lead_text`) exercises its notice key
/// wiring; the same key is an idle match, a new key is a changed delivered result.
#[tokio::test]
async fn review_notice_real_tell_lead_text_caller_is_observed() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    let checkout = dir.path().join("project");
    let task_id = task_for_lead(&core, &thread_id, &checkout, &["exit 0"], "running").await;
    core.tell_lead_text(&task_id, "Review lane passed.", "review:lane:1");
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].edge, "review_notice");
    assert_eq!(snapshot.records[0].class, "baseline_unknown");
    assert!(snapshot.records[0].enqueued);
    // The same notice key with no work active is unchanged_idle, never redundant.
    core.tell_lead_text(&task_id, "Review lane passed.", "review:lane:1");
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records[1].edge, "review_notice");
    assert_eq!(snapshot.records[1].class, "unchanged_idle");
    assert_eq!(snapshot.counters.redundant_candidates, 0);
    // A new notice key changes the delivered-result trigger.
    core.tell_lead_text(&task_id, "Review lane passed again.", "review:lane:2");
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records[2].class, "changed");
    assert!(snapshot.records[2].changed.contains(&"delivered_results"));
    assert_eq!(snapshot.counters.saved_chief_calls_observed, 0);
    core.runs.shutdown().await;
}

/// Design row "Deadlines" (formal time budget): the real `crew_budget_ended` path ends the task
/// with `Stopped`/budget and tells the lead through `tell_lead`, producing one formal-result row.
#[tokio::test]
async fn formal_budget_stop_real_caller_is_observed() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    let checkout = dir.path().join("project");
    let task_id = task_for_lead(&core, &thread_id, &checkout, &["exit 0"], "running").await;
    core.crew_budget_ended(&task_id);
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].edge, "formal_result");
    assert_eq!(snapshot.records[0].class, "baseline_unknown");
    assert!(snapshot.records[0].enqueued);
    assert_eq!(snapshot.counters.automatic_candidates, 1);
    let task = core.store.crew_task(&task_id).unwrap().unwrap();
    assert_eq!(task.state, "stopped");
    assert_eq!(task.stop_reason.as_deref(), Some("budget"));
    core.runs.shutdown().await;
}

/// Design row "User direction": the real person resume control hook emits a protected
/// `human_resume` record, clears any baseline and keeps the goal active.
#[tokio::test]
async fn human_resume_control_hook_is_protected_and_clears_baseline() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    let mut goal = goal_with(Vec::new(), Vec::new(), "", "patch");
    goal.state = "paused".into();
    insert_goal(&core, &thread_id, goal);
    // Give the thread a baseline first so resume can be shown to clear it.
    let edge = WakeEdge::ReviewNotice {
        subject: "subject-before-resume".into(),
        notice: "review:before-resume".into(),
    };
    let first = record(&core, &project_id, &thread_id, edge);
    assert_eq!(first.baselines, 1);
    core.crew_control_goal(&thread_id, "goal-observation", "resume")
        .await
        .unwrap();
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records.len(), 2);
    assert_eq!(snapshot.records[1].edge, "human_resume");
    assert_eq!(snapshot.records[1].class, "protected");
    assert_eq!(snapshot.records[1].condition, Some("edge_protected"));
    assert_eq!(snapshot.counters.protected_candidates, 1);
    assert_eq!(
        snapshot.baselines, 0,
        "protected resume clears the baseline"
    );
    assert_eq!(snapshot.counters.automatic_candidates, 1);
    let goal = core.store.crew_goal(&thread_id).unwrap().unwrap();
    assert_eq!(goal.state, "active");
    core.runs.shutdown().await;
}
