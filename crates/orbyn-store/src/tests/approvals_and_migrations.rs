//! Approval decisions, remember rules, audit append-only, migrations, and hub wakeup tests.

use std::sync::Arc;

use orbyn_contracts::{
    ActionKind, AgUiEvent, ApprovalState, PolicyDecision, PolicyEffect, RunState,
};
use serde_json::json;

use super::{delta, fixture, pending, running};
use crate::error::CoreError;
use crate::migrations;
use crate::testing::TempDir;
use crate::*;

#[test]
fn first_decision_wins_and_duplicate_reports_it() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    assert_eq!(f.store.run(&run).unwrap().state, RunState::AwaitingApproval);
    let first = f
        .store
        .decide_approval(&approval.id, true, false, "a")
        .unwrap();
    assert_eq!(first.state, ApprovalState::Allowed);
    assert_eq!(f.store.run(&run).unwrap().state, RunState::Running);
    match f.store.decide_approval(&approval.id, false, false, "b") {
        Err(CoreError::AlreadyDecided(existing)) => {
            assert_eq!(existing.state, ApprovalState::Allowed);
            assert_eq!(existing.decided_by.as_deref(), Some("a"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn racing_decisions_have_one_winner() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    let store = Arc::new(f.store);
    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|index| {
                let store = store.clone();
                let id = approval.id.clone();
                scope.spawn(move || store.decide_approval(&id, index % 2 == 0, false, "racer"))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Err(CoreError::AlreadyDecided(_))))
            .count(),
        7
    );
}

#[test]
fn timeout_cannot_overturn_a_decision() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    f.store
        .decide_approval(&approval.id, true, false, "a")
        .unwrap();
    let standing = f.store.expire_approval(&approval.id, "timeout").unwrap();
    assert_eq!(standing.state, ApprovalState::Allowed);
}

#[test]
fn finishing_expires_pending_approvals_and_blocks_new_ones() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    let (_, expired) = f.store.finish_run(&run, RunState::Cancelled, None).unwrap();
    assert_eq!(expired.len(), 1);
    assert!(matches!(
        f.store.decide_approval(&approval.id, true, false, "late"),
        Err(CoreError::AlreadyDecided(_))
    ));
    let late = f.store.create_approval(NewApproval {
        id: new_id(),
        run_id: run.clone(),
        engine: "fake".into(),
        kind: ActionKind::Command,
        target: "x".into(),
        summary: "x".into(),
        detail: json!({}),
        decision: PolicyDecision {
            effect: PolicyEffect::Ask,
            rule_id: None,
            source: "default".into(),
            reason: String::new(),
        },
        via: None,
    });
    assert!(matches!(late, Err(CoreError::RunClosed)));
}

#[test]
fn remember_stores_an_exact_rule_never_a_wildcard() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    f.store
        .decide_approval(&approval.id, true, true, "a")
        .unwrap();
    let rules = f.store.list_rules().unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].effect, PolicyEffect::Allow);
    assert_eq!(rules[0].pattern, "=ls *");
    assert_eq!(rules[0].engine.as_deref(), Some("fake"));
}

#[test]
fn denied_decision_does_not_remember() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    f.store
        .decide_approval(&approval.id, false, true, "a")
        .unwrap();
    assert!(f.store.list_rules().unwrap().is_empty());
}

#[test]
fn audit_is_append_only_at_the_database() {
    let f = fixture();
    assert!(!f.store.list_audit(None, 10).unwrap().is_empty());
    let conn = f.store.writer();
    let update = conn.execute("UPDATE audit_events SET actor = 'x'", []);
    assert!(update.unwrap_err().to_string().contains("append-only"));
    let delete = conn.execute("DELETE FROM audit_events", []);
    assert!(delete.unwrap_err().to_string().contains("append-only"));
}

#[test]
fn newer_database_is_refused_unchanged() {
    let f = fixture();
    f.store
        .writer()
        .execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (9999, 'x')",
            [],
        )
        .unwrap();
    assert!(matches!(
        Store::open(&f.path, "epoch-b").err(),
        Some(CoreError::DatabaseTooNew { found: 9999, .. })
    ));
}

#[test]
fn migration_versions_run_from_one_with_no_gap_through_the_account_owner() {
    let versions: Vec<i64> = migrations::MIGRATIONS
        .iter()
        .map(|(version, _)| *version)
        .collect();
    assert!(
        versions.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "a gap or a repeat"
    );
    assert_eq!(versions.first(), Some(&1));
    // 33 and 34 are the Crew's; 35 adds the account's owning column.
    for version in [33, 34, 35] {
        assert!(
            versions.contains(&version),
            "migration {version} is missing"
        );
    }
    // A database from before the owner column, with a sync zone already in it, upgraded through the store's own path:
    // the zone has no owner until one is claimed, so migration 35 must not invent one by defaulting the column.
    let dir = TempDir::new();
    let path = dir.path().join("before-the-owner.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version <= 34)
    {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO account_sync (zone, capture, device) VALUES ('zone-1', 1, 'device-1')",
        [],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&path, "epoch-b").unwrap();
    assert_eq!(
        store.account_owner("zone-1").unwrap(),
        None,
        "a zone from before the owner column has no owner, not a defaulted one"
    );
    store.account_claim("zone-1", "account-1").unwrap();
    assert_eq!(
        store.account_owner("zone-1").unwrap().as_deref(),
        Some("account-1"),
        "the column migration 35 adds holds the owner once one is claimed"
    );
}

#[test]
fn migrations_apply_once() {
    let f = fixture();
    drop(Store::open(&f.path, "epoch-b").unwrap());
    let count: i64 = f
        .store
        .reader()
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(count, migrations::MIGRATIONS.len() as i64);

    // Calling migrate() on a query_only connection proves the fast-path skips all DDL/write transactions.
    let mut ro = rusqlite::Connection::open(&f.path).unwrap();
    ro.pragma_update(None, "query_only", "ON").unwrap();
    assert!(crate::migrate(&mut ro).unwrap().is_none());
    drop(ro);
}

#[test]
fn fresh_database_reports_storage_and_preserves_writes_after_reopen() {
    let f = fixture();
    let (bytes, reclaimable) = f.store.database_storage().unwrap();
    assert!(bytes > 0);
    assert!(reclaimable <= bytes);
    f.store.set_setting("storage-test", "persisted").unwrap();
    drop(f.store);

    let reopened = Store::open(&f.path, "epoch-b").unwrap();
    assert_eq!(
        reopened.setting("storage-test").unwrap().as_deref(),
        Some("persisted")
    );
}

#[test]
fn events_are_gapless_per_thread_and_survive_reopen() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    f.store.append_run_event(&run, &delta()).unwrap();
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    let reopened = Store::open(&f.path, "epoch-b").unwrap();
    let events = reopened.events_after(&f.thread, 0, 100).unwrap();
    let seqs: Vec<i64> = events.iter().map(|event| event.seq).collect();
    assert_eq!(seqs, (1..=seqs.len() as i64).collect::<Vec<_>>());
    assert!(matches!(events[0].event, AgUiEvent::RunStarted { .. }));
    assert!(matches!(
        events.last().unwrap().event,
        AgUiEvent::RunFinished { .. }
    ));
}

#[test]
fn hub_wakes_only_after_commit() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let receiver = f.store.hub().subscribe(&f.thread);
    assert!(!receiver.has_changed().unwrap());
    // A rejected write commits nothing, so nothing wakes.
    let _ = f.store.append_run_event("missing", &delta());
    assert!(!receiver.has_changed().unwrap());
    let event = f.store.append_run_event(&run, &delta()).unwrap();
    assert!(receiver.has_changed().unwrap());
    assert_eq!(*receiver.borrow(), event.seq);
}

#[test]
fn deleting_an_active_thread_is_refused_and_audit_survives_deletion() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    assert!(matches!(
        f.store.delete_thread(&f.thread, "a"),
        Err(CoreError::ThreadBusy)
    ));
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    f.store.delete_thread(&f.thread, "a").unwrap();
    assert!(!f.store.list_audit(Some(&f.thread), 50).unwrap().is_empty());
}

#[test]
fn claude_engine_path_cleanup_removes_the_retired_preference() {
    let dir = TempDir::new();
    let path = dir.path().join("legacy-claude-path.sqlite3");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
        )
        .unwrap();
        for (version, sql) in migrations::MIGRATIONS.iter().filter(|(v, _)| *v <= 143) {
            conn.execute_batch(sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
                [version],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('pref:claude_engine_path', '\"sdk\"')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO project_preferences (project_id, key, value) VALUES ('p', 'claude_engine_path', '\"cli\"')",
            [],
        )
        .unwrap();
    }
    let store = Store::open(&path, "epoch-b").unwrap();
    assert!(store.setting("pref:claude_engine_path").unwrap().is_none());
    let remaining: i64 = store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM project_preferences WHERE key IN ('pref:claude_engine_path', 'claude_engine_path')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn migration_150_preserves_decision_rows_and_allows_counterexample_values() {
    // A database stopped before migration 150 keeps its existing decision rows and child
    // evidence, and afterwards accepts the dedicated counterexample_comparison values.
    let dir = TempDir::new();
    let path = dir.path().join("before-provenance.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version <= 149)
    {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute_batch(
        "INSERT INTO projects(id, name, path, trusted, is_git, created_at)
         VALUES ('p1', 'P', '/tmp/provenance-p1', 1, 0, '2026-01-01T00:00:00Z');
         INSERT INTO crew_decisions(id, project_id, domain, title, created_at, updated_at)
         VALUES ('d1', 'p1', 'product_behavior', 'Rule', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
         INSERT INTO crew_decision_versions(
             id, decision_id, project_id, version_num, rule_summary, choice_kind, rationale,
             assumptions_json, invalidation_conditions_json, lifecycle_state, source_kind,
             origin_revision, approved_by, created_at)
         VALUES ('v1', 'd1', 'p1', 1, 'Old rule', 'custom', '', '[]', '[]', 'recorded',
             'person_direct', 'rev-1', 'person', '2026-01-01T00:00:00Z');
         INSERT INTO crew_decision_evidence(
             id, decision_version_id, project_id, check_id, check_kind, tested_revision,
             config_digest, result, recorded_at)
         VALUES ('e1', 'v1', 'p1', 'check-1', 'project_test', 'rev-1', 'digest-1', 'pass',
             '2026-01-01T00:00:00Z');",
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&path, "epoch-b").unwrap();
    let source: String = store
        .reader()
        .query_row(
            "SELECT source_kind FROM crew_decision_versions WHERE id='v1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(source, "person_direct");
    let check: String = store
        .reader()
        .query_row(
            "SELECT check_kind FROM crew_decision_evidence WHERE id='e1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(check, "project_test");
    store
        .writer()
        .execute_batch(
            "INSERT INTO crew_decisions(id, project_id, domain, title, created_at, updated_at)
             VALUES ('d2', 'p1', 'product_behavior', 'Comparison', '2026-01-01T00:00:01Z', '2026-01-01T00:00:01Z');
             INSERT INTO crew_decision_versions(
                 id, decision_id, project_id, version_num, rule_summary, choice_kind, rationale,
                 assumptions_json, invalidation_conditions_json, lifecycle_state, source_kind,
                 source_ref_id, origin_revision, approved_by, created_at)
             VALUES ('v2', 'd2', 'p1', 1, 'Chosen fix', 'custom', '', '[]', '[]', 'recorded',
                 'counterexample_comparison', 'cmp-1', 'rev-1', 'person', '2026-01-01T00:00:02Z');
             INSERT INTO crew_decision_evidence(
                 id, decision_version_id, project_id, check_id, check_kind, tested_revision,
                 config_digest, result, recorded_at)
             VALUES ('e2', 'v2', 'p1', 'counterexample:cmp-1', 'counterexample_comparison',
                 'rev-1', 'digest-1', 'pass', '2026-01-01T00:00:02Z');",
        )
        .unwrap();
    let stored: (String, String) = store
        .reader()
        .query_row(
            "SELECT v.source_kind, e.check_kind FROM crew_decision_versions v
             JOIN crew_decision_evidence e ON e.decision_version_id=v.id WHERE v.id='v2'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            "counterexample_comparison".to_owned(),
            "counterexample_comparison".to_owned()
        )
    );
}

#[test]
fn user_version_fast_path_persists_and_still_verifies_checksums() {
    let f = fixture();
    let latest = migrations::MIGRATIONS.last().unwrap().0;
    let p = |c: &rusqlite::Connection, k: &str| {
        c.query_row(&format!("PRAGMA {k}"), [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(p(&f.store.writer(), "user_version"), latest);
    drop(f.store);

    let reopened = Store::open(&f.path, "epoch-fast").unwrap();
    assert!(reopened.upgrade().is_none());
    assert_eq!(p(&reopened.writer(), "user_version"), latest);
    let count: i64 = reopened
        .reader()
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, migrations::MIGRATIONS.len() as i64);

    // Calling migrate() on a query_only connection proves the fast-path skips all DDL/write transactions.
    let mut ro = rusqlite::Connection::open(&f.path).unwrap();
    ro.pragma_update(None, "query_only", "ON").unwrap();
    assert!(crate::migrate(&mut ro).unwrap().is_none());
    drop(ro);

    reopened
        .writer()
        .execute(
            "UPDATE schema_migrations SET checksum = 'tampered' WHERE version = ?1",
            [latest],
        )
        .unwrap();
    drop(reopened);

    let err = Store::open(&f.path, "epoch-tampered")
        .err()
        .expect("drift refused");
    assert!(err.to_string().contains("checksum mismatch"), "{err}");
}

#[test]
fn sqlite_pragmas_and_optimize_apply_without_fast_test_gate() {
    let p = |c: &rusqlite::Connection, k: &str| {
        c.query_row(&format!("PRAGMA {k}"), [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let f = fixture();
    assert_eq!(p(&f.store.writer(), "temp_store"), 2);
    assert_eq!(p(&f.store.reader(), "temp_store"), 2);
    f.store.optimize();

    let dir = TempDir::new();
    let prod_path = dir.path().join("prod-pragmas.sqlite3");
    let writer = rusqlite::Connection::open(&prod_path).unwrap();
    crate::db::pragmas::apply_common(&writer, false).unwrap();
    crate::db::pragmas::configure_writer(&writer, false).unwrap();
    assert_eq!(p(&writer, "temp_store"), 2);
    assert_eq!(p(&writer, "synchronous"), 1);
    assert_eq!(p(&writer, "cache_size"), -65_536);
    assert_eq!(p(&writer, "journal_size_limit"), 67_108_864);
    assert_eq!(p(&writer, "wal_autocheckpoint"), 1_000);

    let reader = rusqlite::Connection::open(&prod_path).unwrap();
    crate::db::pragmas::apply_common(&reader, false).unwrap();
    crate::db::pragmas::configure_reader(&reader, false, true).unwrap();
    assert_eq!(p(&reader, "cache_size"), -32_768);
    assert_eq!(p(&reader, "query_only"), 1);
    assert!(p(&reader, "mmap_size") >= 0);
}

#[test]
fn list_threads_static_branches_preserve_pin_position_and_created_order() {
    use super::thread_in;
    use orbyn_contracts::UpdateThread;

    let f = fixture();
    let p1 = f.store.thread(&f.thread).unwrap().project_id;
    let p2 = f
        .store
        .add_project(NewProject {
            path: "/repo-2",
            name: "repo-2",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id;
    let (a, b, pin1, pin2, u2) = (
        f.thread.clone(),
        thread_in(&f.store, &p1),
        thread_in(&f.store, &p1),
        thread_in(&f.store, &p2),
        thread_in(&f.store, &p2),
    );
    let (ap1, aa, ab, a2) = (
        thread_in(&f.store, &p1),
        thread_in(&f.store, &p1),
        thread_in(&f.store, &p1),
        thread_in(&f.store, &p2),
    );
    for id in [&ap1, &aa, &ab, &a2] {
        f.store
            .update_thread(
                id,
                &UpdateThread {
                    archived: Some(true),
                    ..Default::default()
                },
                "t",
            )
            .unwrap();
    }
    for id in [&pin1, &pin2, &ap1] {
        f.store
            .update_thread(
                id,
                &UpdateThread {
                    pinned: Some(true),
                    ..Default::default()
                },
                "t",
            )
            .unwrap();
    }
    {
        let w = f.store.writer();
        for (id, pos, ts) in [
            (&pin1, 2, "2026-01-01T00:00:01Z"),
            (&pin2, 1, "2026-01-01T00:00:02Z"),
            (&a, 0, "2026-01-01T00:00:03Z"),
            (&b, 0, "2026-01-01T00:00:04Z"),
            (&u2, 1, "2026-01-01T00:00:05Z"),
            (&ap1, 3, "2026-01-01T00:00:01Z"),
            (&aa, 0, "2026-01-01T00:00:02Z"),
            (&ab, 0, "2026-01-01T00:00:06Z"),
            (&a2, 2, "2026-01-01T00:00:03Z"),
        ] {
            w.execute(
                "UPDATE threads SET position = ?2, created_at = ?3 WHERE id = ?1",
                rusqlite::params![id, pos, ts],
            )
            .unwrap();
        }
    }
    let ids = |xs: Vec<orbyn_contracts::Thread>| xs.into_iter().map(|t| t.id).collect::<Vec<_>>();
    assert_eq!(
        ids(f.store.list_threads(None, false).unwrap()),
        vec![pin2, pin1.clone(), b.clone(), a.clone(), u2]
    );
    assert_eq!(
        ids(f.store.list_threads(Some(&p1), false).unwrap()),
        vec![pin1, b, a]
    );
    assert_eq!(
        ids(f.store.list_threads(None, true).unwrap()),
        vec![ap1.clone(), ab.clone(), aa.clone(), a2]
    );
    assert_eq!(
        ids(f.store.list_threads(Some(&p1), true).unwrap()),
        vec![ap1, ab, aa]
    );
}
