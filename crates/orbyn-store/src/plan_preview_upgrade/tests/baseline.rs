//! Seed the historical store before any of the preview numbering variants.

use rusqlite::{Connection, params};

use crate::migrations::MIGRATIONS;

// Use the same on-disk WAL and NORMAL synchronization as the application.
// Reapply the connection-local settings after the rollback and reopen.
pub(super) fn open_writer(path: &std::path::Path) -> Connection {
    let conn = Connection::open(path).unwrap();
    crate::db::pragmas::configure_writer(&conn, false).unwrap();
    conn
}

pub(super) fn at_118(conn: &Connection) {
    // Build the historical baseline in one commit. On disk, autocommitting each
    // setup statement spends hundreds of syncs before the upgrade even starts.
    conn.pragma_update(None, "foreign_keys", true).unwrap();
    let fixture = conn.unchecked_transaction().unwrap();
    fixture
        .execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
        )
        .unwrap();
    for &(version, sql) in MIGRATIONS.iter().take_while(|(v, _)| *v <= 118) {
        apply(&fixture, version, sql);
    }
    fixture.execute_batch(
        "INSERT INTO projects (id, name, path, is_git, created_at) VALUES ('p', 'Project', '/p', 1, 't');
         INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at)
         VALUES ('s', 'p', 'Existing session', 'codex', '/p', 't', 't');",
    ).unwrap();
    fixture.commit().unwrap();
}

pub(super) fn apply(conn: &Connection, version: i64, sql: &str) {
    conn.execute_batch(sql).unwrap();
    conn.execute(
        "INSERT INTO schema_migrations VALUES (?1, ?2)",
        params![version, format!("original-{version}")],
    )
    .unwrap();
}
