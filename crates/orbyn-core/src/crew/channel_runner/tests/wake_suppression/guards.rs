//! F1 live-guard and liveness rows: budget at cap, terminal count-4 pause, guidance and
//! permission change, baseline invalidation, and non-CI edge exclusion.

use super::*;
use orbyn_contracts::UpdateThread;

/// At the wake ceiling the existing budget pause must run: no skip, no reserve, no budget
/// consumption, and a closed `not_suppressed`/`budget_at_cap` record that is not
/// `enqueue_failed`.
#[tokio::test]
async fn budget_at_cap_pauses_without_suppressing() {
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
    let cap = core.max_consecutive_wakes_for_project(&project);
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        for _ in 0..cap {
            assert!(reg.wake.reserve_goal_wake(&thread, cap));
        }
        assert_eq!(reg.wake.consecutive_wakes_for(&thread), cap);
    }
    let before = snapshot(&core, &project);
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    assert_eq!(starts.load(Ordering::SeqCst), 0, "at cap nothing wakes");
    assert_eq!(goal_state(&core, &thread), "paused");
    assert_eq!(
        consecutive(&core, &thread),
        cap,
        "cap unchanged by the gate"
    );
    assert_eq!(
        ci_count(&core, &thread),
        Some(1),
        "recheck count not advanced"
    );
    let after = snapshot(&core, &project);
    assert_eq!(
        after.counters.automatic_candidates,
        before.counters.automatic_candidates + 1
    );
    assert_eq!(
        after.counters.automatic_enqueued,
        before.counters.automatic_enqueued
    );
    assert_eq!(
        after.counters.enqueue_failed, before.counters.enqueue_failed,
        "cap is not an enqueue failure"
    );
    assert_eq!(after.counters.suppressed_candidates, 0);
    assert_eq!(
        after.counters.suppression_reasons.get("budget_at_cap"),
        Some(&1)
    );
    let last = record(&core, &project);
    assert_eq!(last.suppression_decision, Some("not_suppressed"));
    assert_eq!(last.suppression_reason, Some("budget_at_cap"));
    assert!(!last.enqueued);
    assert!(skip_events(&core, &thread).is_empty());
    core.runs.shutdown().await;
}

/// The fourth schedule is the existing pause, not a wake and not a suppression candidate.
#[tokio::test]
async fn fourth_recheck_schedule_still_pauses() {
    tokio::time::pause();
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with(&dir, starts.clone());
    core.set_wake_suppression_enabled(true);
    let (project, thread) = setup(&core, &dir, vec!["check".into()]).await;
    core.store
        .insert_crew_goal_record(&thread, None, goal(vec![ci_attempt()], vec!["check"]))
        .unwrap();
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.goal_ci_rechecks
            .insert(thread.clone(), ("deliver-1".into(), 3));
    }
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    assert_eq!(goal_state(&core, &thread), "paused");
    assert_eq!(ci_count(&core, &thread), Some(4));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(consecutive(&core, &thread), 0);
    let snap = snapshot(&core, &project);
    assert_eq!(
        snap.counters.automatic_candidates, 0,
        "pause path is not a candidate record"
    );
    assert_eq!(snap.counters.suppressed_candidates, 0);
    assert!(snap.records.is_empty());
    assert!(skip_events(&core, &thread).is_empty());
    core.runs.shutdown().await;
}

/// Human guidance bump between the last actual wake and the recheck refuses suppression.
#[tokio::test]
async fn guidance_change_refuses_suppression() {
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
    core.note_crew_human_message(&thread);
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    wait_wake(&core, &starts, 1, &thread).await;
    let snap = snapshot(&core, &project);
    assert_eq!(starts.load(Ordering::SeqCst), 1, "human guidance wins");
    assert_eq!(snap.counters.suppressed_candidates, 0);
    assert_eq!(
        snap.counters.suppression_reasons.get("guidance_changed"),
        Some(&1)
    );
    let last = record(&core, &project);
    assert_eq!(last.suppression_decision, Some("not_suppressed"));
    assert_eq!(last.suppression_reason, Some("guidance_changed"));
    assert!(last.enqueued);
    assert!(skip_events(&core, &thread).is_empty());
    core.runs.shutdown().await;
}

/// A live permission-mode change between the last actual wake and the recheck refuses
/// suppression with `permission_changed`.
#[tokio::test]
async fn permission_change_refuses_suppression() {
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
    let current = core
        .store
        .thread(&thread)
        .unwrap()
        .lifecycle
        .as_ref()
        .map(|lifecycle| lifecycle.permission_mode);
    let next = PermissionMode::ALL
        .iter()
        .copied()
        .find(|mode| current != Some(*mode))
        .expect("another permission mode");
    core.update_thread(
        &thread,
        &UpdateThread {
            permission_mode: Some(next),
            ..Default::default()
        },
        "test",
    )
    .unwrap();
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    wait_wake(&core, &starts, 1, &thread).await;
    let snap = snapshot(&core, &project);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(snap.counters.suppressed_candidates, 0);
    assert_eq!(
        snap.counters.suppression_reasons.get("permission_changed"),
        Some(&1)
    );
    let last = record(&core, &project);
    assert_eq!(last.suppression_reason, Some("permission_changed"));
    assert!(skip_events(&core, &thread).is_empty());
    core.runs.shutdown().await;
}

/// A cleared baseline (clear/stop/restart semantics: the in-memory baseline is gone) wakes with
/// `baseline_missing`; no skip is recorded and no skip event is written.
#[tokio::test]
async fn missing_baseline_after_clear_wakes() {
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
    core.clear_crew_channel_wakes(&thread);
    assert_eq!(snapshot(&core, &project).baselines, 0);
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    wait_wake(&core, &starts, 1, &thread).await;
    let snap = snapshot(&core, &project);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(snap.counters.suppressed_candidates, 0);
    assert_eq!(
        snap.counters.suppression_reasons.get("baseline_missing"),
        Some(&1)
    );
    let last = record(&core, &project);
    assert_eq!(last.class, "baseline_unknown");
    assert_eq!(last.suppression_decision, Some("not_suppressed"));
    assert_eq!(last.suppression_reason, Some("baseline_missing"));
    assert!(last.enqueued);
    assert!(skip_events(&core, &thread).is_empty());
    core.runs.shutdown().await;
}

/// Non-CI automatic edges never enter the gate: with suppression on and a matching redundant
/// baseline they keep the Slice A record shape (no suppression decision), never count a skip
/// and never write a skip event. The actual idle hook is covered by Slice A's safety suite.
#[tokio::test]
async fn other_automatic_edges_never_receive_a_suppression_decision() {
    tokio::time::pause();
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with(&dir, starts.clone());
    core.set_wake_suppression_enabled(true);
    let (project, thread) = setup(&core, &dir, vec!["check".into()]).await;
    core.store
        .insert_crew_goal_record(&thread, None, goal(vec![ci_attempt()], vec!["check"]))
        .unwrap();
    for _ in 0..2 {
        let pending = core.observe_wake_before(&thread, WakeEdge::IdleGoal);
        core.commit_wake_observation(pending, true);
    }
    let snap = snapshot(&core, &project);
    assert_eq!(
        starts.load(Ordering::SeqCst),
        0,
        "no engine start in this hook-level row"
    );
    assert_eq!(snap.counters.suppressed_candidates, 0);
    assert_eq!(snap.counters.suppression_reasons.len(), 0);
    assert_eq!(snap.counters.automatic_candidates, 2);
    assert_eq!(snap.counters.automatic_enqueued, 2);
    assert!(
        snap.records
            .iter()
            .all(|row| row.suppression_decision.is_none())
    );
    assert_eq!(snap.records.last().map(|row| row.edge), Some("idle_goal"));
    assert_eq!(
        snap.records.last().map(|row| row.class),
        Some("redundant_candidate"),
        "a redundant non-CI edge is still never suppressed and carries no decision"
    );
    assert!(snap.records.last().is_some_and(|row| row.enqueued));
    assert!(skip_events(&core, &thread).is_empty());
    core.runs.shutdown().await;
}
