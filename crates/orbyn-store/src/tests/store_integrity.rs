//! Startup integrity, corruption quarantine, restart recovery and recovery indexes.

use rusqlite::Connection;
use serde_json::Value;

use crate::Store;
use crate::testing::TempDir;

fn create_schema(path: &std::path::Path) {
    drop(Store::open(path, "epoch").unwrap());
}

fn seed_running_rows(path: &std::path::Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "INSERT INTO projects (id, name, path, trusted, is_git, created_at)
             VALUES ('p1', 'p', '/p', 1, 1, 'now');
         INSERT INTO scheduled_tasks (id, task, next_run_at, token_sha256, secret)
             VALUES ('task1', '{}', NULL, NULL, NULL);
         INSERT INTO task_runs (id, task_id, source, started_at, started_unix, status)
             VALUES ('run1', 'task1', 'manual', 'now', 1, 'starting');
         INSERT INTO crew_futures_experiments (id, project_id, record)
             VALUES ('f1', 'p1', '{\"status\":\"running\",\"updatedAt\":\"old\"}');
         INSERT INTO crew_counterexample_runs (id, project_id, scenario_id, scenario_version, record, created_at)
             VALUES ('r1', 'p1', 's1', 1, '{\"status\":\"running\"}', 'now');
         INSERT INTO crew_counterexample_comparisons (id, project_id, record, created_at)
             VALUES ('c1', 'p1', '{\"state\":\"running\"}', 'now');",
    )
    .unwrap();
}

fn record_json(conn: &Connection, query: &str) -> Value {
    let text: String = conn.query_row(query, [], |row| row.get(0)).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn corrupt_database_is_quarantined_with_sidecars_and_replaced() {
    let dir = TempDir::new();
    let path = dir.path().join("orbyn.sqlite3");
    std::fs::write(&path, b"this is not a sqlite database").unwrap();
    let store = Store::open(&path, "epoch").expect("a fresh store replaces corruption");
    store.quick_health_check().unwrap();
    let reported = store.quarantined_database().map(str::to_owned);
    drop(store);
    let entries: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let main = entries
        .iter()
        .find(|name| {
            name.starts_with("orbyn.sqlite3.corrupt-")
                && !name.ends_with("-wal")
                && !name.ends_with("-shm")
        })
        .expect("the corrupt database is kept");
    assert_eq!(
        std::fs::read(dir.path().join(main)).unwrap(),
        b"this is not a sqlite database"
    );
    assert_eq!(reported.as_deref(), Some(main.as_str()));
    assert!(path.exists(), "a fresh database replaces the corrupt path");
    let reopened = Store::open(&path, "epoch-2").unwrap();
    assert_eq!(reopened.quarantined_database(), None);
    reopened.quick_health_check().unwrap();
}

#[test]
fn quarantine_moves_wal_and_shm_sidecars() {
    let dir = TempDir::new();
    let path = dir.path().join("orbyn.sqlite3");
    std::fs::write(&path, b"main").unwrap();
    for sidecar in ["-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(sidecar);
        std::fs::write(std::path::PathBuf::from(name), sidecar.as_bytes()).unwrap();
    }
    let quarantined = crate::db::integrity::quarantine_database(&path, "test").unwrap();
    let with = |suffix: &str| {
        let mut name = quarantined.as_os_str().to_owned();
        name.push(suffix);
        std::path::PathBuf::from(name)
    };
    assert_eq!(std::fs::read(&quarantined).unwrap(), b"main");
    assert_eq!(std::fs::read(with("-wal")).unwrap(), b"-wal");
    assert_eq!(std::fs::read(with("-shm")).unwrap(), b"-shm");
    assert!(!path.exists());
}

#[test]
fn restart_recovery_rolls_back_as_one_transaction_and_completes() {
    let dir = TempDir::new();
    let path = dir.path().join("recovery.sqlite3");
    create_schema(&path);
    seed_running_rows(&path);
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER stop_recovery BEFORE UPDATE ON crew_counterexample_comparisons
             BEGIN SELECT RAISE(ABORT, 'stop recovery'); END;",
        )
        .unwrap();
    }
    assert!(Store::open(&path, "failed").is_err());
    {
        let conn = Connection::open(&path).unwrap();
        let status: String = conn
            .query_row(
                "SELECT status FROM task_runs WHERE id = 'run1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "starting", "a failed sweep rolls back every update");
        let state: String = conn
            .query_row(
                "SELECT json_extract(record, '$.status') FROM crew_counterexample_runs WHERE id = 'r1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "running");
        conn.execute("DROP TRIGGER stop_recovery", []).unwrap();
    }
    let store = Store::open(&path, "recovered").unwrap();
    let conn = store.reader();
    let status: String = conn
        .query_row(
            "SELECT status FROM task_runs WHERE id = 'run1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "interrupted");
    let future = record_json(
        &conn,
        "SELECT record FROM crew_futures_experiments WHERE id = 'f1'",
    );
    assert_eq!(future["status"], "inconclusive");
    assert_eq!(
        future["report"]["reason"],
        "Service restarted during replay."
    );
    let run = record_json(
        &conn,
        "SELECT record FROM crew_counterexample_runs WHERE id = 'r1'",
    );
    assert_eq!(run["status"], "inconclusive");
    assert_eq!(run["error"], "Service restarted during the run.");
    let comparison = record_json(
        &conn,
        "SELECT record FROM crew_counterexample_comparisons WHERE id = 'c1'",
    );
    assert_eq!(comparison["state"], "inconclusive");
    assert_eq!(
        comparison["error"],
        "Service restarted during the comparison."
    );
}

#[test]
fn restart_recovery_is_idempotent_and_leaves_settled_rows_alone() {
    let dir = TempDir::new();
    let path = dir.path().join("idempotent.sqlite3");
    create_schema(&path);
    seed_running_rows(&path);
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            r#"INSERT INTO crew_counterexample_runs (id, project_id, scenario_id, scenario_version, record, created_at)
                   VALUES ('r-done', 'p1', 's1', 1, '{"status":"passed","updatedAt":"before"}', 'now');
               INSERT INTO crew_counterexample_comparisons (id, project_id, record, created_at)
                   VALUES ('c-done', 'p1', '{"state":"awaitingDecision","updatedAt":"before"}', 'now');"#,
        )
        .unwrap();
    }
    let first = Store::open(&path, "first").unwrap();
    let (run, settled_run, comparison, settled_comparison) = {
        let conn = first.reader();
        (
            record_json(
                &conn,
                "SELECT record FROM crew_counterexample_runs WHERE id = 'r1'",
            ),
            record_json(
                &conn,
                "SELECT record FROM crew_counterexample_runs WHERE id = 'r-done'",
            ),
            record_json(
                &conn,
                "SELECT record FROM crew_counterexample_comparisons WHERE id = 'c1'",
            ),
            record_json(
                &conn,
                "SELECT record FROM crew_counterexample_comparisons WHERE id = 'c-done'",
            ),
        )
    };
    drop(first);
    let second = Store::open(&path, "second").unwrap();
    let conn = second.reader();
    assert_eq!(
        record_json(
            &conn,
            "SELECT record FROM crew_counterexample_runs WHERE id = 'r1'"
        ),
        run,
        "a second store open does not rewrite a recovered run"
    );
    assert_eq!(
        record_json(
            &conn,
            "SELECT record FROM crew_counterexample_comparisons WHERE id = 'c1'"
        ),
        comparison,
        "a second store open does not rewrite a recovered comparison"
    );
    assert_eq!(
        record_json(
            &conn,
            "SELECT record FROM crew_counterexample_runs WHERE id = 'r-done'"
        ),
        settled_run,
        "a terminal run is left alone"
    );
    assert_eq!(settled_run["status"], "passed");
    assert_eq!(
        record_json(
            &conn,
            "SELECT record FROM crew_counterexample_comparisons WHERE id = 'c-done'"
        ),
        settled_comparison,
        "an open comparison question is left alone"
    );
    assert_eq!(settled_comparison["state"], "awaitingDecision");
}

#[test]
fn startup_recovery_and_checkpoint_listing_use_their_indexes() {
    let dir = TempDir::new();
    let path = dir.path().join("plans.sqlite3");
    let store = Store::open(&path, "epoch").unwrap();
    let conn = store.reader();
    for (sql, index) in [
        (
            "UPDATE task_runs SET status = 'interrupted' WHERE status = 'starting'",
            "task_runs_starting",
        ),
        (
            "UPDATE crew_futures_experiments SET record = record WHERE json_extract(record, '$.status') = 'running'",
            "crew_futures_experiments_running",
        ),
        (
            "UPDATE crew_counterexample_runs SET record = record WHERE json_extract(record, '$.status') = 'running'",
            "crew_counterexample_runs_running",
        ),
        (
            "UPDATE crew_counterexample_comparisons SET record = record WHERE json_extract(record, '$.state') = 'running'",
            "crew_counterexample_comparisons_running",
        ),
        (
            "SELECT id FROM crew_worker_checkpoints WHERE project_id = 'p' ORDER BY updated_at DESC, id DESC LIMIT 500",
            "crew_worker_checkpoints_by_project_updated",
        ),
    ] {
        let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let plan: Vec<String> = statement
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            plan.iter().any(|line| line.contains(index)),
            "{sql} should use {index}: {plan:?}"
        );
    }
}

#[test]
fn mid_file_btree_corruption_with_valid_header_triggers_quarantine_and_recovery() {
    let dir = TempDir::new();
    let path = dir.path().join("midfile.sqlite3");
    create_schema(&path);
    seed_running_rows(&path);
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }
    let mut bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"SQLite format 3\0"));
    assert!(
        bytes.len() >= 8192,
        "expected a multi-page database, got {} bytes",
        bytes.len()
    );
    // Keep the 100-byte SQLite header intact and corrupt B-tree pages past page 1.
    for byte in &mut bytes[4096..] {
        *byte = 0xFF;
    }
    std::fs::write(&path, &bytes).unwrap();
    assert!(
        std::fs::read(&path)
            .unwrap()
            .starts_with(b"SQLite format 3\0")
    );

    let store = Store::open(&path, "recovered").expect("mid-file corruption quarantines and opens");
    store.quick_health_check().unwrap();
    let quarantined = store
        .quarantined_database()
        .expect("corrupt database name is reported")
        .to_owned();
    assert!(
        dir.path().join(&quarantined).exists(),
        "quarantined copy stays on disk for manual recovery"
    );
}

#[test]
fn quarantine_moves_orphaned_journal_sidecar_with_corrupt_db() {
    let dir = TempDir::new();
    let path = dir.path().join("journaled.sqlite3");
    let journal = dir.path().join("journaled.sqlite3-journal");
    std::fs::write(&path, b"not a valid sqlite database").unwrap();
    std::fs::write(&journal, b"orphaned rollback journal").unwrap();

    let quarantined = crate::db::integrity::quarantine_database(&path, "corrupt").unwrap();
    let mut quarantined_journal = quarantined.as_os_str().to_owned();
    quarantined_journal.push("-journal");
    let quarantined_journal = std::path::PathBuf::from(quarantined_journal);
    assert!(!path.exists());
    assert!(
        !journal.exists(),
        "orphaned -journal sidecar is moved away from the live path"
    );
    assert_eq!(
        std::fs::read(&quarantined).unwrap(),
        b"not a valid sqlite database"
    );
    assert_eq!(
        std::fs::read(&quarantined_journal).unwrap(),
        b"orphaned rollback journal"
    );
}

#[test]
fn quarantine_suffix_collision_increments_to_dash_one() {
    let dir = TempDir::new();
    let path = dir.path().join("collide.sqlite3");
    std::fs::write(&path, b"corrupt-payload").unwrap();
    let stamp = 1_700_000_000;
    let existing = dir.path().join(format!("collide.sqlite3.corrupt-{stamp}"));
    std::fs::write(existing, b"earlier").unwrap();

    let quarantined =
        crate::db::integrity::quarantine_database_at(&path, "collision", stamp).unwrap();
    assert_eq!(
        quarantined.file_name().unwrap(),
        format!("collide.sqlite3.corrupt-{stamp}-1").as_str()
    );
    assert_eq!(std::fs::read(&quarantined).unwrap(), b"corrupt-payload");
    assert!(!path.exists());
}
