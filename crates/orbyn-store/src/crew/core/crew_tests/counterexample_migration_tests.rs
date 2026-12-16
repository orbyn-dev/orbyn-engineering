//! Counterexamples migrations 132 (records) and 133 (Reality evidence) plus legacy/foreign 128
//! protection. 128 is claimed by more than one open stack (Next-Gen continuity 128–131; PR #3501
//! usage stack 128–131), so each test constructs its pre-state explicitly; incompatible owners must be rejected
//! before any migration runs.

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

const COUNTEREXAMPLE_TABLES: [&str; 6] = [
    "crew_counterexample_scenarios",
    "crew_counterexample_runs",
    "crew_counterexample_findings",
    "crew_counterexample_comparisons",
    "crew_counterexample_reality_bindings",
    "crew_counterexample_gate_receipts",
];

#[test]
fn fresh_database_records_counterexamples_at_132_and_133() {
    let dir = TempDir::new();
    let path = dir.path().join("fresh.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let versions = recorded_versions(&store);
    assert!(versions.last().copied().is_some_and(|v| v >= 133));
    assert!(versions.contains(&127), "prior migrations apply");
    assert!(versions.contains(&132) && versions.contains(&133));
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&store.reader(), table), "{table} exists");
    }
}

#[test]
fn legacy_counterexample_128_ledger_moves_to_132_and_tables_survive() {
    let dir = TempDir::new();
    let path = dir.path().join("legacy.sqlite3");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
        )
        .unwrap();
        // Build a valid 1..127 database, then apply the Counterexamples schema exactly as the
        // old branch did under ledger version 128 — no foreign stack is present. Applying all
        // 1..127 keeps the plan-preview window (119–126) recorded and aligned on an integrated
        // base; 128–131 are then applied by the reopen, as they would be after a merge.
        for (version, sql) in migrations::MIGRATIONS
            .iter()
            .filter(|(version, _)| *version <= 127)
        {
            conn.execute_batch(sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'legacy')",
                [version],
            )
            .unwrap();
        }
        let counterexample_sql = migrations::MIGRATIONS
            .iter()
            .find(|(version, _)| *version == 132)
            .expect("the Counterexamples schema")
            .1;
        conn.execute_batch(counterexample_sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (128, 'legacy-counterexamples')",
            [],
        )
        .unwrap();
        assert!(!has_table(&conn, "crew_worker_checkpoints"));
        assert!(!has_table(&conn, "usage_requests"));
    }
    let repaired = Store::open(&path, "epoch-a").unwrap();
    let versions = recorded_versions(&repaired);
    assert!(versions.contains(&132), "legacy row is renumbered to 132");
    assert!(
        versions.contains(&133),
        "the integration evidence migration applies at 133"
    );
    let has_128_migration = migrations::MIGRATIONS
        .iter()
        .any(|(version, _)| *version == 128);
    assert_eq!(
        versions.contains(&128),
        has_128_migration,
        "an integrated base may now apply its real 128; standalone must leave it free"
    );
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&repaired.reader(), table), "{table} kept");
    }
}

#[test]
fn next_gen_128_database_keeps_continuity_and_adds_counterexamples_at_132_and_133() {
    let dir = TempDir::new();
    let path = dir.path().join("nextgen.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    assert!(recorded_versions(&store).contains(&133));
    drop(store);
    // Rewind to a Next-Gen base database: 1..127 + 128 continuity, no Counterexamples tables.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute("DELETE FROM schema_migrations WHERE version >= 132", [])
            .unwrap();
        for table in COUNTEREXAMPLE_TABLES {
            conn.execute(&format!("DROP TABLE {table}"), []).unwrap();
        }
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (128, 'epoch-next-gen')",
            [],
        )
        .unwrap();
        conn.execute(
            "CREATE TABLE IF NOT EXISTS crew_worker_checkpoints (id TEXT PRIMARY KEY)",
            [],
        )
        .unwrap();
    }
    let integrated = Store::open(&path, "epoch-a").unwrap();
    let versions = recorded_versions(&integrated);
    assert!(versions.contains(&128), "Next-Gen 128 is untouched");
    assert!(versions.contains(&132) && versions.contains(&133));
    assert!(has_table(&integrated.reader(), "crew_worker_checkpoints"));
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&integrated.reader(), table), "{table} created");
    }
}

#[test]
fn usage_128_stack_with_counterexamples_132_and_133_keeps_both_and_reopens() {
    let dir = TempDir::new();
    let path = dir.path().join("usage.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    drop(store);
    // Simulate PR #3501's usage migration at 128 alongside Counterexamples at 132–133.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "CREATE TABLE IF NOT EXISTS usage_requests (id TEXT PRIMARY KEY)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (128, 'usage-stack')",
            [],
        )
        .unwrap();
    }
    for attempt in 0..2 {
        let reopened = Store::open(&path, "epoch-a").unwrap();
        let versions = recorded_versions(&reopened);
        assert!(
            versions.contains(&128),
            "attempt {attempt}: usage 128 must stay"
        );
        assert!(
            versions.contains(&132),
            "attempt {attempt}: Counterexamples 132 must stay"
        );
        assert!(
            versions.contains(&133),
            "attempt {attempt}: Counterexamples 133 must stay"
        );
        assert!(has_table(&reopened.reader(), "usage_requests"));
        for table in COUNTEREXAMPLE_TABLES {
            assert!(
                has_table(&reopened.reader(), table),
                "attempt {attempt}: {table}"
            );
        }
    }
}

#[test]
fn foreign_usage_128_without_132_is_not_stolen_and_132_133_apply() {
    let dir = TempDir::new();
    let path = dir.path().join("foreign128.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    drop(store);
    // Counterexamples tables exist, 128 belongs to the usage stack, 132–133 are not recorded yet.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute("DELETE FROM schema_migrations WHERE version >= 132", [])
            .unwrap();
        conn.execute(
            "CREATE TABLE IF NOT EXISTS usage_requests (id TEXT PRIMARY KEY)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (128, 'usage-stack')",
            [],
        )
        .unwrap();
    }
    let reopened = Store::open(&path, "epoch-a").unwrap();
    let versions = recorded_versions(&reopened);
    assert!(
        versions.contains(&128),
        "the foreign 128 row is not re-labelled"
    );
    assert!(versions.contains(&132), "Counterexamples records 132");
    assert!(versions.contains(&133), "Counterexamples records 133");
    assert!(has_table(&reopened.reader(), "usage_requests"));
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&reopened.reader(), table));
    }
}

#[test]
fn usage_128_without_next_gen_markers_is_not_stolen_on_an_integrated_base() {
    // A valid 1..127 database carrying the PR #3501 usage table at 128 (no Next-Gen marker)
    // plus Counterexamples tables. Reconcile must leave 128 alone because usage_requests owns it,
    // then refuse to run on the incompatible schema before changing anything.
    let dir = TempDir::new();
    let path = dir.path().join("usage-no-nextgen.sqlite3");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
        )
        .unwrap();
        for (version, sql) in migrations::MIGRATIONS
            .iter()
            .filter(|(version, _)| *version <= 127)
        {
            conn.execute_batch(sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'legacy')",
                [version],
            )
            .unwrap();
        }
        let counterexample_sql = migrations::MIGRATIONS
            .iter()
            .find(|(version, _)| *version == 132)
            .expect("the Counterexamples schema")
            .1;
        conn.execute_batch(counterexample_sql).unwrap();
        conn.execute("CREATE TABLE usage_requests (id TEXT PRIMARY KEY)", [])
            .unwrap();
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (128, 'usage-stack')",
            [],
        )
        .unwrap();
        assert!(!has_table(&conn, "crew_worker_checkpoints"));
        // Model the same collision through the deliverables preview at 131.
        conn.execute_batch(
            "CREATE TABLE crew_direct_messages (id TEXT PRIMARY KEY);
             CREATE TABLE crew_deliverables (id TEXT PRIMARY KEY);
             INSERT INTO schema_migrations VALUES (129, 'messages'), (130, 'partial-read'),
                 (131, 'deliverables');",
        )
        .unwrap();
    }
    for _ in 0..2 {
        let error = Store::open(&path, "epoch-a").err().expect("usage owns 128");
        assert!(
            error
                .to_string()
                .contains("Incompatible Crew migration 128")
        );
        let conn = rusqlite::Connection::open(&path).unwrap();
        assert!(has_table(&conn, "usage_requests"));
        assert!(!has_table(&conn, "crew_worker_checkpoints"));
        assert!(has_table(&conn, "crew_counterexample_scenarios"));
        assert!(!has_table(&conn, "crew_counterexample_reality_bindings"));
        let owner: String = conn
            .query_row(
                "SELECT applied_at FROM schema_migrations WHERE version = 128",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(owner, "usage-stack");
        let latest: i64 = conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(latest, 131);
    }
}

#[test]
fn foreign_crew_window_or_missing_reality_parent_fails_before_writes() {
    for (version, missing) in [
        (128, "crew_worker_checkpoints"),
        (129, "crew_runner_leases"),
        (130, "crew_reality_runs"),
        (131, "crew_feature_health"),
    ] {
        let dir = TempDir::new();
        let path = dir.path().join("collision.sqlite3");
        drop(Store::open(&path, "epoch-a").unwrap());
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(&format!(
            "DROP TABLE {missing};
             CREATE TABLE usage_requests (id TEXT PRIMARY KEY);
             INSERT INTO usage_requests VALUES ('kept');"
        ))
        .unwrap();
        let data_version = || {
            conn.query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
                .unwrap()
        };
        let before = data_version();
        let error = Store::open(&path, "epoch-b").err().expect("foreign owner");
        assert!(
            error
                .to_string()
                .contains(&format!("Incompatible Crew migration {version}"))
        );
        assert_eq!(data_version(), before);
        assert!(!has_table(&conn, missing));
        let kept: String = conn
            .query_row("SELECT id FROM usage_requests", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, "kept");
    }
}
