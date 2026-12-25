//! Additive migration checksum tracking: legacy rows stay unverified, recorded
//! migration SQL is hashed and drift refuses the open.

use rusqlite::Connection;

use crate::Store;
use crate::db::migration_checksum::checksum;
use crate::migrations;
use crate::testing::TempDir;

fn stored_checksums(path: &std::path::Path) -> Vec<(i64, Option<String>)> {
    let conn = Connection::open(path).unwrap();
    let mut statement = conn
        .prepare("SELECT version, checksum FROM schema_migrations ORDER BY version")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn fresh_database_records_a_checksum_for_every_migration() {
    let dir = TempDir::new();
    let path = dir.path().join("checked.sqlite3");
    let store = Store::open(&path, "epoch").unwrap();
    drop(store);
    let stored = stored_checksums(&path);
    assert_eq!(stored.len(), migrations::MIGRATIONS.len());
    for ((version, sql), recorded) in migrations::MIGRATIONS.iter().zip(stored) {
        assert_eq!(recorded.0, *version);
        let recorded = recorded.1.expect("fresh migrations store checksums");
        assert_eq!(recorded.len(), 64, "version {version} is SHA-256 hex");
        assert_eq!(
            recorded,
            checksum(sql),
            "version {version} checksum matches its SQL"
        );
    }
}

#[test]
fn legacy_rows_without_checksums_open_and_new_migrations_get_checksums() {
    let dir = TempDir::new();
    let path = dir.path().join("legacy.sqlite3");
    let cutover = 140;
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
        )
        .unwrap();
        for (version, sql) in migrations::MIGRATIONS
            .iter()
            .filter(|(version, _)| *version <= cutover)
        {
            conn.execute_batch(sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'legacy')",
                [version],
            )
            .unwrap();
        }
    }
    let store = Store::open(&path, "epoch").unwrap();
    drop(store);
    let stored = stored_checksums(&path);
    for (version, recorded) in &stored {
        if *version <= cutover {
            assert_eq!(*recorded, None, "legacy version {version} stays unchecked");
        } else {
            assert!(
                recorded.is_some(),
                "new version {version} records a checksum"
            );
        }
    }
    // The next open verifies the newly recorded rows and stays clean.
    let reopened = Store::open(&path, "epoch-2").unwrap();
    drop(reopened);
}

#[test]
fn tampered_migration_checksum_fails_fast() {
    let dir = TempDir::new();
    let path = dir.path().join("drift.sqlite3");
    let store = Store::open(&path, "epoch").unwrap();
    let last = migrations::MIGRATIONS.last().unwrap().0;
    store
        .writer()
        .execute(
            "UPDATE schema_migrations SET checksum = 'tampered' WHERE version = ?1",
            [last],
        )
        .unwrap();
    drop(store);
    let error = Store::open(&path, "epoch-2")
        .err()
        .expect("drift is refused");
    let message = error.to_string();
    assert!(message.contains("checksum mismatch"), "{message}");
    assert!(message.contains(&format!("migration {last}")), "{message}");
}

#[test]
fn checksum_normalizes_windows_line_endings() {
    let sql = "CREATE TABLE t (id INTEGER);\nCREATE INDEX t_by_id ON t(id);\n";
    assert_eq!(checksum(sql), checksum(&sql.replace('\n', "\r\n")));
}

#[test]
fn unknown_checksummed_migration_version_fails_fast() {
    let dir = TempDir::new();
    let path = dir.path().join("unknown-version.sqlite3");
    let store = Store::open(&path, "epoch").unwrap();
    store
        .writer()
        .execute(
            "INSERT INTO schema_migrations (version, applied_at, checksum) VALUES (0, 'now', 'deadbeef')",
            [],
        )
        .unwrap();
    drop(store);
    let error = Store::open(&path, "epoch-2")
        .err()
        .expect("unknown checksummed version is refused");
    let message = error.to_string();
    assert!(message.contains("Schema migration 0"), "{message}");
    assert!(
        message.contains("not in this build's migration list"),
        "{message}"
    );
}
