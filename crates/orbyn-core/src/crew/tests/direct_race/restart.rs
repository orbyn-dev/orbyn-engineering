//! Removed direct rows and same-id retries across a restart.

use super::*;

#[test]
fn removed_row_is_idempotent_across_restart_and_a_same_id_retry_reuses_one_row() {
    let dir = crate::testing::TempDir::new();
    let data = dir.path().join("data");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let store = Arc::new(Store::open(&data.join("orbyn.sqlite3"), "seed").unwrap());
    let project = store
        .add_project(NewProject {
            path: &repo.to_string_lossy(),
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: repo.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    store
        .save_project_crew_profile(
            &ProjectCrewProfile {
                project_id: project.id.clone(),
                state: ProjectCrewProfileState::Ready,
                stale_reasons: Vec::new(),
                default_thread_mode: Some(CrewThreadMode::Team),
                chief_comms_mode: None,
                work_mode: CrewWorkMode::Isolated,
                max_parallel_bots: 4,
                turn_budget: 20,
                chief_wake_ceiling: None,
                execution_policy: None,
                cleanup_worktrees: true,
                max_depth: 1,
                checks: Vec::new(),
                detected_stack: Vec::new(),
                roster: vec![builder()],
                updated_at: None,
                bot_sunglasses: Default::default(),
            },
            "test",
        )
        .unwrap();
    let new_message = || NewDirectBotMessage {
        thread_id: &thread.id,
        project_id: &project.id,
        bot_id: "builder",
        client_message_id: "client-restart-removed",
        action: DirectBotAction::Send,
    };
    let (removed, _) = store.begin_direct_bot_message(new_message()).unwrap();
    store
        .set_direct_bot_message(
            &removed.id,
            DirectBotMessageStatus::Declined,
            Some("task-old"),
            None,
            Some("Removed before it started."),
        )
        .unwrap();
    drop(store);

    // Restart: the removed row is durable and a repeated DELETE stays idempotent, with no queue item.
    let mut config = CoreConfig::new(data.clone(), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = crate::Core::open(config).unwrap();
    assert_eq!(
        core.store
            .direct_bot_message(&removed.id)
            .unwrap()
            .unwrap()
            .status,
        DirectBotMessageStatus::Declined
    );
    let again = core
        .crew_remove_direct_bot_message(&thread.id, "builder", &removed.id)
        .unwrap();
    assert_eq!(again.message.id, removed.id);
    assert_eq!(again.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        again.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert!(
        core.store
            .pending_direct_bot_messages(Some(&thread.id))
            .unwrap()
            .is_empty()
    );
    assert!(core.store.list_crew_bot_queue_items().unwrap().is_empty());

    // Retrying the same client id after restart reuses the one durable row, and a removal of that
    // recreated row settles cleanly with no duplicate row or orphan queue entry.
    let (retried, replayed) = core.store.begin_direct_bot_message(new_message()).unwrap();
    assert!(!replayed, "a declined row is reset for an explicit retry");
    assert_eq!(retried.id, removed.id, "one durable row for one client id");
    assert_eq!(retried.status, DirectBotMessageStatus::Queued);
    core.store
        .set_direct_bot_message(
            &retried.id,
            DirectBotMessageStatus::Queued,
            Some("task-retry"),
            None,
            None,
        )
        .unwrap();
    let removed_again = core
        .crew_remove_direct_bot_message(&thread.id, "builder", &removed.id)
        .unwrap();
    assert_eq!(
        removed_again.message.status,
        DirectBotMessageStatus::Declined
    );
    assert_eq!(
        removed_again.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert!(core.store.list_crew_bot_queue_items().unwrap().is_empty());
    assert_eq!(
        core.crew_direct_bot_messages(&thread.id, "builder")
            .unwrap()
            .messages
            .iter()
            .filter(|row| row.client_message_id == "client-restart-removed")
            .count(),
        1
    );
    drop(core);

    // Reopen the durable state: one declined row, no queue rows, and a repeated DELETE is still
    // the same removed record (the restart left no orphan behind).
    let store = Store::open(&data.join("orbyn.sqlite3"), "reopen").unwrap();
    let row = store.direct_bot_message(&removed.id).unwrap().unwrap();
    assert_eq!(row.status, DirectBotMessageStatus::Declined);
    assert_eq!(row.reason.as_deref(), Some("Removed before it started."));
    assert!(store.list_crew_bot_queue_items().unwrap().is_empty());
    assert!(
        store
            .pending_direct_bot_messages(Some(&thread.id))
            .unwrap()
            .is_empty()
    );
    let (reopened, replayed) = store.begin_direct_bot_message(new_message()).unwrap();
    assert!(!replayed);
    assert_eq!(reopened.id, removed.id);
    store
        .set_direct_bot_message(
            &reopened.id,
            DirectBotMessageStatus::Declined,
            None,
            None,
            Some("Removed before it started."),
        )
        .unwrap();
    let count: i64 = rusqlite::Connection::open(data.join("orbyn.sqlite3"))
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM crew_direct_messages WHERE parent_thread_id = ?1 AND client_message_id = ?2",
            rusqlite::params![thread.id, "client-restart-removed"],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 1, "one durable row across restarts and retries");
}
