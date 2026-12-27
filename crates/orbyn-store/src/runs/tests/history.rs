use super::{RunState, Store, json, open, thread};

fn create_task(store: &Store, tid: &str) {
    let bound = store.thread(tid).unwrap();
    let task = serde_json::from_value(json!({
        "id": "daily", "project_id": bound.project_id, "thread_id": tid, "name": "Daily",
        "prompt": "go", "engine": "codex", "schedule": {"kind": "webhook"},
        "enabled": true, "created_at": crate::util::now(), "last_status": "never"
    }))
    .unwrap();
    store
        .save_task_with_target(&task, None, None, Some(&bound))
        .unwrap();
}

fn queue(store: &Store, tid: &str) -> (String, String) {
    let bound = store.thread(tid).unwrap();
    let firing = store.begin_task_run("daily", "manual").unwrap();
    let queued = store.enqueue_scheduled(&bound, "go").unwrap();
    (firing, queued.id)
}

fn link(store: &Store, tid: &str, (id, queued): &(String, String)) {
    store
        .finish_task_run(id, Some(tid), Some(queued), "started", None)
        .unwrap();
}

#[test]
fn task_history_keeps_the_admitted_checkout_across_writer_recovery_and_restart() {
    let (dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    store
        .writer()
        .execute(
            "UPDATE threads SET cwd='/tree/src', worktree_path='/tree',
         worktree_branch='feature', worktree_base='main' WHERE id=?1",
            [&tid],
        )
        .unwrap();
    create_task(&store, &tid);
    let firing = queue(&store, &tid);
    // On an idle thread, drain can admit before the firing records its queue ID.
    let (run, _) = store.admit_next(&tid, "tester").unwrap().unwrap();
    store.set_engine_session(&run.id, "session").unwrap();
    store
        .finish_run(&run.id, RunState::Failed, Some("Codex session busy: wait"))
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE threads SET cwd='/repo', worktree_path=NULL,
         worktree_branch=NULL, worktree_base=NULL WHERE id=?1",
            [&tid],
        )
        .unwrap();
    link(&store, &tid, &firing);
    let input = store.writer_recovery_input(&tid, &run.id, "codex").unwrap();
    let retry = store
        .admit_writer_recovery(&tid, &run.id, &input, "tester")
        .unwrap();
    store
        .finish_run(&retry.id, RunState::Completed, None)
        .unwrap();
    let other = store
        .add_project(crate::NewProject {
            path: "/other",
            name: "other",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE threads SET project_id=?2, cwd='/other' WHERE id=?1",
            [&tid, &other.id],
        )
        .unwrap();
    drop(store);

    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-b").unwrap();
    let history = store.task_runs("daily").unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].outcome, "completed");
    let saved = history[0].destination.as_ref().unwrap();
    assert_eq!(saved.project_id, project);
    assert_eq!(saved.cwd, "/tree/src");
    assert_eq!(saved.branch.as_deref(), Some("feature"));
}

#[test]
fn task_history_distinguishes_a_plain_checkout_from_unknown_and_never_started() {
    let (_dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    create_task(&store, &tid);
    let pending = queue(&store, &tid);
    link(&store, &tid, &pending);
    let latest = || store.task_runs("daily").unwrap().remove(0);
    assert_eq!(latest().outcome, "queued");
    assert!(latest().destination.is_none());
    store.remove_queued(&pending.1).unwrap();
    assert_eq!(latest().outcome, "cancelled");
    assert!(latest().destination.is_none());

    let firing = queue(&store, &tid);
    link(&store, &tid, &firing);
    let (run, _) = store.admit_next(&tid, "tester").unwrap().unwrap();
    let saved = latest().destination.unwrap();
    assert_eq!(saved.project_id, project);
    assert_eq!(saved.cwd, "/repo");
    assert!(saved.branch.is_none());
    store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();

    // Runs admitted before checkout capture still have a queue link, but no evidence.
    store
        .writer()
        .execute(
            "UPDATE runs SET queued_destination=NULL WHERE id=?1",
            [&run.id],
        )
        .unwrap();
    assert_eq!(latest().outcome, "completed");
    assert!(latest().destination.is_none());
    store
        .record_task_run("daily", "manual", None, "refused", Some("busy"))
        .unwrap();
    assert_eq!(latest().outcome, "refused");
    assert!(latest().destination.is_none());
}

#[test]
fn task_history_does_not_capture_ordinary_chat_or_crew_destinations() {
    let (_dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    create_task(&store, &tid);
    for enqueue in [Store::enqueue, Store::enqueue_crew_note] {
        enqueue(&store, &tid, "go", &[], &Default::default()).unwrap();
        let (run, _) = store.admit_next(&tid, "tester").unwrap().unwrap();
        let saved: Option<String> = store
            .reader()
            .query_row(
                "SELECT queued_destination FROM runs WHERE id=?1",
                [&run.id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(saved.is_none());
        store
            .finish_run(&run.id, RunState::Completed, None)
            .unwrap();
    }
}

#[test]
fn task_history_upgrade_keeps_old_runs_and_waiting_prompts_unknown() {
    let (dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    create_task(&store, &tid);
    let completed = queue(&store, &tid);
    link(&store, &tid, &completed);
    let (run, _) = store.admit_next(&tid, "tester").unwrap().unwrap();
    store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    let pending = queue(&store, &tid);
    link(&store, &tid, &pending);
    drop(store);

    // Restore the pre-capture schema without assuming a migration number.
    let path = dir.path().join("orbyn.sqlite3");
    let migration = crate::MIGRATIONS
        .iter()
        .find(|(_, sql)| *sql == crate::store_sql!("automations/task_run_destination.sql"))
        .unwrap()
        .0;
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "ALTER TABLE queued_messages DROP COLUMN scheduled;
                      ALTER TABLE runs DROP COLUMN queued_destination;",
    )
    .unwrap();
    assert_eq!(
        db.execute(
            "DELETE FROM schema_migrations WHERE version = ?1",
            [migration]
        )
        .unwrap(),
        1
    );
    drop(db);

    let store = Store::open(&path, "epoch-b").unwrap();
    let (run, message) = store.admit_next(&tid, "tester").unwrap().unwrap();
    assert_eq!(message.id, pending.1);
    store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    let old = store.task_runs("daily").unwrap();
    assert_eq!(old.len(), 2);
    assert!(
        old.iter()
            .all(|row| row.outcome == "completed" && row.destination.is_none())
    );

    let fresh = queue(&store, &tid);
    link(&store, &tid, &fresh);
    store.admit_next(&tid, "tester").unwrap().unwrap();
    let latest = store.task_runs("daily").unwrap().remove(0);
    assert_eq!(latest.id, fresh.0);
    assert_eq!(latest.destination.unwrap().cwd, "/repo");
}

#[test]
fn switching_harness_models_clears_live_and_replayed_context_but_not_billing() {
    use orbyn_contracts::{AgUiEvent, ThreadUsage, UpdateThread};
    for engine in ["orbyn-harness", "codex"] {
        let (_dir, store, project) = open();
        let id = thread(&store, &project, engine, Some("a"));
        let run = store
            .admit_run(super::Admission {
                thread_id: &id,
                prompt: "hello",
                actor: "tester",
            })
            .unwrap();
        store.mark_starting(&run.id).unwrap();
        store.mark_running(&run.id).unwrap();
        let reading = ThreadUsage {
            total_tokens: Some(270),
            context_window: Some(500),
            raw: json!({"schema":"orbyn-harness-usage-v1","context_used_tokens":150}),
        };
        store.record_usage(&run.id, &reading).unwrap();
        store
            .finish_run(&run.id, RunState::Completed, None)
            .unwrap();
        let select = |model: &str| {
            store
                .update_thread(
                    &id,
                    &UpdateThread {
                        model: Some(model.into()),
                        ..Default::default()
                    },
                    "tester",
                )
                .unwrap()
        };
        select("a");
        assert_eq!(store.usage(&id).unwrap(), Some(reading.clone()));
        select("unknown-b");
        let latest = store.latest_custom_event_row(&id, "usage").unwrap();
        if engine == "orbyn-harness" {
            assert!(store.usage(&id).unwrap().is_none());
            assert!(
                matches!(latest.unwrap().event, AgUiEvent::Custom {value,..} if value.is_null())
            );
        } else {
            assert_eq!(store.usage(&id).unwrap(), Some(reading));
            assert!(latest.is_none());
        }
        assert_eq!(
            store.thread_cumulative_tokens(&id).unwrap().tokens_total,
            Some(270)
        );
    }
}
