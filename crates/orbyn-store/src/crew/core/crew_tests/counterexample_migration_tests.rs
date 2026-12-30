//! Counterexamples migrations 132 (records) and 133 (Reality evidence) plus legacy/foreign 128
//! protection. The reconciled ledger gives main's Next-Gen stack 128–131 and Counterexamples
//! 132–133, with the usage/selection stack renumbered to 134–140; each test constructs its
//! pre-state explicitly and incompatible owners must be rejected before any migration runs.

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
fn fresh_database_records_main_128_to_133_and_usage_134_to_140() {
    let dir = TempDir::new();
    let path = dir.path().join("fresh.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let versions = recorded_versions(&store);
    assert_eq!(
        versions.last(),
        migrations::MIGRATIONS.last().map(|(version, _)| version)
    );
    assert!(versions.contains(&127), "prior migrations apply");
    for version in 128..=149 {
        assert!(
            versions.contains(&version),
            "migration {version} is recorded"
        );
    }
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&store.reader(), table), "{table} exists");
    }
    for table in [
        "usage_requests",
        "run_usage_context",
        "crew_direct_messages",
        "crew_deliverables",
        "crew_checkpoint_requests",
        "crew_workflows",
    ] {
        assert!(has_table(&store.reader(), table), "{table} exists");
    }
    assert!(
        store
            .reader()
            .prepare("SELECT attachments FROM crew_direct_messages LIMIT 1")
            .is_ok(),
        "migration 139 adds the direct-message attachment snapshot column"
    );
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
        // base; main's 128–133 and the reconciled usage stack 134–140 are then applied by the reopen.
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

// A database from before these migrations has neither their ledger rows
// nor their added columns. Rewind both before exercising Store::open.
fn rewind_to_131(conn: &rusqlite::Connection) {
    conn.execute_batch(
        "DROP TABLE IF EXISTS crew_maintenance_jobs;
         DROP TABLE IF EXISTS crew_maintenance_policies;
         ALTER TABLE attachments DROP COLUMN admitted;
         DROP TABLE send_attempts;
         ALTER TABLE queued_messages DROP COLUMN expected_mode;
         ALTER TABLE runs DROP COLUMN expected_mode;
         ALTER TABLE crew_direct_messages DROP COLUMN removed_snapshot;
         ALTER TABLE runs DROP COLUMN admitted_attachment_ids;
         DELETE FROM schema_migrations WHERE version >= 132;",
    )
    .unwrap();
}

#[test]
fn next_gen_128_database_keeps_continuity_and_adds_counterexamples_at_132_and_133() {
    let dir = TempDir::new();
    let path = dir.path().join("nextgen.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    assert!(recorded_versions(&store).contains(&133));
    drop(store);
    // Rewind to a Next-Gen base database: 1..127 + 128–131, no Counterexamples or usage stack.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        rewind_to_131(&conn);
        for table in COUNTEREXAMPLE_TABLES {
            conn.execute(&format!("DROP TABLE {table}"), []).unwrap();
        }
        for table in [
            "crew_deliverables",
            "crew_checkpoint_requests",
            "crew_workflows",
            "crew_direct_messages",
            "run_usage_context",
            "usage_requests",
        ] {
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
    for version in 128..=149 {
        assert!(
            versions.contains(&version),
            "migration {version} is recorded after reopen"
        );
    }
    assert!(has_table(&integrated.reader(), "crew_worker_checkpoints"));
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&integrated.reader(), table), "{table} created");
    }
    for table in [
        "usage_requests",
        "run_usage_context",
        "crew_direct_messages",
        "crew_deliverables",
        "crew_checkpoint_requests",
        "crew_workflows",
    ] {
        assert!(has_table(&integrated.reader(), table), "{table} created");
    }
}

#[test]
fn usage_134_to_140_reapplies_over_main_ledger_and_reopens() {
    let dir = TempDir::new();
    let path = dir.path().join("usage.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    drop(store);
    // Rewind the reconciled usage/selection stack (134–140) and E2's 142 checkpoint extension
    // while leaving main's 128–133 ledger, Counterexamples tables, the 141 plugins/computer
    // ledger, the 143 dispatch-intent index and the 149 Claude path cleanup in place, then check that reopening reapplies
    // only ours and keeps 141 and 143 recorded.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "DELETE FROM schema_migrations WHERE (version >= 134 AND version <= 140) OR version = 142",
            [],
        )
        .unwrap();
        for table in [
            "crew_deliverables",
            "crew_checkpoint_requests",
            "crew_workflows",
            "crew_direct_messages",
            "run_usage_context",
            "usage_requests",
        ] {
            conn.execute(&format!("DROP TABLE {table}"), []).unwrap();
        }
    }
    for attempt in 0..2 {
        let reopened = Store::open(&path, "epoch-a").unwrap();
        let versions = recorded_versions(&reopened);
        for version in 128..=149 {
            assert!(
                versions.contains(&version),
                "attempt {attempt}: migration {version} must stay recorded"
            );
        }
        assert_eq!(
            versions.last(),
            migrations::MIGRATIONS.last().map(|(version, _)| version)
        );
        for table in [
            "usage_requests",
            "run_usage_context",
            "crew_direct_messages",
            "crew_deliverables",
            "crew_checkpoint_requests",
            "crew_workflows",
        ] {
            assert!(
                has_table(&reopened.reader(), table),
                "attempt {attempt}: {table}"
            );
        }
        assert!(
            reopened
                .reader()
                .prepare("SELECT attachments FROM crew_direct_messages LIMIT 1")
                .is_ok(),
            "attempt {attempt}: migration 139 reapplies the attachment snapshot column"
        );
        for table in COUNTEREXAMPLE_TABLES {
            assert!(
                has_table(&reopened.reader(), table),
                "attempt {attempt}: {table}"
            );
        }
    }
}

#[test]
fn usage_tables_beside_main_ledger_without_132_apply_132_to_140() {
    let dir = TempDir::new();
    let path = dir.path().join("foreign128.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    drop(store);
    // Main's 128–131 and the usage tables exist, but 132+ are not recorded yet; the missing
    // Counterexamples and renumbered usage/selection migrations must apply without relabelling 128.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        rewind_to_131(&conn);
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
        "the 128 ledger row is not re-labelled"
    );
    for version in 128..=149 {
        assert!(
            versions.contains(&version),
            "migration {version} is recorded after reopen"
        );
    }
    assert_eq!(
        versions.last(),
        migrations::MIGRATIONS.last().map(|(version, _)| version)
    );
    assert!(has_table(&reopened.reader(), "usage_requests"));
    assert!(has_table(&reopened.reader(), "crew_workflows"));
    for table in COUNTEREXAMPLE_TABLES {
        assert!(has_table(&reopened.reader(), table));
    }
}

#[test]
fn usage_128_without_next_gen_markers_is_not_stolen_on_an_integrated_base() {
    // A valid 1..127 database carrying the pre-merge feature-branch ledger (usage at 128,
    // direct messages 129, partial read 130, deliverables 131; no Next-Gen marker) beside
    // Counterexamples tables. Reconcile must refuse before changing anything: the old ledger's
    // 128 is not main's continuity schema.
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
             DROP TABLE usage_requests;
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

#[test]
fn migration_151_rewind_preserves_existing_measured_columns_and_data() {
    let dir = TempDir::new();
    let path = dir.path().join("migration-151-rewind.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let project = store
        .add_project(NewProject {
            path: &dir.path().join("repo").to_string_lossy(),
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    drop(store);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn.execute(
            "INSERT INTO crew_reality_runs (id, project_id, title, requirement, base_revision, fixture_digest, criteria_json, time_budget_secs, spend_budget_cents, status, created_by, created_at, updated_at) VALUES ('run-151', ?1, 't', 'r', 'rev', 'dig', '{}', 60, 100, 'running', 'user', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [&project.id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO crew_reality_candidates (id, run_id, project_id, label, worktree_branch, status, offline_compatible_measured, accessibility_passed_measured, metrics_json, created_at, updated_at) VALUES ('cand-151', 'run-151', ?1, 'a', 'br', 'passed', 0, 0, '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [&project.id],
        )
        .unwrap();
        conn.execute("DELETE FROM schema_migrations WHERE version = 151", [])
            .unwrap();
    }
    let reopened = Store::open(&path, "epoch-a").unwrap();
    assert!(recorded_versions(&reopened).contains(&151));
    let measured: (i64, i64) = reopened
        .reader()
        .query_row(
            "SELECT offline_compatible_measured, accessibility_passed_measured FROM crew_reality_candidates WHERE id = 'cand-151'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(measured, (0, 0));
}

#[test]
fn migrations_152_and_153_rewind_preserve_rows_checksums_and_fail_closed_without_index() {
    let dir = TempDir::new();
    let path = dir.path().join("migrations-152-153-rewind.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let project = store
        .add_project(NewProject {
            path: &dir.path().join("repo").to_string_lossy(),
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    drop(store);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for sql in [
            "INSERT INTO crew_feature_health (id, project_id, feature_key, title, health_state, bound_decision_ids_json, bound_check_ids_json, bound_paths_json, bound_design_frames_json, created_at, updated_at) VALUES ('fh-152', ?1, 'k', 't', 'at_risk', '[]', '[]', '[]', '[]', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            "INSERT INTO crew_feature_repair_proposals (id, project_id, feature_id, feature_key, title, revision, attempt, reason, status, created_at, updated_at) VALUES ('prop-152', ?1, 'fh-152', 'k', 't', 'rev', 1, 'r', 'open', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            "INSERT INTO crew_decisions (id, project_id, domain, title, created_at, updated_at) VALUES ('dec-153', ?1, 'd', 't', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            "INSERT INTO crew_decision_versions (id, decision_id, project_id, version_num, rule_summary, choice_kind, assumptions_json, invalidation_conditions_json, lifecycle_state, source_kind, origin_revision, approved_by, created_at) VALUES ('ver-153', 'dec-153', ?1, 1, 's', 'k', '[]', '[]', 'recorded', 'person_direct', 'rev', 'user', '2026-01-01T00:00:00Z')",
            "INSERT INTO crew_decision_task_seen (project_id, task_key, decision_version_id, seen_at) VALUES (?1, 'task-153', 'ver-153', '2026-01-01T00:00:00Z')",
        ] {
            conn.execute(sql, [&project.id]).unwrap();
        }
        conn.execute(
            "DELETE FROM schema_migrations WHERE version IN (152, 153)",
            [],
        )
        .unwrap();
    }
    let reopened = Store::open(&path, "epoch-a").unwrap();
    let reader = reopened.reader();
    let cases = [
        (152_i64, "crew_feature_repair_proposals_by_project"),
        (153_i64, "crew_decision_task_seen_by_version"),
    ];
    for (version, index) in cases {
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
        assert!(crate::db::migration_checksum::has_index(&reader, index).unwrap());
    }
    let prop: String = reader
        .query_row(
            "SELECT reason FROM crew_feature_repair_proposals WHERE id = 'prop-152'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(prop, "r");
    let seen: String = reader
        .query_row(
            "SELECT seen_at FROM crew_decision_task_seen WHERE task_key = 'task-153'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(seen, "2026-01-01T00:00:00Z");
    drop(reader);
    drop(reopened);

    // Fail closed if a table exists without its secondary index.
    for (version, index) in cases {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(&format!("DROP INDEX {index}"), []).unwrap();
        conn.execute(
            "DELETE FROM schema_migrations WHERE version = ?1",
            [version],
        )
        .unwrap();
        drop(conn);
        assert!(Store::open(&path, "epoch-b").is_err());
        let conn = rusqlite::Connection::open(&path).unwrap();
        let recorded: bool = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE version = ?1)",
                [version],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!recorded);
        let sql = migrations::MIGRATIONS
            .iter()
            .find(|(v, _)| *v == version)
            .unwrap()
            .1;
        let create_index = sql.split(';').find(|s| s.contains("CREATE INDEX")).unwrap();
        conn.execute_batch(create_index).unwrap();
        drop(conn);
        assert!(Store::open(&path, "epoch-c").is_ok());
    }
}
