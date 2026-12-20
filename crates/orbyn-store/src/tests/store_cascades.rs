//! Cascade foreign keys for Crew dispatch intents and private security reviews.

use rusqlite::{Connection, params};

use super::fixture;
use crate::Store;
use crate::migrations;
use crate::testing::TempDir;

fn insert_review(conn: &Connection, id: &str, project_id: &str, finding: &str) {
    conn.execute(
        "INSERT INTO private_security_reviews
         (id, project_id, project_name, reviewed_head_sha, provider_name, model_name,
          created_at, status, reviewed_files_json, omitted_files_json, summary,
          snapshot_digest, idempotency_key)
         VALUES (?1, ?2, 'p', 'head', 'provider', 'model', 't', 'completed', '[]', '[]',
                 'summary', 'digest', ?1)",
        params![id, project_id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO private_security_findings
         (id, report_id, severity, title, impact, path, redacted_evidence, confidence,
          suggested_fix, source)
         VALUES (?1, ?2, 'high', 't', 'i', 'p', 'e', 'high', 'fix', 'rule')",
        params![finding, id],
    )
    .unwrap();
}

fn count(store: &Store, sql: &str) -> i64 {
    store.reader().query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn dispatch_intents_cascade_with_project_thread_and_task_cleanup() {
    let f = fixture();
    let project_id = f.store.thread(&f.thread).unwrap().project_id;
    f.store
        .reserve_crew_dispatch(
            "k1",
            &project_id,
            &f.thread,
            "task-x",
            None,
            None,
            "builder",
            1,
        )
        .unwrap();
    assert!(
        f.store
            .reserve_crew_dispatch(
                "missing-project",
                "nope",
                &f.thread,
                "t",
                None,
                None,
                "b",
                1
            )
            .is_err()
    );
    assert!(
        f.store
            .reserve_crew_dispatch(
                "missing-thread",
                &project_id,
                "nope",
                "t",
                None,
                None,
                "b",
                1
            )
            .is_err()
    );
    f.store
        .writer()
        .execute(
            "INSERT INTO crew_tasks (id, crew_id, run_id, created_at, updated_at)
             VALUES ('sha256:task', 'crew', 'run', 't', 't')",
            [],
        )
        .unwrap();
    f.store
        .writer()
        .execute(
            "UPDATE crew_dispatch_intents SET task_id = 'sha256:task' WHERE dispatch_key = 'k1'",
            [],
        )
        .unwrap();
    f.store
        .writer()
        .execute("DELETE FROM crew_tasks WHERE id = 'sha256:task'", [])
        .unwrap();
    assert!(f.store.crew_dispatch_intent("k1").unwrap().is_none());
    f.store
        .reserve_crew_dispatch(
            "k4",
            &project_id,
            &f.thread,
            "task-y",
            None,
            None,
            "builder",
            1,
        )
        .unwrap();
    f.store
        .writer()
        .execute("DELETE FROM threads WHERE id = ?1", [&f.thread])
        .unwrap();
    assert!(f.store.crew_dispatch_intent("k4").unwrap().is_none());
}

#[test]
fn private_security_reviews_cascade_with_project_and_report() {
    let f = fixture();
    let project_id = f.store.thread(&f.thread).unwrap().project_id;
    {
        let conn = f.store.writer();
        insert_review(&conn, "r1", &project_id, "f1");
        conn.execute("DELETE FROM private_security_reviews WHERE id = 'r1'", [])
            .unwrap();
    }
    assert_eq!(
        count(&f.store, "SELECT COUNT(*) FROM private_security_findings"),
        0
    );
    {
        let conn = f.store.writer();
        conn.execute(
            "INSERT INTO projects (id, name, path, trusted, is_git, created_at)
             VALUES ('p2', 'p2', '/p2', 1, 1, 't')",
            [],
        )
        .unwrap();
        insert_review(&conn, "r2", "p2", "f2");
        conn.execute("DELETE FROM projects WHERE id = 'p2'", [])
            .unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM private_security_reviews", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
            0
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM private_security_findings",
                [],
                |row| { row.get::<_, i64>(0) }
            )
            .unwrap(),
            0
        );
    }
}

#[test]
fn legacy_database_upgrade_prunes_orphans_and_adds_cascade_foreign_keys() {
    let dir = TempDir::new();
    let path = dir.path().join("legacy-144.sqlite3");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
        )
        .unwrap();
        for (version, sql) in migrations::MIGRATIONS
            .iter()
            .filter(|(version, _)| *version <= 144)
        {
            conn.execute_batch(sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'legacy')",
                [version],
            )
            .unwrap();
        }
        conn.execute_batch(
            "INSERT INTO projects (id, name, path, trusted, is_git, created_at)
                 VALUES ('p1', 'p1', '/p1', 1, 1, 't');
             INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at)
                 VALUES ('t1', 'p1', 't', 'claude', '/p1', 't', 't');
             INSERT INTO crew_dispatch_intents
                 (dispatch_key, project_id, thread_id, task_id, bot_id, created_at)
                 VALUES ('ok', 'p1', 't1', 'task', 'b', 1),
                        ('bad-project', 'ghost', 't1', 'task', 'b', 1),
                        ('bad-thread', 'p1', 'missing', 'task', 'b', 1);",
        )
        .unwrap();
        insert_review(&conn, "review-ok", "p1", "finding-ok");
        insert_review(&conn, "review-orphan", "ghost", "finding-orphan");
    }
    let store = Store::open(&path, "epoch").unwrap();
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM crew_dispatch_intents"),
        1
    );
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM private_security_reviews"),
        1
    );
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM private_security_findings"),
        1
    );
    let dispatch_fks: Vec<String> = store
        .reader()
        .prepare("SELECT \"table\" FROM pragma_foreign_key_list('crew_dispatch_intents')")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        dispatch_fks.contains(&"projects".to_owned()),
        "{dispatch_fks:?}"
    );
    assert!(
        dispatch_fks.contains(&"threads".to_owned()),
        "{dispatch_fks:?}"
    );
    let review_fks: Vec<String> = store
        .reader()
        .prepare("SELECT \"table\" FROM pragma_foreign_key_list('private_security_reviews')")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(review_fks, ["projects"]);
    let trigger: bool = store
        .reader()
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'trigger'
             AND name = 'crew_dispatch_intents_cleanup_task')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(trigger);
    store
        .writer()
        .execute("DELETE FROM threads WHERE id = 't1'", [])
        .unwrap();
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM crew_dispatch_intents"),
        0
    );
    store
        .writer()
        .execute("DELETE FROM projects WHERE id = 'p1'", [])
        .unwrap();
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM private_security_reviews"),
        0
    );
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM private_security_findings"),
        0
    );
}
