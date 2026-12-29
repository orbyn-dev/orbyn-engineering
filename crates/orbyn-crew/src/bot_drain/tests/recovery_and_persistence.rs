use std::sync::Arc;

use orbyn_contracts::{BotEffort, BotSessionState, DelegatedTaskState};

use super::super::{BotDrainScheduler, HelperModelOverride};
use super::item;
use orbyn_store::Store;

#[test]
fn set_active_worktree_and_abort_acquiring_handle_empty_and_non_empty_fifo() {
    let sched = BotDrainScheduler::new();

    // Cannot set_active_worktree before Acquiring.
    sched
        .enqueue(item("t-1", "th-1", "proj-1", "b1", true, vec![], None))
        .unwrap();
    assert!(
        sched
            .set_active_worktree("th-1", "b1", Some("/wt/b1".to_owned()))
            .is_err()
    );

    // Enqueue a second item so FIFO stays non-empty on first abort.
    sched
        .enqueue(item("t-2", "th-1", "proj-1", "b1", true, vec![], None))
        .unwrap();

    sched.try_acquire("th-1", "b1", 2).unwrap();
    assert_eq!(sched.peek_active_item("th-1", "b1").unwrap().task_id, "t-1");
    sched
        .set_active_worktree("th-1", "b1", Some("/wt/b1".to_owned()))
        .unwrap();
    assert_eq!(
        sched
            .peek_active_item("th-1", "b1")
            .unwrap()
            .worktree_path
            .as_deref(),
        Some("/wt/b1")
    );

    // Abort with remaining queued item -> Queued.
    let snap = sched.abort_acquiring("th-1", "b1").unwrap();
    assert_eq!(snap.state, BotSessionState::Queued);
    assert_eq!(snap.active_task_id, None);
    assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Failed));
    assert_eq!(snap.queued_task_ids, vec!["t-2"]);
    assert!(sched.peek_active_item("th-1", "b1").is_none());

    // Acquire t-2 and abort with empty queue -> Dormant.
    sched.try_acquire("th-1", "b1", 2).unwrap();
    let snap = sched.abort_acquiring("th-1", "b1").unwrap();
    assert_eq!(snap.state, BotSessionState::Dormant);
    assert_eq!(snap.active_task_id, None);
    assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Failed));
    assert!(snap.queued_task_ids.is_empty());
}

#[test]
fn settle_interrupted_turn_handles_compacting_waiting_approval_and_paused() {
    let sched = BotDrainScheduler::new();

    // 1. From Compacting with queued follow-up -> Queued, Stopped
    sched
        .enqueue(item(
            "t-1",
            "th-1",
            "proj-1",
            "b1",
            true,
            vec!["a.rs"],
            Some("/wt/1"),
        ))
        .unwrap();
    sched
        .enqueue(item(
            "t-2",
            "th-1",
            "proj-1",
            "b1",
            true,
            vec!["a.rs"],
            Some("/wt/1"),
        ))
        .unwrap();
    sched.try_acquire("th-1", "b1", 2).unwrap();
    sched.grant_execution("th-1", "b1").unwrap();
    sched.begin_compacting("th-1", "b1").unwrap();

    let snap = sched.settle_interrupted_turn("th-1", "b1", false).unwrap();
    assert_eq!(snap.state, BotSessionState::Queued);
    assert_eq!(snap.active_task_id, None);
    assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Stopped));
    assert_eq!(snap.queued_task_ids, vec!["t-2"]);

    // 2. From WaitingApproval with empty queue -> Dormant, Failed
    sched.try_acquire("th-1", "b1", 2).unwrap();
    sched.grant_execution("th-1", "b1").unwrap();
    sched.mark_waiting_approval("th-1", "b1").unwrap();

    let snap = sched.settle_interrupted_turn("th-1", "b1", true).unwrap();
    assert_eq!(snap.state, BotSessionState::Dormant);
    assert_eq!(snap.active_task_id, None);
    assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Failed));

    // 3. From Paused -> Dormant, Stopped (and releases write lease)
    sched
        .enqueue(item(
            "t-3",
            "th-1",
            "proj-1",
            "b1",
            true,
            vec!["a.rs"],
            Some("/wt/1"),
        ))
        .unwrap();
    sched.try_acquire("th-1", "b1", 2).unwrap();
    sched.grant_execution("th-1", "b1").unwrap();
    sched.pause("th-1", "b1").unwrap();

    let snap = sched.settle_interrupted_turn("th-1", "b1", false).unwrap();
    assert_eq!(snap.state, BotSessionState::Dormant);
    assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Stopped));

    // Write lease was released so another writer can acquire & execute on a.rs.
    sched
        .enqueue(item(
            "t-4",
            "th-1",
            "proj-1",
            "b2",
            true,
            vec!["a.rs"],
            Some("/wt/2"),
        ))
        .unwrap();
    sched.try_acquire("th-1", "b2", 2).unwrap();
    let snap2 = sched.grant_execution("th-1", "b2").unwrap();
    assert_eq!(snap2.state, BotSessionState::Executing);
}

#[test]
fn persisted_fifo_queue_survives_restart_and_clears_on_grant_or_stop() {
    let dir = orbyn_util::testing::TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "e1").unwrap());
    {
        let sched = BotDrainScheduler::with_store(store.clone()).unwrap();
        sched
            .enqueue(item(
                "t-1",
                "th-1",
                "proj-1",
                "builder",
                true,
                vec!["src/a.rs"],
                None,
            ))
            .unwrap();
        sched
            .enqueue(item(
                "t-2",
                "th-1",
                "proj-1",
                "builder",
                true,
                vec!["src/b.rs"],
                None,
            ))
            .unwrap();
        sched
            .enqueue(item(
                "t-3",
                "th-1",
                "proj-1",
                "reviewer",
                false,
                vec![],
                None,
            ))
            .unwrap();
    }

    // Simulate daemon restart: fresh BotDrainScheduler backed by the same SQLite store.
    let restored = BotDrainScheduler::with_store(store.clone()).unwrap();
    assert_eq!(restored.queued_projects(), vec!["proj-1".to_owned()]);
    let b_snap = restored.snapshot("th-1", "builder").unwrap();
    assert_eq!(b_snap.state, BotSessionState::Queued);
    assert_eq!(b_snap.queued_task_ids, vec!["t-1", "t-2"]);
    let r_snap = restored.snapshot("th-1", "reviewer").unwrap();
    assert_eq!(r_snap.state, BotSessionState::Queued);
    assert_eq!(r_snap.queued_task_ids, vec!["t-3"]);

    // Granting t-1 removes t-1 from SQLite while leaving t-2 and t-3 persisted.
    restored.try_acquire("th-1", "builder", 4).unwrap();
    restored.grant_execution("th-1", "builder").unwrap();
    let remaining: Vec<String> = store
        .list_crew_bot_queue_items()
        .unwrap()
        .into_iter()
        .map(|i| i.task_id)
        .collect();
    assert_eq!(remaining, vec!["t-2", "t-3"]);

    // Stopping reviewer drops its queued item from SQLite; stop_thread clears the rest.
    let stopped_r = restored.stop_bot("th-1", "reviewer").unwrap();
    assert_eq!(stopped_r.state, BotSessionState::Dormant);
    let remaining2: Vec<String> = store
        .list_crew_bot_queue_items()
        .unwrap()
        .into_iter()
        .map(|i| i.task_id)
        .collect();
    assert_eq!(remaining2, vec!["t-2"]);

    restored.stop_thread("th-1");
    assert!(store.list_crew_bot_queue_items().unwrap().is_empty());
}

#[test]
fn requeue_paused_and_retry_failed_task_cover_region_c_and_d_transitions() {
    let sched = BotDrainScheduler::new();
    sched
        .enqueue(item(
            "t-1",
            "th-1",
            "proj-1",
            "builder",
            true,
            vec!["src/a.rs"],
            None,
        ))
        .unwrap();
    sched.try_acquire("th-1", "builder", 2).unwrap();
    sched.grant_execution("th-1", "builder").unwrap();

    // WaitingApproval -> Stopped via stop_bot -> Paused
    sched.mark_waiting_approval("th-1", "builder").unwrap();
    let paused = sched.stop_bot("th-1", "builder").unwrap();
    assert_eq!(paused.state, BotSessionState::Paused);
    assert_eq!(paused.active_task_state, Some(DelegatedTaskState::Stopped));

    // Paused -> Queued via requeue_paused (front of FIFO so drain launches a real run)
    let requeued = sched
        .requeue_paused("th-1", "builder", Some("Continue t-1".to_owned()))
        .unwrap();
    assert_eq!(requeued.state, BotSessionState::Queued);
    assert_eq!(requeued.queued_task_ids, vec!["t-1"]);
    assert_eq!(
        sched.queued_sessions_for_project("proj-1"),
        vec![("th-1".to_owned(), "builder".to_owned())]
    );

    // Execute -> Fail -> Retry with model escalation on same bot
    sched.try_acquire("th-1", "builder", 2).unwrap();
    sched.grant_execution("th-1", "builder").unwrap();
    let failed = sched.fail_turn("th-1", "builder").unwrap();
    assert_eq!(failed.state, BotSessionState::Dormant);
    assert_eq!(failed.active_task_state, Some(DelegatedTaskState::Failed));

    let (retried_id, retried_snap) = sched
        .retry_failed_task(
            "th-1",
            "builder",
            None,
            None,
            Some(HelperModelOverride {
                provider: Some("claude".to_owned()),
                model: Some("opus".to_owned()),
                effort: Some(BotEffort::Max),
            }),
        )
        .unwrap();
    assert_eq!(retried_id, "t-1");
    assert_eq!(retried_snap.state, BotSessionState::Queued);
    let escalated = sched.queued_items("th-1", "builder");
    assert_eq!(escalated[0].provider.as_deref(), Some("claude"));
    assert_eq!(escalated[0].model.as_deref(), Some("opus"));

    // Execute -> Fail -> Reassign to another bot ("designer")
    sched.try_acquire("th-1", "builder", 2).unwrap();
    sched.grant_execution("th-1", "builder").unwrap();
    sched.fail_turn("th-1", "builder").unwrap();
    let (reassigned_id, reassigned_snap) = sched
        .retry_failed_task("th-1", "builder", Some("designer"), None, None)
        .unwrap();
    assert_eq!(reassigned_id, "t-1");
    assert_eq!(reassigned_snap.bot_id, "designer");
    assert_eq!(reassigned_snap.state, BotSessionState::Queued);
    assert_eq!(reassigned_snap.queued_task_ids, vec!["t-1"]);
}

#[test]
fn stop_bot_rejects_invalid_task_transition_instead_of_swallowing() {
    let sched = BotDrainScheduler::new();
    sched
        .enqueue(item("t-1", "th-1", "proj-1", "builder", true, vec![], None))
        .unwrap();
    sched.try_acquire("th-1", "builder", 2).unwrap();
    sched.grant_execution("th-1", "builder").unwrap();
    // Force an invalid active_task_state (`Completed -> Stopped` is forbidden by Region C).
    {
        let mut sessions = sched.sessions.lock().unwrap();
        let session = sessions
            .get_mut(&("th-1".to_owned(), "builder".to_owned()))
            .unwrap();
        session.active_task_state = Some(DelegatedTaskState::Completed);
    }
    let err = sched.stop_bot("th-1", "builder").unwrap_err();
    assert!(
        matches!(err, orbyn_util::error::CoreError::Invalid(_)),
        "{err:?}"
    );
    let snap = sched.snapshot("th-1", "builder").unwrap();
    assert_eq!(snap.state, BotSessionState::Executing);
    assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Completed));
}

#[test]
fn queue_persistence_delete_errors_propagate_and_roll_back_in_memory_state() {
    let dir = orbyn_util::testing::TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "e1").unwrap());
    let sched = BotDrainScheduler::with_store(store.clone()).unwrap();
    sched
        .enqueue(item("t-grant", "th-1", "proj-1", "b1", true, vec![], None))
        .unwrap();
    sched
        .enqueue(item("t-stop", "th-1", "proj-1", "b2", false, vec![], None))
        .unwrap();
    sched
        .enqueue(item(
            "t-settle",
            "th-1",
            "proj-1",
            "b3",
            false,
            vec![],
            None,
        ))
        .unwrap();
    sched.try_acquire("th-1", "b1", 4).unwrap();
    sched.try_acquire("th-1", "b3", 4).unwrap();

    // Simulate a SQLite failure on crew_bot_queue DELETE.
    store
        .writer_for_test()
        .execute_batch(
            "CREATE TRIGGER fail_queue_delete BEFORE DELETE ON crew_bot_queue
             BEGIN SELECT RAISE(ABORT, 'simulated queue delete failure'); END;",
        )
        .unwrap();

    // grant_execution propagates Err and rolls back Executing -> Queued so SQLite and memory match.
    let grant_err = sched.grant_execution("th-1", "b1").unwrap_err();
    assert!(
        grant_err
            .to_string()
            .contains("simulated queue delete failure")
    );
    let b1 = sched.snapshot("th-1", "b1").unwrap();
    assert_eq!(b1.state, BotSessionState::Queued);
    assert_eq!(b1.queued_task_ids, vec!["t-grant"]);

    // stop_bot on Queued propagates Err and rolls back Dormant -> Queued.
    let stop_err = sched.stop_bot("th-1", "b2").unwrap_err();
    assert!(
        stop_err
            .to_string()
            .contains("simulated queue delete failure")
    );
    let b2 = sched.snapshot("th-1", "b2").unwrap();
    assert_eq!(b2.state, BotSessionState::Queued);
    assert_eq!(b2.queued_task_ids, vec!["t-stop"]);

    // settle_interrupted_turn propagates Err while settling in-memory active item.
    let settle_err = sched
        .settle_interrupted_turn("th-1", "b3", true)
        .unwrap_err();
    assert!(
        settle_err
            .to_string()
            .contains("simulated queue delete failure")
    );
    let b3 = sched.snapshot("th-1", "b3").unwrap();
    assert_eq!(b3.state, BotSessionState::Dormant);
}
