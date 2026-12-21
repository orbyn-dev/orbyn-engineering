//! Regression tests for replaying non-idempotent automation migrations 155, 156, and 157.

use super::*;

#[test]
fn migrations_155_and_156_rewind_preserve_data_checksums_and_fail_closed_on_partial_schema() {
    let dir = TempDir::new();
    let path = dir.path().join("migrations-155-156-rewind.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let repo_path = dir.path().join("repo").to_string_lossy().into_owned();
    let project = store
        .add_project(NewProject {
            path: &repo_path,
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "automation thread".to_owned(),
            engine: "codex".to_owned(),
            model: None,
            cwd: repo_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    drop(store);

    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn.execute(
            "INSERT INTO scheduled_tasks (id, task, target_checkout) VALUES ('task-155', '{}', '/tmp/pinned-checkout')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO queued_messages (id, thread_id, prompt, attachment_ids, scheduled, created_at) VALUES ('qm-156', ?1, 'run check', '[]', 1, '2026-01-01T00:00:00Z')",
            [&thread.id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, queued_destination) VALUES ('run-156', ?1, 'codex', 'completed', 'epoch-a', '2026-01-01T00:00:00Z', 'thread-inbox')",
            [&thread.id],
        )
        .unwrap();
        conn.execute(
            "DELETE FROM schema_migrations WHERE version IN (155, 156)",
            [],
        )
        .unwrap();
    }

    let reopened = Store::open(&path, "epoch-a").unwrap();
    let reader = reopened.reader();
    for version in [155_i64, 156_i64] {
        let sql = migrations::MIGRATIONS
            .iter()
            .find(|(v, _)| *v == version)
            .unwrap()
            .1;
        let recorded: String = reader
            .query_row(
                "SELECT checksum FROM schema_migrations WHERE version = ?1",
                [version],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(recorded, crate::db::migration_checksum::checksum(sql));
    }

    let target_checkout: Option<String> = reader
        .query_row(
            "SELECT target_checkout FROM scheduled_tasks WHERE id = 'task-155'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(target_checkout.as_deref(), Some("/tmp/pinned-checkout"));

    let scheduled: i64 = reader
        .query_row(
            "SELECT scheduled FROM queued_messages WHERE id = 'qm-156'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(scheduled, 1);

    let queued_destination: Option<String> = reader
        .query_row(
            "SELECT queued_destination FROM runs WHERE id = 'run-156'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(queued_destination.as_deref(), Some("thread-inbox"));
    drop(reader);
    drop(reopened);

    // Fail closed if only one of migration 156's two columns exists.
    let partial_cases = [
        (
            "ALTER TABLE runs DROP COLUMN queued_destination",
            "ALTER TABLE runs ADD COLUMN queued_destination TEXT",
        ),
        (
            "ALTER TABLE queued_messages DROP COLUMN scheduled",
            "ALTER TABLE queued_messages ADD COLUMN scheduled INTEGER NOT NULL DEFAULT 0",
        ),
    ];
    for (drop_col_sql, restore_col_sql) in partial_cases {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(drop_col_sql).unwrap();
        conn.execute("DELETE FROM schema_migrations WHERE version = 156", [])
            .unwrap();
        drop(conn);

        assert!(Store::open(&path, "epoch-b").is_err());

        let conn = rusqlite::Connection::open(&path).unwrap();
        let recorded: bool = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE version = 156)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!recorded);

        conn.execute_batch(restore_col_sql).unwrap();
        drop(conn);
        assert!(Store::open(&path, "epoch-c").is_ok());
    }
}

#[test]
fn migration_157_rewind_preserves_prerequisite_state_and_next_run_at() {
    let dir = TempDir::new();
    let path = dir.path().join("migration-157-rewind.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    drop(store);

    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn.execute(
            "INSERT INTO scheduled_tasks (id, task, prerequisite_state) VALUES ('task-157', '{}', 'refs/heads/main:abc123')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs (id, task_id, source, started_at, started_unix, status, next_run_at)
             VALUES ('tr-157', 'task-157', 'schedule', '2026-01-01T00:00:00Z', 1767225600, 'skipped_prerequisite', '2026-01-01T00:05:00Z')",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM schema_migrations WHERE version = 157", [])
            .unwrap();
    }

    let reopened = Store::open(&path, "epoch-a").unwrap();
    let sql = migrations::MIGRATIONS
        .iter()
        .find(|(v, _)| *v == 157)
        .unwrap()
        .1;
    let recorded: String = reopened
        .reader()
        .query_row(
            "SELECT checksum FROM schema_migrations WHERE version = 157",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(recorded, crate::db::migration_checksum::checksum(sql));
    assert_eq!(
        reopened
            .task_prerequisite_state("task-157")
            .unwrap()
            .as_deref(),
        Some("refs/heads/main:abc123")
    );
    let runs = reopened.task_runs("task-157").unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, "skipped_prerequisite");
    assert_eq!(runs[0].next_run_at.as_deref(), Some("2026-01-01T00:05:00Z"));
    drop(reopened);

    // Fail closed if only one of migration 157's two columns exists.
    let partial_cases = [
        (
            "ALTER TABLE scheduled_tasks DROP COLUMN prerequisite_state",
            "ALTER TABLE scheduled_tasks ADD COLUMN prerequisite_state TEXT",
        ),
        (
            "ALTER TABLE task_runs DROP COLUMN next_run_at",
            "ALTER TABLE task_runs ADD COLUMN next_run_at TEXT",
        ),
    ];
    for (drop_col_sql, restore_col_sql) in partial_cases {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(drop_col_sql).unwrap();
        conn.execute("DELETE FROM schema_migrations WHERE version = 157", [])
            .unwrap();
        drop(conn);

        assert!(Store::open(&path, "epoch-b").is_err());

        let conn = rusqlite::Connection::open(&path).unwrap();
        let recorded: bool = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE version = 157)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!recorded);

        conn.execute_batch(restore_col_sql).unwrap();
        drop(conn);
        assert!(Store::open(&path, "epoch-c").is_ok());
    }
}
