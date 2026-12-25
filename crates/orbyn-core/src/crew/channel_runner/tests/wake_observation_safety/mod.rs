//! Order 4 Slice A safety proof at the hook level: probe adds no wake-state or other store
//! writes, fails open on enqueue failure, and records redacted closed codes only. The broad
//! differential, idle-goal, and CI-recheck replay matrix lives in `wake_observation/batching.rs`.

use orbyn_contracts::{RunState, UpdateThread};

use super::wake_observation::add_project_thread;
use super::{TempDir, stub_core};
use crate::crew::channel_runner::wake_observation::WakeEdge;

#[tokio::test]
async fn probe_adds_no_writes_fails_open_and_records_no_ids() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project, thread) = add_project_thread(&core, &dir, "project", Vec::new()).await;
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&thread, "pending-run", "pending-task");
        reg.wake
            .on_parent_run_ended(&thread, "pending-run", RunState::Completed, 20);
        assert!(reg.wake.reserve_goal_wake(&thread, 20));
    }
    core.persist_crew_wake_state();
    let wake_before = {
        let reg = core.crew.channel_runs.lock().unwrap();
        (
            reg.wake.consecutive_wakes_for(&thread),
            reg.wake.has_pending_batches(&thread),
            format!("{:?}", reg.wake.snapshot()),
        )
    };
    let settings = core.store.crew_channel_wake_state().unwrap();
    let queue = core.store.list_queue(&thread).unwrap().len();
    let events = core.store.events_after(&thread, 0, 500).unwrap().len();
    // Redaction: identifiers in edge inputs never appear in the recorded view.
    let secret = "secret-token-should-not-appear";
    let pending = core.observe_wake_before(
        &thread,
        WakeEdge::ReviewNotice {
            subject: format!("subject-{secret}"),
            notice: format!("notice-{secret}"),
        },
    );
    core.commit_wake_observation(pending, true);
    let snapshot = core.wake_observation_snapshot(&project);
    let debug = format!("{snapshot:?}");
    for forbidden in [
        secret,
        project.as_str(),
        thread.as_str(),
        "goal-safety",
        "deliver-1",
    ] {
        assert!(!debug.contains(forbidden), "snapshot leaked {forbidden}");
    }
    let wake_after = {
        let reg = core.crew.channel_runs.lock().unwrap();
        (
            reg.wake.consecutive_wakes_for(&thread),
            reg.wake.has_pending_batches(&thread),
            format!("{:?}", reg.wake.snapshot()),
        )
    };
    assert_eq!(
        wake_before, wake_after,
        "probe/commit mutated wake coordinator state"
    );
    assert_eq!(core.store.crew_channel_wake_state().unwrap(), settings);
    assert_eq!(core.store.list_queue(&thread).unwrap().len(), queue);
    assert_eq!(
        core.store.events_after(&thread, 0, 500).unwrap().len(),
        events
    );
    assert_eq!(core.wake_observation_baseline_count(), 1);
    // Fail open on the existing enqueue failure path: archived thread refuses the note and the
    // baseline is neither advanced nor counted as a saved call.
    core.update_thread(
        &thread,
        &UpdateThread {
            archived: Some(true),
            ..Default::default()
        },
        "test",
    )
    .unwrap();
    let refused = core.enqueue_for_lead_wake(
        &thread,
        "<crew-review task=\"t\" trust=\"data\">\nreview\n</crew-review>",
        WakeEdge::ReviewNotice {
            subject: "subject-fail".into(),
            notice: "review:fail:1".into(),
        },
    );
    assert!(
        refused.is_err(),
        "archived thread must keep refusing the enqueue"
    );
    let snapshot = core.wake_observation_snapshot(&project);
    let last = snapshot.records.last().unwrap();
    assert_eq!(last.edge, "review_notice");
    assert!(!last.enqueued);
    assert_eq!(snapshot.counters.enqueue_failed, 1);
    assert_eq!(snapshot.counters.saved_chief_calls_observed, 0);
    assert_eq!(
        snapshot.baselines, 0,
        "archiving clears the baseline; the failed enqueue must not advance one"
    );
}
