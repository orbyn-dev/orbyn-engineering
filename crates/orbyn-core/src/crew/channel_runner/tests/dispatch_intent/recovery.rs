use super::*;

#[tokio::test]
async fn recent_missing_reservation_is_not_stolen_and_old_orphan_is_recovered() {
    let dir = TempDir::new();
    let (core, _starts, release) = blocking_core(&dir).await;
    let (project_id, thread_id, binding) =
        setup(&core, &dir, vec![test_bot(BotEffort::Default)]).await;
    let bot = test_bot(BotEffort::Default);
    let key = canonical_key(
        &binding,
        &bot,
        PREFIX,
        "crash-key",
        None,
        None,
        &[],
        false,
        None,
    );
    let now = crate::util::unix_now();
    core.store
        .reserve_crew_dispatch(
            &key,
            &project_id,
            &thread_id,
            "task-stale",
            None,
            None,
            "builder",
            now,
        )
        .unwrap();
    let recent = core
        .crew_delegate_tool(
            &binding,
            &json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"crash-key"}),
        )
        .await
        .unwrap();
    assert_eq!(recent["existing"], true, "{recent}");
    assert_eq!(recent["task_id"], "task-stale");
    assert_eq!(
        recent["prior_assignment"]["state"], "dispatching",
        "{recent}"
    );
    assert!(core.store.list_crew_bot_queue_items().unwrap().is_empty());
    assert!(core.crew.bot_drain.thread_snapshots(&thread_id).is_empty());

    let old = core
        .store
        .reserve_crew_dispatch(
            &canonical_key(
                &binding,
                &bot,
                "old orphan prompt",
                "orphan-key",
                None,
                None,
                &[],
                false,
                None,
            ),
            &project_id,
            &thread_id,
            "task-orphan",
            None,
            None,
            "builder",
            now - 120,
        )
        .unwrap();
    assert!(matches!(old, orbyn_store::DispatchReservation::Reserved));
    let recovered = core
        .crew_delegate_tool(
            &binding,
            &json!({"bot":"builder", "prompt":"old orphan prompt", "dispatch_key":"orphan-key"}),
        )
        .await
        .unwrap();
    assert_eq!(recovered["dispatched"], true, "{recovered}");
    assert_eq!(recovered["existing"], false, "{recovered}");
    let recovered_task = recovered["task_id"].as_str().unwrap();
    let row = core
        .store
        .crew_dispatch_intent(&canonical_key(
            &binding,
            &bot,
            "old orphan prompt",
            "orphan-key",
            None,
            None,
            &[],
            false,
            None,
        ))
        .unwrap()
        .unwrap();
    assert_eq!(row.task_id, recovered_task);
    assert_ne!(row.task_id, "task-orphan");
    release.notify_one();
    core.runs.shutdown().await;
}

#[tokio::test]
async fn reservation_store_failure_and_dispatch_failure_release_cleanly() {
    let dir = TempDir::new();
    let (core, _starts, release) = blocking_core(&dir).await;
    let (project_id, thread_id, binding) =
        setup(&core, &dir, vec![test_bot(BotEffort::Default)]).await;
    let conn = rusqlite::Connection::open(dir.path().join("data/orbyn.sqlite3")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_dispatch_intent BEFORE INSERT ON crew_dispatch_intents
         BEGIN SELECT RAISE(ABORT, 'dispatch store unavailable test'); END;",
    )
    .unwrap();
    let error = core
        .crew_delegate_tool(
            &binding,
            &json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"store-fail-key"}),
        )
        .await
        .expect_err("store failure must fail closed");
    assert!(
        error.message.contains("dispatch_store_unavailable"),
        "{error:?}"
    );
    assert!(core.store.list_crew_bot_queue_items().unwrap().is_empty());
    assert_eq!(
        core.store.crew_dispatch_intent_count(&project_id).unwrap(),
        0
    );

    conn.execute_batch("DROP TRIGGER fail_dispatch_intent;")
        .unwrap();
    drop(conn);
    core.crew
        .bot_drain
        .register_dormant(&thread_id, &project_id, "builder");
    core.crew
        .bot_drain
        .retire_session(&thread_id, "builder")
        .unwrap();
    let error = core
        .crew_delegate_tool(
            &binding,
            &json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"retired-key"}),
        )
        .await
        .expect_err("retired dispatch must fail after reserving");
    assert!(error.message.contains("retired"), "{error:?}");
    let bot = test_bot(BotEffort::Default);
    let resumed_key = canonical_key(
        &binding,
        &bot,
        PREFIX,
        "retired-key",
        None,
        None,
        &[],
        false,
        None,
    );
    assert!(
        core.store
            .crew_dispatch_intent(&resumed_key)
            .unwrap()
            .is_none(),
        "reservation must be released"
    );
    release.notify_one();
    core.runs.shutdown().await;
}
