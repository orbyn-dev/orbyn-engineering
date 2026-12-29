//! Regression tests ensuring tightened store readers propagate damaged JSON and read errors
//! instead of silently falling back to defaults or dropping rows.

use orbyn_contracts::{ChiefCommsMode, DirectBotAction};
use rusqlite::params;

use super::{admit, fixture, pending};
use crate::CoreError;
use crate::code_runs::NewCodeRun;
use crate::crew::NewDirectBotMessage;

#[test]
fn set_crew_thread_chief_comms_mode_errors_on_corrupt_previous_json() {
    let f = fixture();
    let key = format!("crew_chief_comms_mode:{}", f.thread);
    f.store.set_setting(&key, "{broken").unwrap();

    let err = f
        .store
        .set_crew_thread_chief_comms_mode(&f.thread, Some(ChiefCommsMode::ToolOnly), "user")
        .unwrap_err();
    assert!(
        matches!(err, CoreError::StoredDataDamaged(_)),
        "expected StoredDataDamaged, got {err:?}"
    );
}

#[test]
fn begin_crew_cancel_propagates_corrupt_crew_run_row_error() {
    let f = fixture();
    let task_id = "sha256:0000000000000000000000000000000000000000000000000000000000000001";
    f.store
        .writer()
        .execute(
            "INSERT INTO crew_tasks (id, crew_id, run_id, state, created_at, updated_at)
             VALUES (?1, 'crew-1', 'run-1', 'running', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [task_id],
        )
        .unwrap();
    f.store
        .writer()
        .execute(
            "INSERT INTO crew_runs (task_id, lead_thread_id, member, attempts)
             VALUES (?1, ?2, 'bot-1', 'corrupt')",
            params![task_id, f.thread],
        )
        .unwrap();

    let res = f.store.begin_crew_cancel(task_id, "user", None);
    assert!(
        matches!(res, Err(CoreError::Store(_))),
        "expected Store error from corrupt crew_runs row"
    );
}

#[test]
fn direct_bot_messages_errors_on_corrupt_attachments_json() {
    let f = fixture();
    let project_id = f.store.thread(&f.thread).unwrap().project_id;
    let (msg, _) = f
        .store
        .begin_direct_bot_message_with_attachments(
            NewDirectBotMessage {
                thread_id: &f.thread,
                project_id: &project_id,
                bot_id: "bot-1",
                client_message_id: "msg-1",
                action: DirectBotAction::Send,
            },
            &[],
        )
        .unwrap();
    f.store
        .writer()
        .execute(
            "UPDATE crew_direct_messages SET attachments = '{broken' WHERE id = ?1",
            [&msg.id],
        )
        .unwrap();

    let err = f
        .store
        .direct_bot_messages(&f.thread, "bot-1", 10)
        .unwrap_err();
    assert!(
        matches!(err, CoreError::Store(_)),
        "expected Store error on corrupt attachments JSON, got {err:?}"
    );
}

#[test]
fn approval_read_errors_on_corrupt_via_json() {
    let f = fixture();
    let run = admit(&f.store, &f.thread).unwrap();
    let approval = pending(&f.store, &run.id);
    f.store
        .writer()
        .execute(
            "UPDATE approvals SET via = '{broken' WHERE id = ?1",
            [&approval.id],
        )
        .unwrap();

    let err = f.store.approval(&approval.id).unwrap_err();
    assert!(
        matches!(err, CoreError::Store(_)),
        "expected Store error on corrupt approval.via JSON, got {err:?}"
    );
}

#[test]
fn settings_errors_on_corrupt_server_settings_json() {
    let f = fixture();
    f.store.set_setting("server_settings", "{broken").unwrap();

    let err = f.store.settings().unwrap_err();
    assert!(
        matches!(err, CoreError::Json(_)),
        "expected Json error, got {err:?}"
    );
}

#[test]
fn usage_errors_on_corrupt_thread_usage_json() {
    let f = fixture();
    f.store
        .writer()
        .execute(
            "UPDATE threads SET usage = '{broken' WHERE id = ?1",
            [&f.thread],
        )
        .unwrap();

    let err = f.store.usage(&f.thread).unwrap_err();
    assert!(
        matches!(err, CoreError::Json(_)),
        "expected Json error on corrupt threads.usage, got {err:?}"
    );
}

#[test]
fn code_run_errors_on_corrupt_logs_json() {
    let f = fixture();
    f.store
        .code_run_begin(&NewCodeRun {
            run_id: "code-run-1".into(),
            thread_id: f.thread.clone(),
            script: "1 + 1".into(),
            script_sha256: "a".repeat(64),
            seed_start_ms: 1_000,
            seed: 42,
            started_at: "2026-01-01T00:00:00Z".into(),
            crew_worker: false,
        })
        .unwrap();
    f.store
        .writer()
        .execute(
            "UPDATE code_runs SET logs = '{broken' WHERE run_id = 'code-run-1'",
            [],
        )
        .unwrap();

    let err = f.store.code_run("code-run-1").unwrap_err();
    assert!(
        matches!(err, CoreError::Store(_)),
        "expected Store error on corrupt code_runs.logs, got {err:?}"
    );
}

#[test]
fn catalog_readers_error_on_corrupt_json() {
    let f = fixture();
    f.store
        .set_setting("engine_commands:codex", "{broken")
        .unwrap();
    f.store
        .set_setting("engine_agents:codex", "{broken")
        .unwrap();
    f.store
        .set_setting("engine_selection:codex", "{broken")
        .unwrap();

    assert!(matches!(
        f.store.engine_commands("codex"),
        Err(CoreError::StoredDataDamaged(_))
    ));
    assert!(matches!(
        f.store.engine_agents("codex"),
        Err(CoreError::StoredDataDamaged(_))
    ));
    assert!(matches!(
        f.store.remembered_selection("codex"),
        Err(CoreError::StoredDataDamaged(_))
    ));

    // Authoritative cache writes self-heal a damaged engine_commands row.
    f.store
        .set_engine_commands("codex", &[("plan".into(), "Create a plan".into())])
        .unwrap();
    assert_eq!(
        f.store.engine_commands("codex").unwrap(),
        vec![("plan".into(), "Create a plan".into())]
    );

    f.store
        .set_setting("engine_commands:codex", "{broken")
        .unwrap();
    assert!(matches!(
        f.store.engine_commands("codex"),
        Err(CoreError::StoredDataDamaged(_))
    ));
    f.store
        .add_engine_commands("codex", &[("review".into(), "Review changes".into())])
        .unwrap();
    assert_eq!(
        f.store.engine_commands("codex").unwrap(),
        vec![("review".into(), "Review changes".into())]
    );
}

#[test]
fn delete_library_env_set_errors_on_corrupt_workflow_env_set_ids_json() {
    let f = fixture();
    f.store
        .writer()
        .execute(
            "INSERT INTO library_env_sets (id, name, name_key, description, revision, created_at, updated_at)
             VALUES ('env-1', 'Env 1', 'env 1', '', 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
    f.store
        .writer()
        .execute(
            "INSERT INTO library_workflows
             (id, name, name_key, description, command, params_json, env_set_ids_json, source, revision, created_at, updated_at)
             VALUES ('wf-1', 'WF 1', 'wf 1', '', 'echo hi', '[]', '{broken', 'local', 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();

    let err = f.store.delete_library_env_set("env-1").unwrap_err();
    assert!(
        matches!(err, CoreError::Json(_)),
        "expected Json error on corrupt env_set_ids_json, got {err:?}"
    );
}

#[test]
fn account_sync_readers_error_on_corrupt_json() {
    let f = fixture();
    f.store
        .writer()
        .execute(
            "INSERT INTO account_fields (zone, field, value, wall, counter, device)
             VALUES ('z1', 'theme', '{broken', 1, 0, 'dev-1')",
            [],
        )
        .unwrap();
    assert!(matches!(
        f.store.account_record("z1"),
        Err(CoreError::Store(_))
    ));

    f.store
        .writer()
        .execute(
            "INSERT INTO account_conflicts (zone, field, kept, lost, at_ms)
             VALUES ('z1', 'theme', '{broken', '\"dark\"', 1)",
            [],
        )
        .unwrap();
    assert!(matches!(
        f.store.account_conflicts("z1"),
        Err(CoreError::Store(_))
    ));

    f.store
        .writer()
        .execute(
            "INSERT INTO account_outbox (zone, field, value, wall, counter, device, edited_at)
             VALUES ('z1', 'theme', '{broken', 1, 0, 'dev-1', 1)",
            [],
        )
        .unwrap();
    assert!(matches!(
        f.store.account_outbox_names("z1"),
        Err(CoreError::Store(_))
    ));
}

#[test]
fn issue_store_readers_error_on_corrupt_json() {
    let f = fixture();
    f.store
        .writer()
        .execute(
            "INSERT INTO issue_trackers (tracker, host, scopes, connected_at)
             VALUES ('github', NULL, '{broken', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
    assert!(matches!(
        f.store.tracker_connections(),
        Err(CoreError::Json(_))
    ));

    f.store
        .writer()
        .execute(
            "INSERT INTO issue_links (thread_id, tracker, scope, key, snapshot, created_at)
             VALUES (?1, 'github', 'org/repo', '1', '{broken', '2026-01-01T00:00:00Z')",
            [&f.thread],
        )
        .unwrap();
    assert!(matches!(f.store.issue_links(), Err(CoreError::Json(_))));
}
