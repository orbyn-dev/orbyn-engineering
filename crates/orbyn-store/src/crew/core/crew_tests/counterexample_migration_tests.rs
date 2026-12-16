//! Counterexamples migration slot 132 (provisional) and legacy 128 protection.

use super::*;

fn recorded_versions(store: &Store) -> Vec<i64> {
    store
        .reader()
        .prepare("SELECT version FROM schema_migrations ORDER BY version")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn has_table(conn: &rusqlite::Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get(0),
    )
    .unwrap()
}

const COUNTEREXAMPLE_TABLES: [&str; 4] = [
    "crew_counterexample_scenarios",
    "crew_counterexample_runs",
    "crew_counterexample_findings",
    "crew_counterexample_comparisons",
];

#[test]
fn fresh_database_records_counterexamples_at_provisional_132() {
    let dir = TempDir::new();
    let path = dir.path().join("fresh.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let versions = recorded_versions(&store);
    assert_eq!(versions.last(), Some(&132));
    assert!(versions.contains(&127), "prior migrations apply");
    assert!(!versions.contains(&128), "128 is reserved for Next-Gen");
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&store.reader(), table), "{table} exists");
    }
}

#[test]
fn legacy_128_counterexample_ledger_moves_to_132_and_tables_survive() {
    let dir = TempDir::new();
    let path = dir.path().join("legacy.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&store.reader(), table));
    }
    drop(store);
    // Simulate a database written while Counterexamples owned migration 128.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE schema_migrations SET version = 128 WHERE version = 132",
            [],
        )
        .unwrap();
        assert!(!has_table(&conn, "crew_worker_checkpoints"));
    }
    let repaired = Store::open(&path, "epoch-a").unwrap();
    let versions = recorded_versions(&repaired);
    assert!(versions.contains(&132), "legacy row is renumbered");
    assert!(!versions.contains(&128), "Next-Gen 128 is free to apply");
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&repaired.reader(), table), "{table} kept");
    }
    drop(repaired);
    // Later the Next-Gen base applies its own 128; our ledger repair left that slot open and a
    // second start leaves both rows alone.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (128, 'epoch-next-gen')",
            [],
        )
        .unwrap();
        conn.execute(
            "CREATE TABLE crew_worker_checkpoints (id TEXT PRIMARY KEY)",
            [],
        )
        .unwrap();
    }
    let integrated = Store::open(&path, "epoch-a").unwrap();
    let versions = recorded_versions(&integrated);
    assert!(versions.contains(&128) && versions.contains(&132));
    assert!(has_table(&integrated.reader(), "crew_worker_checkpoints"));
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&integrated.reader(), table));
    }
}

#[test]
fn next_gen_128_database_keeps_continuity_and_adds_counterexamples_at_132() {
    let dir = TempDir::new();
    let path = dir.path().join("nextgen.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let versions = recorded_versions(&store);
    assert!(versions.contains(&132));
    drop(store);
    // Rewind to a Next-Gen base database: 1..127 + 128 continuity, no Counterexamples tables.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute("DELETE FROM schema_migrations WHERE version = 132", [])
            .unwrap();
        for table in COUNTEREXAMPLE_TABLES {
            conn.execute(&format!("DROP TABLE {table}"), []).unwrap();
        }
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (128, 'epoch-next-gen')",
            [],
        )
        .unwrap();
        conn.execute(
            "CREATE TABLE crew_worker_checkpoints (id TEXT PRIMARY KEY)",
            [],
        )
        .unwrap();
    }
    let integrated = Store::open(&path, "epoch-a").unwrap();
    let versions = recorded_versions(&integrated);
    assert!(versions.contains(&128), "Next-Gen 128 is untouched");
    assert!(versions.contains(&132), "Counterexamples applies at 132");
    assert!(has_table(&integrated.reader(), "crew_worker_checkpoints"));
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&integrated.reader(), table), "{table} created");
    }
}
