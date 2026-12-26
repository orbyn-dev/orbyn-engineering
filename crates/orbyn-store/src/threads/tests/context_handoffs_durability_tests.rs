//! Migration 160 replay, restart, rollback, and retry durability tests for context handoffs.

use orbyn_contracts::{HandoffStatus, ProviderThreadSessionWatermark, RunState};

use super::context_handoffs_tests::sample_handoff;
use crate::Store;
use crate::migrations;
use crate::tests::{admit, fixture};

#[test]
fn migration_160_replay_and_restart_preserve_handoffs_across_rollback_and_failed_runs() {
    let f = fixture();
    let path = f.path.clone();
    let thread_id = f.thread.clone();
    let handoff = sample_handoff("h-durable", &thread_id, "2026-12-21T00:00:01Z");
    let watermark = ProviderThreadSessionWatermark {
        thread_id: thread_id.clone(),
        engine: "claude".into(),
        engine_session: Some("sess-durable".into()),
        last_seen_run_ordinal: 1,
        last_seen_seq: 12,
        last_used_tokens: Some(1_200),
        last_max_tokens: Some(200_000),
        auto_compact_threshold: Some(160_000),
        updated_at: "2026-12-21T00:00:02Z".into(),
    };
    f.store.create_context_handoff(&handoff).unwrap();
    f.store
        .upsert_provider_session_watermark(&watermark)
        .unwrap();

    // (a) Migration 160 replay on an already-migrated DB is idempotent and preserves data.
    f.store
        .writer()
        .execute("DELETE FROM schema_migrations WHERE version = 160", [])
        .unwrap();
    drop(f.store);

    let replayed = Store::open(&path, "epoch-replay").unwrap();
    let replayed_version: i64 = replayed
        .reader()
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(replayed_version, migrations::MIGRATIONS.last().unwrap().0);
    assert_eq!(
        replayed.latest_ready_context_handoff(&thread_id).unwrap(),
        Some(handoff.clone())
    );
    assert_eq!(
        replayed
            .provider_session_watermark(&thread_id, "claude")
            .unwrap(),
        Some(watermark.clone())
    );

    // Rolled-back write leaves the ready handoff and watermark intact.
    let err = replayed
        .commit::<()>(|tx, _| {
            tx.execute(
                "UPDATE context_handoffs SET status = 'superseded' WHERE id = ?1",
                [&handoff.id],
            )?;
            Err(crate::error::CoreError::Invalid(
                "simulated interrupted write".into(),
            ))
        })
        .unwrap_err();
    assert!(err.to_string().contains("simulated interrupted write"));
    drop(replayed);

    // (b) Closing and reopening Store (simulated process restart) preserves ready handoff + watermark.
    let restarted = Store::open(&path, "epoch-restart-1").unwrap();
    assert_eq!(
        restarted.latest_ready_context_handoff(&thread_id).unwrap(),
        Some(handoff.clone())
    );
    assert_eq!(
        restarted
            .provider_session_watermark(&thread_id, "claude")
            .unwrap(),
        Some(watermark)
    );

    // (c) Failed and cancelled runs leave the Ready handoff intact across another restart.
    let r_fail = admit(&restarted, &thread_id).unwrap();
    restarted.mark_starting(&r_fail.id).unwrap();
    restarted.mark_running(&r_fail.id).unwrap();
    restarted
        .finish_run(&r_fail.id, RunState::Failed, Some("boom"))
        .unwrap();

    let r_cancel = admit(&restarted, &thread_id).unwrap();
    restarted.mark_starting(&r_cancel.id).unwrap();
    restarted.mark_running(&r_cancel.id).unwrap();
    restarted
        .finish_run(&r_cancel.id, RunState::Cancelled, None)
        .unwrap();
    drop(restarted);

    let after_failures = Store::open(&path, "epoch-restart-2").unwrap();
    assert_eq!(
        after_failures
            .latest_ready_context_handoff(&thread_id)
            .unwrap(),
        Some(handoff.clone())
    );

    // Subsequent retry consumes the handoff exactly once (zero duplicate delivery).
    let r_retry = admit(&after_failures, &thread_id).unwrap();
    after_failures.mark_starting(&r_retry.id).unwrap();
    after_failures.mark_running(&r_retry.id).unwrap();
    assert!(
        after_failures
            .consume_context_handoff(&handoff.id, &r_retry.id)
            .unwrap()
    );
    assert!(
        !after_failures
            .consume_context_handoff(&handoff.id, "run-dup")
            .unwrap()
    );
    after_failures
        .finish_run(&r_retry.id, RunState::Completed, None)
        .unwrap();

    assert_eq!(
        after_failures
            .latest_ready_context_handoff(&thread_id)
            .unwrap(),
        None
    );
    let consumed = after_failures
        .get_context_handoff(&handoff.id)
        .unwrap()
        .unwrap();
    assert_eq!(consumed.status, HandoffStatus::Consumed);
    assert_eq!(
        consumed.consumed_by_run_id.as_deref(),
        Some(r_retry.id.as_str())
    );
    assert!(
        !after_failures
            .consume_context_handoff(&handoff.id, "run-late")
            .unwrap()
    );
}

fn seed_sessions(store: &Store, thread: &str) -> ProviderThreadSessionWatermark {
    let run = crate::tests::running(store, thread);
    store.set_engine_session(&run, "old").unwrap();
    store.finish_run(&run, RunState::Completed, None).unwrap();
    let active = ProviderThreadSessionWatermark {
        thread_id: thread.into(),
        engine: store.thread(thread).unwrap().engine,
        engine_session: Some("old".into()),
        last_seen_run_ordinal: 1,
        last_seen_seq: store.latest_seq(thread).unwrap(),
        last_used_tokens: None,
        last_max_tokens: None,
        auto_compact_threshold: None,
        updated_at: "2026-12-21T00:00:02Z".into(),
    };
    store.upsert_provider_session_watermark(&active).unwrap();
    let other = ProviderThreadSessionWatermark {
        engine: "claude".into(),
        engine_session: Some("keep".into()),
        ..active
    };
    store.upsert_provider_session_watermark(&other).unwrap();
    other
}

#[test]
fn manual_restart_keeps_the_handoff_and_only_other_providers_sessions() {
    let f = fixture();
    let other = seed_sessions(&f.store, &f.thread);
    f.store.set_handoff(&f.thread, "carry forward").unwrap();
    assert_eq!(f.store.engine_session(&f.thread).unwrap(), None);
    assert_eq!(
        f.store.pending_handoff(&f.thread).unwrap().as_deref(),
        Some("carry forward")
    );
    assert_eq!(
        f.store.list_provider_session_watermarks(&f.thread).unwrap(),
        vec![other]
    );
}

#[test]
fn clean_retry_forgets_only_the_active_providers_session() {
    let f = fixture();
    let other = seed_sessions(&f.store, &f.thread);
    f.store.clear_engine_session(&f.thread).unwrap();
    assert_eq!(f.store.engine_session(&f.thread).unwrap(), None);
    assert_eq!(f.store.pending_handoff(&f.thread).unwrap(), None);
    assert_eq!(
        f.store.list_provider_session_watermarks(&f.thread).unwrap(),
        vec![other]
    );
}

#[test]
fn native_rewind_keeps_the_rolled_back_session_but_forgets_discarded_provider_turns() {
    for new_session in [None, Some("forked")] {
        let f = fixture();
        let other = seed_sessions(&f.store, &f.thread);
        let through = f.store.latest_seq(&f.thread).unwrap();
        let run = crate::tests::running(&f.store, &f.thread);
        f.store.set_engine_session(&run, "old").unwrap();
        f.store.finish_run(&run, RunState::Completed, None).unwrap();
        // A cancelled turn may have reached the other provider without
        // advancing its last completed watermark beyond the retained history.
        assert_eq!(other.last_seen_seq, through);
        assert!(f.store.latest_seq(&f.thread).unwrap() > through);
        let moved = new_session.map(|new_session| crate::NativeSessionMove {
            before_run_id: &run,
            old_session: "old",
            new_session,
        });
        f.store
            .record_rewind(
                &f.thread,
                through,
                None,
                moved,
                &crate::AuditRecord {
                    actor: "tester".into(),
                    action: "thread.rewind".into(),
                    target: f.thread.clone(),
                    decision: None,
                    source: "user".into(),
                    thread_id: Some(f.thread.clone()),
                    run_id: Some(run.clone()),
                    detail: serde_json::json!({}),
                },
                true,
            )
            .unwrap();
        assert_eq!(
            f.store.engine_session(&f.thread).unwrap().as_deref(),
            Some(new_session.unwrap_or("old"))
        );
        assert_eq!(f.store.pending_handoff(&f.thread).unwrap(), None);
        let remaining = f.store.list_provider_session_watermarks(&f.thread).unwrap();
        assert!(remaining.iter().all(|wm| wm.engine != other.engine));
        assert_eq!(remaining.len(), usize::from(new_session.is_none()));
    }
}
