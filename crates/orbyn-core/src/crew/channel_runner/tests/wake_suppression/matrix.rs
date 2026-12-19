//! F1 acceptance matrix: redundant CI trace with useful work, flag-off rollback identity,
//! CI-only wake, and pending-batch useful work.

use super::*;

/// Redundant CI trace with ready work: count 1 and count 2 skip without a wake, reserve or
/// budget change; count 3 (120 s) wakes once; baseline stays on the last actual wake; each skip
/// writes one durable closed event and advances the existing recheck count.
#[tokio::test]
async fn redundant_ci_recheck_skips_at_one_and_two_then_terminal_wakes() {
    tokio::time::pause();
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with(&dir, starts.clone());
    core.set_wake_suppression_enabled(true);
    let (project, thread) = setup(&core, &dir, vec!["check".into()]).await;
    core.store
        .insert_crew_goal_record(&thread, None, goal(vec![ci_attempt()], vec!["check"]))
        .unwrap();
    seed_ci_baseline(&core, &thread).await;
    let seeded = snapshot(&core, &project);
    assert_eq!(seeded.baselines, 1);
    assert_eq!(seeded.counters.automatic_candidates, 1);
    assert_eq!(seeded.counters.automatic_enqueued, 1);

    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    assert_eq!(ci_count(&core, &thread), Some(1));
    tick(30).await;

    let after_one = snapshot(&core, &project);
    assert_eq!(
        after_one.baselines, 1,
        "skip does not create a new baseline"
    );
    assert_eq!(
        after_one.counters.automatic_candidates, 2,
        "one skipped candidate recorded"
    );
    assert_eq!(
        after_one.counters.automatic_enqueued, 1,
        "skip did not enqueue"
    );
    assert_eq!(after_one.counters.redundant_candidates, 1);
    assert_eq!(after_one.counters.suppressed_candidates, 1);
    assert_eq!(after_one.counters.suppressed_ci_rechecks, 1);
    assert_eq!(
        after_one.counters.enqueue_failed, 0,
        "a skip is never enqueue_failed"
    );
    assert_eq!(
        after_one
            .counters
            .suppression_reasons
            .get("redundant_unchanged"),
        Some(&1)
    );
    assert_eq!(ci_count(&core, &thread), Some(2), "cadence advanced 1 -> 2");
    assert_eq!(
        starts.load(Ordering::SeqCst),
        0,
        "no engine start on a skip"
    );
    assert_eq!(consecutive(&core, &thread), 0, "no wake budget consumed");
    assert_eq!(goal_state(&core, &thread), "active");
    let one = record(&core, &project);
    assert_eq!(one.edge, "ci_recheck");
    assert_eq!(one.class, "redundant_candidate");
    assert_eq!(one.suppression_decision, Some("suppressed"));
    assert_eq!(one.suppression_reason, Some("redundant_unchanged"));
    assert!(!one.enqueued);
    let events = skip_events(&core, &thread);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["edge"], "ci_recheck");
    assert_eq!(events[0]["reason"], "redundant_unchanged");
    assert_eq!(events[0]["recheck"], 1);
    assert_eq!(events[0]["next_check_secs"], 60);
    assert_eq!(events[0]["useful_work"], true);
    assert_eq!(events[0]["authority_recheck"], true);
    assert_eq!(events[0]["schema"], 1);
    let view = core.crew_thread_session(&thread).await.unwrap();
    let projected = view.wake_suppressed.expect("session view projects skips");
    assert_eq!(projected.len(), 1);
    assert_eq!(projected[0].edge, "ci_recheck");
    assert_eq!(projected[0].reason, "redundant_unchanged");
    assert_eq!(projected[0].recheck, 1);
    assert_eq!(projected[0].next_check_secs, 60);
    assert!(projected[0].useful_work && projected[0].authority_recheck);

    tick(60).await;
    let after_two = snapshot(&core, &project);
    assert_eq!(after_two.baselines, 1);
    assert_eq!(after_two.counters.automatic_candidates, 3);
    assert_eq!(after_two.counters.automatic_enqueued, 1);
    assert_eq!(after_two.counters.suppressed_candidates, 2);
    assert_eq!(after_two.counters.suppressed_ci_rechecks, 2);
    assert_eq!(after_two.counters.enqueue_failed, 0);
    assert_eq!(
        after_two
            .counters
            .suppression_reasons
            .get("redundant_unchanged"),
        Some(&2)
    );
    assert_eq!(ci_count(&core, &thread), Some(3), "cadence advanced 2 -> 3");
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(consecutive(&core, &thread), 0);
    let events = skip_events(&core, &thread);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1]["recheck"], 2);
    assert_eq!(events[1]["next_check_secs"], 120);
    assert_eq!(events[1]["useful_work"], true);

    // Count 3 is the terminal liveness poll: it always wakes (and consumes one wake budget).
    tick(120).await;
    wait_wake(&core, &starts, 1, &thread).await;
    let after_three = snapshot(&core, &project);
    assert_eq!(after_three.counters.automatic_candidates, 4);
    assert_eq!(
        after_three.counters.automatic_enqueued, 2,
        "terminal wake is the only enqueue"
    );
    assert_eq!(after_three.counters.redundant_candidates, 3);
    assert_eq!(after_three.counters.suppressed_candidates, 2);
    assert_eq!(after_three.counters.enqueue_failed, 0);
    assert_eq!(
        after_three
            .counters
            .suppression_reasons
            .get("terminal_recheck"),
        Some(&1)
    );
    assert_eq!(after_three.baselines, 1);
    assert_eq!(ci_count(&core, &thread), Some(3));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(
        consecutive(&core, &thread),
        1,
        "only the actual wake consumed budget"
    );
    let terminal = record(&core, &project);
    assert_eq!(terminal.suppression_decision, Some("not_suppressed"));
    assert_eq!(terminal.suppression_reason, Some("terminal_recheck"));
    assert!(terminal.enqueued);
    assert_eq!(
        skip_events(&core, &thread).len(),
        2,
        "terminal wake writes no skip event"
    );
    core.runs.shutdown().await;
}

/// Rollback/flag-off identity: with the flag off the same redundant candidate wakes exactly as
/// before; with it on the first recheck is skipped. Raw counts only.
#[tokio::test]
async fn flag_off_wakes_where_flag_on_skips_the_same_redundant_candidate() {
    // Flag off (default): one actual wake at count 1, no suppression records or events.
    tokio::time::pause();
    let dir_off = TempDir::new();
    let starts_off = Arc::new(AtomicUsize::new(0));
    let off = core_with(&dir_off, starts_off.clone());
    let (project_off, thread_off) = setup(&off, &dir_off, vec!["check".into()]).await;
    off.store
        .insert_crew_goal_record(&thread_off, None, goal(vec![ci_attempt()], vec!["check"]))
        .unwrap();
    seed_ci_baseline(&off, &thread_off).await;
    off.schedule_goal_ci_recheck(&thread_off, "run1");
    settle(8).await;
    tick(30).await;
    wait_wake(&off, &starts_off, 1, &thread_off).await;
    let off_snapshot = snapshot(&off, &project_off);
    assert_eq!(
        starts_off.load(Ordering::SeqCst),
        1,
        "flag off keeps today's wake"
    );
    assert_eq!(consecutive(&off, &thread_off), 1);
    assert_eq!(off_snapshot.counters.suppressed_candidates, 0);
    assert_eq!(off_snapshot.counters.suppressed_ci_rechecks, 0);
    assert!(off_snapshot.counters.suppression_reasons.is_empty());
    assert_eq!(record(&off, &project_off).suppression_decision, None);
    assert_eq!(record(&off, &project_off).suppression_reason, None);
    assert!(record(&off, &project_off).enqueued);
    assert!(skip_events(&off, &thread_off).is_empty());
    off.runs.shutdown().await;

    // Flag on: the same candidate is skipped; zero starts, zero budget consumed, one event.
    let dir_on = TempDir::new();
    let starts_on = Arc::new(AtomicUsize::new(0));
    let on = core_with(&dir_on, starts_on.clone());
    on.set_wake_suppression_enabled(true);
    let (project_on, thread_on) = setup(&on, &dir_on, vec!["check".into()]).await;
    on.store
        .insert_crew_goal_record(&thread_on, None, goal(vec![ci_attempt()], vec!["check"]))
        .unwrap();
    seed_ci_baseline(&on, &thread_on).await;
    on.schedule_goal_ci_recheck(&thread_on, "run1");
    settle(8).await;
    tick(30).await;
    let on_snapshot = snapshot(&on, &project_on);
    assert_eq!(
        starts_on.load(Ordering::SeqCst),
        0,
        "flag on skipped count 1"
    );
    assert_eq!(consecutive(&on, &thread_on), 0, "budget unchanged on skip");
    assert_eq!(ci_count(&on, &thread_on), Some(2));
    assert_eq!(on_snapshot.counters.suppressed_ci_rechecks, 1);
    assert_eq!(
        record(&on, &project_on).suppression_decision,
        Some("suppressed")
    );
    let events = skip_events(&on, &thread_on);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["recheck"], 1);
    on.runs.shutdown().await;
}

/// A lone Waiting-for-CI attempt with no parallel worker, ready step or pending batch wakes
/// with `no_useful_work`; nothing is suppressed or recorded as saved.
#[tokio::test]
async fn ci_only_wait_wakes_with_no_useful_work() {
    tokio::time::pause();
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with(&dir, starts.clone());
    core.set_wake_suppression_enabled(true);
    let (project, thread) = setup(&core, &dir, vec!["check".into()]).await;
    core.store
        .insert_crew_goal_record(&thread, None, {
            let mut attempts = done_steps();
            attempts.push(ci_attempt());
            goal(attempts, vec!["check"])
        })
        .unwrap();
    seed_ci_baseline(&core, &thread).await;
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    wait_wake(&core, &starts, 1, &thread).await;
    let snap = snapshot(&core, &project);
    assert_eq!(
        starts.load(Ordering::SeqCst),
        1,
        "CI-only wait wakes the lead"
    );
    assert_eq!(consecutive(&core, &thread), 1);
    assert_eq!(snap.counters.suppressed_candidates, 0);
    assert_eq!(snap.counters.suppressed_ci_rechecks, 0);
    assert_eq!(
        snap.counters.suppression_reasons.get("no_useful_work"),
        Some(&1)
    );
    assert_eq!(snap.counters.automatic_enqueued, 2);
    let last = record(&core, &project);
    assert_eq!(last.class, "redundant_candidate");
    assert_eq!(last.suppression_decision, Some("not_suppressed"));
    assert_eq!(last.suppression_reason, Some("no_useful_work"));
    assert!(last.enqueued);
    assert!(skip_events(&core, &thread).is_empty());
    core.runs.shutdown().await;
}

/// A parallel running worker (not the pending-CI attempt) is strict useful work: count 1 may be
/// skipped even though the plan has no ready step.
#[tokio::test]
async fn parallel_worker_is_useful_work_for_a_redundant_ci_recheck() {
    tokio::time::pause();
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with(&dir, starts.clone());
    core.set_wake_suppression_enabled(true);
    let (project, thread) = setup(&core, &dir, vec!["check".into()]).await;
    core.store
        .insert_crew_goal_record(
            &thread,
            None,
            goal(vec![ci_attempt(), work_running()], vec!["check"]),
        )
        .unwrap();
    seed_ci_baseline(&core, &thread).await;
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    let snap = snapshot(&core, &project);
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(ci_count(&core, &thread), Some(2));
    assert_eq!(snap.counters.suppressed_ci_rechecks, 1);
    assert_eq!(
        record(&core, &project).suppression_decision,
        Some("suppressed")
    );
    core.runs.shutdown().await;
}

/// Pending batch outcomes are strict useful work, and a skipped CI recheck never pops the batch.
#[tokio::test]
async fn pending_batch_is_useful_work_and_is_not_popped_by_a_skip() {
    tokio::time::pause();
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with(&dir, starts.clone());
    core.set_wake_suppression_enabled(true);
    let (project, thread) = setup(&core, &dir, vec!["check".into()]).await;
    core.store
        .insert_crew_goal_record(&thread, None, {
            let mut attempts = done_steps();
            attempts.push(ci_attempt());
            goal(attempts, vec!["check"])
        })
        .unwrap();
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&thread, "batch-run-1", "task-batch");
        reg.wake
            .on_parent_run_ended(&thread, "batch-run-1", RunState::Completed, 20);
        assert!(reg.wake.has_pending_batches(&thread));
    }
    seed_ci_baseline(&core, &thread).await;
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    let snap = snapshot(&core, &project);
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(ci_count(&core, &thread), Some(2));
    assert_eq!(snap.counters.suppressed_ci_rechecks, 1);
    let kept = core
        .crew
        .channel_runs
        .lock()
        .unwrap()
        .wake
        .has_pending_batches(&thread);
    assert!(kept, "a skipped CI recheck must not pop a pending batch");
    core.runs.shutdown().await;
}
