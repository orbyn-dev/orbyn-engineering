//! F1 live runtime-guard integration rows: approval-row change, trigger-missing fail-open, and the
//! queue/active-lead/untrusted pre-guard boundaries.
//!
//! Ordering note: the timer callback runs the pre-existing guards before `probe_ci_suppression`
//! (active lead run returns; non-empty queue and untrusted project pause the goal). A static
//! queue/active-run/untrusted state is therefore intercepted by those guards before the gate;
//! the gate reasons `queue_failure`/`permission_changed` are defense-in-depth for a race between
//! the pre-guard and the gate. The rows below assert the exact gate outcome directly via
//! `probe_ci_suppression` AND the actual callback outcome (no skip, no event, count unchanged, no
//! budget/batch side effects). Approval-row changes and trigger-missing reach the gate on the
//! normal callback path and still wake.
use super::*;
use crate::crew::channel_runner::wake_observation::WakeSuppressionReason;
use crate::crew::channel_runner::wake_observation::suppression::CiGateOutcome;
use crate::store::{Admission, NewApproval};
use orbyn_contracts::{ActionKind, ModelSelection, PolicyDecision, PolicyEffect};

fn ci_attempt_prior(prior: &str) -> Value {
    json!({
        "task_id": "deliver-1",
        "step_id": "deliver",
        "bot_id": "chief",
        "bot_name": "Lead",
        "reason": "delivery",
        "state": "running",
        "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z",
        "evidence": format!("Waiting for CI digest {prior}\nPending")
    })
}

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

/// A pending approval row created between baseline and recheck changes the ten-field approvals
/// fingerprint: the gate refuses suppression (`approval_changed`) and the CI wake still happens.
#[tokio::test]
async fn approval_row_runtime_change_refuses_suppression_and_wakes() {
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
    let before = snapshot(&core, &project);
    // Real run + pending approval + finish so the lead has no active run at the timer callback.
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &thread,
            prompt: "approval guard test",
            actor: "test",
        })
        .unwrap();
    core.store
        .create_approval(NewApproval {
            id: format!("appr-{}", crate::util::new_id()),
            run_id: run.id.clone(),
            engine: "alpha".into(),
            kind: ActionKind::Command,
            target: "approval guard target".into(),
            summary: "Approval guard test".into(),
            detail: json!({"command": "true"}),
            decision: PolicyDecision {
                effect: PolicyEffect::Ask,
                rule_id: None,
                source: "default".into(),
                reason: "test".into(),
            },
            via: None,
        })
        .unwrap();
    core.store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    assert!(core.store.thread(&thread).unwrap().active_run.is_none());
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    wait_wake(&core, &starts, 1, &thread).await;
    let snap = snapshot(&core, &project);
    assert_eq!(starts.load(Ordering::SeqCst), 1, "CI wake still happens");
    assert_eq!(consecutive(&core, &thread), 1);
    assert_eq!(
        ci_count(&core, &thread),
        Some(1),
        "no skip advanced the count"
    );
    assert_eq!(snap.counters.suppressed_candidates, 0, "no risky skip");
    assert_eq!(snap.counters.suppressed_ci_rechecks, 0);
    assert_eq!(snap.counters.enqueue_failed, before.counters.enqueue_failed);
    assert_eq!(
        snap.counters.changed_candidates,
        before.counters.changed_candidates + 1
    );
    assert_eq!(
        snap.counters.suppression_reasons.get("approval_changed"),
        Some(&1)
    );
    let last = record(&core, &project);
    assert_eq!(last.class, "changed");
    assert!(last.changed.contains(&"approvals"), "{:?}", last.changed);
    assert_eq!(last.suppression_decision, Some("not_suppressed"));
    assert_eq!(last.suppression_reason, Some("approval_changed"));
    assert!(last.enqueued);
    assert!(skip_events(&core, &thread).is_empty());
    assert!(no_pending_batch(&core, &thread));
    assert!(core.store.list_queue(&thread).unwrap().is_empty());
    core.runs.shutdown().await;
}

/// An oversized pending-CI trigger makes the ten-field probe `unavailable`/`trigger_missing`:
/// the gate fails open and wakes, with no baseline advance and no skip.
#[tokio::test]
async fn trigger_missing_fails_open_and_wakes() {
    tokio::time::pause();
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with(&dir, starts.clone());
    core.set_wake_suppression_enabled(true);
    let (project, thread) = setup(&core, &dir, vec!["check".into()]).await;
    // A pending-CI prior longer than the 4,096-byte trigger bound; no spaces, so pending() still
    // parses the marker and the otherwise-valid recheck reaches the gate.
    let prior = "a".repeat(4_100);
    core.store
        .insert_crew_goal_record(
            &thread,
            None,
            goal(vec![ci_attempt_prior(&prior)], vec!["check"]),
        )
        .unwrap();
    seed_ci_baseline(&core, &thread).await;
    assert_eq!(
        snapshot(&core, &project).baselines,
        0,
        "oversized trigger has no baseline"
    );
    let before = snapshot(&core, &project);
    core.schedule_goal_ci_recheck(&thread, &prior);
    settle(8).await;
    tick(30).await;
    wait_wake(&core, &starts, 1, &thread).await;
    let snap = snapshot(&core, &project);
    assert_eq!(starts.load(Ordering::SeqCst), 1, "fail open still wakes");
    assert_eq!(consecutive(&core, &thread), 1);
    assert_eq!(ci_count(&core, &thread), Some(1));
    assert_eq!(
        snap.baselines, 0,
        "trigger-missing never advances a baseline"
    );
    assert_eq!(snap.counters.suppressed_candidates, 0);
    assert_eq!(
        snap.counters.unavailable_candidates,
        before.counters.unavailable_candidates + 1
    );
    assert_eq!(
        snap.counters.suppression_reasons.get("trigger_missing"),
        Some(&1)
    );
    let last = record(&core, &project);
    assert_eq!(last.class, "unavailable");
    assert_eq!(last.condition, Some("trigger_missing"));
    assert_eq!(last.suppression_decision, Some("not_suppressed"));
    assert_eq!(last.suppression_reason, Some("trigger_missing"));
    assert!(last.enqueued);
    assert!(skip_events(&core, &thread).is_empty());
    assert!(no_pending_batch(&core, &thread));
    assert!(core.store.list_queue(&thread).unwrap().is_empty());
    core.runs.shutdown().await;
}

/// Non-empty lead queue: the live gate itself refuses with `queue_failure`; on the timer path
/// the existing pre-guard pauses the goal before the gate (no wake, no skip, no event, count and
/// budget unchanged, queue kept).
#[tokio::test]
async fn non_empty_lead_queue_is_queue_failure_and_pre_guard_pauses_without_skip() {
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
    core.store
        .enqueue(&thread, "queued follow-up", &[], &ModelSelection::default())
        .unwrap();
    assert_eq!(core.store.list_queue(&thread).unwrap().len(), 1);
    assert!(matches!(
        gate_outcome(&core, &thread, "deliver-1", "run1"),
        CiGateOutcome::Wake(WakeSuppressionReason::QueueFailure)
    ));
    let before = snapshot(&core, &project);
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    let paused = goal_state(&core, &thread);
    assert_eq!(paused, "paused");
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
        "pre-guard pauses, no wake"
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
    assert_eq!(
        core.store.list_queue(&thread).unwrap().len(),
        1,
        "queue kept"
    );
    assert!(no_pending_batch(&core, &thread));
    core.runs.shutdown().await;
}

/// Active lead run: the live gate refuses with `queue_failure`; on the timer path the existing
/// guard returns because the lead is already running (no wake/pause/skip, count and budget
/// unchanged). The run is then finished to leave no store rows behind.
#[tokio::test]
async fn active_lead_run_is_queue_failure_and_pre_guard_returns_without_skip() {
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
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &thread,
            prompt: "active lead run guard test",
            actor: "test",
        })
        .unwrap();
    assert!(core.store.thread(&thread).unwrap().active_run.is_some());
    assert!(matches!(
        gate_outcome(&core, &thread, "deliver-1", "run1"),
        CiGateOutcome::Wake(WakeSuppressionReason::QueueFailure)
    ));
    let before = snapshot(&core, &project);
    core.schedule_goal_ci_recheck(&thread, "run1");
    settle(8).await;
    tick(30).await;
    assert_eq!(
        starts.load(Ordering::SeqCst),
        0,
        "active lead is already running"
    );
    assert_eq!(
        goal_state(&core, &thread),
        "active",
        "no pause for an active lead"
    );
    assert_eq!(ci_count(&core, &thread), Some(1));
    assert_eq!(consecutive(&core, &thread), 0);
    let after = snapshot(&core, &project);
    assert_eq!(after.counters, before.counters);
    assert_eq!(after.records.len(), before.records.len());
    assert!(skip_events(&core, &thread).is_empty());
    assert!(no_pending_batch(&core, &thread));
    core.store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    core.runs.shutdown().await;
}

/// Untrusted project: the live gate refuses with `permission_changed`; on the timer path the
/// existing pre-guard pauses before the gate (no wake/skip/event, count/budget unchanged). Uses
/// the public test-support store helper to revoke trust after the baseline.
#[tokio::test]
async fn untrusted_project_is_permission_changed_and_pre_guard_pauses_without_skip() {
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
    core.store.untrust_project_for_test(&project);
    assert!(!core.store.project(&project).unwrap().trusted);
    assert!(matches!(
        gate_outcome(&core, &thread, "deliver-1", "run1"),
        CiGateOutcome::Wake(WakeSuppressionReason::PermissionChanged)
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
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(ci_count(&core, &thread), Some(1));
    assert_eq!(consecutive(&core, &thread), 0);
    let after = snapshot(&core, &project);
    assert_eq!(after.counters, before.counters);
    assert_eq!(after.records.len(), before.records.len());
    assert!(skip_events(&core, &thread).is_empty());
    assert!(no_pending_batch(&core, &thread));
    assert!(core.store.list_queue(&thread).unwrap().is_empty());
    core.runs.shutdown().await;
}
