//! F1 defensive rows for the live gate: `authority_changed` (profile checks changed so
//! `validate_goal_checks` fails) and `state_unreadable` (goal/thread read fails after baseline).
//!
//! Follows the #3765 honest direct-gate + real-callback pattern: the gate outcome is asserted
//! directly via `probe_ci_suppression`, and the actual timer callback outcome is asserted as
//! shipped (pre-guard pause / early read return) — no production behavior change.
use super::*;
use crate::crew::channel_runner::wake_observation::WakeSuppressionReason;
use crate::crew::channel_runner::wake_observation::suppression::CiGateOutcome;
use orbyn_contracts::BotEffort;

use super::super::{test_bot, test_profile};

fn gate_outcome(core: &Core, thread: &str, task: &str, prior: &str) -> CiGateOutcome {
    let current = core.store.crew_goal(thread).unwrap().unwrap();
    core.probe_ci_suppression(thread, &current, task, prior, 1)
        .outcome
}

fn no_pending_batch(core: &Core, thread: &str) -> bool {
    !core
        .crew
        .channel_runs
        .lock()
        .unwrap()
        .wake
        .has_pending_batches(thread)
}

/// Profile checks changed after the baseline: `validate_goal_checks` fails, so the live gate
/// refuses with `authority_changed`. On the real timer path the existing pre-guard pauses the
/// goal before the gate (no wake, no skip/event, counters/records and count/budget unchanged).
#[tokio::test]
async fn changed_profile_checks_is_authority_changed_and_pre_guard_pauses_without_skip() {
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
    // The goal was created with checks ["check"]; the project profile now wants an extra check.
    let mut profile = test_profile(&project, test_bot(BotEffort::Default));
    profile.checks = vec!["check".into(), "lint".into()];
    core.crew_save_project_profile(&project, profile)
        .await
        .unwrap();
    assert!(matches!(
        gate_outcome(&core, &thread, "deliver-1", "run1"),
        CiGateOutcome::Wake(WakeSuppressionReason::AuthorityChanged)
    ));
    let before = snapshot(&core, &project);
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    assert_eq!(goal_state(&core, &thread), "paused");
    let summary = core
        .store
        .crew_goal(&thread)
        .unwrap()
        .unwrap()
        .summary
        .unwrap_or_default();
    assert!(summary.contains("no longer ready to check CI"), "{summary}");
    assert_eq!(
        starts.load(Ordering::SeqCst),
        0,
        "pre-guard pauses, no gate wake"
    );
    assert_eq!(ci_count(&core, &thread), Some(1), "count not advanced");
    assert_eq!(consecutive(&core, &thread), 0);
    let after = snapshot(&core, &project);
    assert_eq!(
        after.counters, before.counters,
        "no gate record/counter on the pre-guard pause"
    );
    assert_eq!(after.records.len(), before.records.len());
    assert!(skip_events(&core, &thread).is_empty());
    assert!(no_pending_batch(&core, &thread));
    assert!(core.store.list_queue(&thread).unwrap().is_empty());
    core.runs.shutdown().await;
}

/// Thread/goal rows deleted after the baseline: the live gate read fails open with
/// `state_unreadable`. On the real timer path the callback returns at its early goal/thread read
/// before the gate: no wake, no pause/record, no skip/event, counters and count/budget unchanged.
#[tokio::test]
async fn unreadable_goal_state_is_state_unreadable_and_callback_returns_without_skip() {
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
    let original_goal = core.store.crew_goal(&thread).unwrap().unwrap();
    let before = snapshot(&core, &project);
    // Register the bounded timer while the rows still exist, then remove the thread (and its
    // goal) before it fires.
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    core.store.delete_thread(&thread, "test").unwrap();
    assert!(
        core.store
            .crew_goal(&thread)
            .map(|g| g.is_none())
            .unwrap_or(true),
        "the goal row is gone or unreadable after deletion"
    );
    let gate = core.probe_ci_suppression(&thread, &original_goal, "deliver-1", "run1", 1);
    assert!(
        matches!(
            gate.outcome,
            CiGateOutcome::Wake(WakeSuppressionReason::StateUnreadable)
        ),
        "missing goal/thread read is state_unreadable at the gate"
    );
    tick(30).await;
    assert_eq!(
        starts.load(Ordering::SeqCst),
        0,
        "no wake on an unreadable state"
    );
    assert_eq!(ci_count(&core, &thread), Some(1), "count not advanced");
    assert_eq!(consecutive(&core, &thread), 0);
    let after = snapshot(&core, &project);
    assert_eq!(
        after.counters, before.counters,
        "no gate record/counter exists"
    );
    assert_eq!(after.records.len(), before.records.len());
    assert!(skip_events(&core, &thread).is_empty());
    assert!(no_pending_batch(&core, &thread));
    core.runs.shutdown().await;
}
