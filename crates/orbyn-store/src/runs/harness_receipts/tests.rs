use rusqlite::Connection;

use super::*;
use crate::migrations;
use crate::runs::Admission;
use crate::testing::TempDir;
use crate::{NewProject, NewThread, Store};

fn open_with_run() -> (TempDir, Store, String, String) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    let project = store
        .add_project(NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "harness".into(),
            engine: "codex".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "apply edit",
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    (dir, store, thread.id, run.id)
}

fn intent(run_id: &str, step_index: u32, call_id: &str, digest: &str) -> NewHarnessStepIntent {
    NewHarnessStepIntent {
        key: HarnessReceiptKey {
            run_id: run_id.to_owned(),
            step_index,
            call_id: call_id.to_owned(),
        },
        tool_name: "write_file".into(),
        request_digest: digest.to_owned(),
        capability_version: 1,
        target_revision: Some("rev-1".into()),
    }
}

#[test]
fn intent_dispatch_and_finalize_enforce_digest_idempotency_and_bounds() {
    let (_dir, store, _thread, run_id) = open_with_run();
    let first = store
        .record_harness_intent(&intent(&run_id, 0, "call-1", "digest-a"))
        .unwrap();
    assert_eq!(first.state, HarnessReceiptState::Intent);
    assert_eq!(
        store
            .record_harness_intent(&intent(&run_id, 0, "call-1", "digest-a"))
            .unwrap(),
        first
    );
    let conflict = store.record_harness_intent(&intent(&run_id, 0, "call-1", "digest-b"));
    assert!(matches!(conflict, Err(CoreError::Invalid(ref msg)) if msg.contains("conflict")));

    // Changing any immutable field on a duplicate key fails closed even with matching digest.
    let mut changed_tool = intent(&run_id, 0, "call-1", "digest-a");
    changed_tool.tool_name = "delete_file".into();
    assert!(store.record_harness_intent(&changed_tool).is_err());
    let mut changed_cap = intent(&run_id, 0, "call-1", "digest-a");
    changed_cap.capability_version = 2;
    assert!(store.record_harness_intent(&changed_cap).is_err());
    let mut changed_rev = intent(&run_id, 0, "call-1", "digest-a");
    changed_rev.target_revision = Some("rev-other".into());
    assert!(store.record_harness_intent(&changed_rev).is_err());

    // Completed and Unknown require prior Dispatched; Denied is allowed directly from Intent.
    assert!(
        store
            .finalize_harness_receipt(
                &first.key,
                "digest-a",
                HarnessReceiptState::Completed,
                Some("premature"),
                None
            )
            .is_err()
    );
    assert!(
        store
            .finalize_harness_receipt(
                &first.key,
                "digest-a",
                HarnessReceiptState::Unknown,
                None,
                None
            )
            .is_err()
    );
    let denied_intent = store
        .record_harness_intent(&intent(&run_id, 9, "call-denied", "digest-deny"))
        .unwrap();
    assert_eq!(
        store
            .finalize_harness_receipt(
                &denied_intent.key,
                "digest-deny",
                HarnessReceiptState::Denied,
                Some("policy"),
                None
            )
            .unwrap()
            .state,
        HarnessReceiptState::Denied
    );

    assert!(
        store
            .mark_harness_dispatched(&first.key, "wrong-digest")
            .is_err()
    );
    let dispatched = store
        .mark_harness_dispatched(&first.key, "digest-a")
        .unwrap();
    assert_eq!(dispatched.state, HarnessReceiptState::Dispatched);
    assert_eq!(
        store
            .mark_harness_dispatched(&first.key, "digest-a")
            .unwrap(),
        dispatched
    );

    let huge = format!("{}🚀tail", "a".repeat(MAX_HARNESS_RECEIPT_RESULT_BYTES - 1));
    let completed = store
        .finalize_harness_receipt(
            &first.key,
            "digest-a",
            HarnessReceiptState::Completed,
            Some(&huge),
            Some("rev-2"),
        )
        .unwrap();
    assert_eq!(completed.state, HarnessReceiptState::Completed);
    assert_eq!(completed.observed_revision.as_deref(), Some("rev-2"));
    assert_eq!(
        completed.redacted_result.as_deref().unwrap().len(),
        MAX_HARNESS_RECEIPT_RESULT_BYTES - 1
    );
    assert!(
        store
            .finalize_harness_receipt(
                &first.key,
                "digest-a",
                HarnessReceiptState::Failed,
                Some("err"),
                None
            )
            .is_err()
    );
    assert!(
        store
            .mark_harness_dispatched(&first.key, "digest-a")
            .is_err()
    );
}

#[test]
fn startup_recovery_reconciles_dispatched_to_unknown_and_marks_thread_uncertain() {
    let (dir, store, thread_id, run_id) = open_with_run();
    let db_path = dir.path().join("orbyn.sqlite3");

    let s0 = store
        .record_harness_intent(&intent(&run_id, 0, "c0", "d0"))
        .unwrap();
    store.mark_harness_dispatched(&s0.key, "d0").unwrap();
    store
        .finalize_harness_receipt(
            &s0.key,
            "d0",
            HarnessReceiptState::Completed,
            Some("done"),
            Some("rev-2"),
        )
        .unwrap();
    let s1 = store
        .record_harness_intent(&intent(&run_id, 1, "c1", "d1"))
        .unwrap();
    store.mark_harness_dispatched(&s1.key, "d1").unwrap();
    store
        .record_harness_intent(&intent(&run_id, 2, "c2", "d2"))
        .unwrap();
    drop(store);

    let restarted = Store::open(&db_path, "epoch-b").unwrap();
    let recovery = restarted.recover().unwrap();
    assert_eq!(recovery.interrupted_runs, 1);
    assert!(recovery.uncertain_threads.contains(&thread_id));
    let receipts = restarted.list_harness_receipts(&run_id).unwrap();
    assert_eq!(
        receipts.iter().map(|r| r.state).collect::<Vec<_>>(),
        vec![
            HarnessReceiptState::Completed,
            HarnessReceiptState::Unknown,
            HarnessReceiptState::Intent,
        ]
    );
}

#[test]
fn migration_idempotency_pre_154_upgrade_and_cascade_delete() {
    let dir = TempDir::new();
    let path = dir.path().join("pre-154.sqlite3");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
        )
        .unwrap();
        for (version, sql) in migrations::MIGRATIONS.iter().filter(|(v, _)| *v < 154) {
            conn.execute_batch(sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'fixture')",
                [version],
            )
            .unwrap();
        }
        conn.execute("INSERT INTO projects (id, name, path, trusted, is_git, created_at) VALUES ('p1', 'p', '/p', 1, 1, 'now')", []).unwrap();
        conn.execute("INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at) VALUES ('t1', 'p1', 'old', 'claude', '/p', 'now', 'now')", []).unwrap();
        conn.execute("INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at) VALUES ('r1', 't1', 'claude', 'completed', 'e', 'now', 'now')", []).unwrap();
    }

    let store = Store::open(&path, "epoch-1").unwrap();
    assert!(store.list_harness_receipts("r1").unwrap().is_empty());
    assert!(
        store
            .reconcile_interrupted_harness_receipts("r1")
            .unwrap()
            .is_empty()
    );
    let rec = store
        .record_harness_intent(&intent("r1", 0, "c0", "d0"))
        .unwrap();
    drop(store);

    let reopened = Store::open(&path, "epoch-2").unwrap();
    assert_eq!(
        reopened.get_harness_receipt(&rec.key).unwrap(),
        Some(rec.clone())
    );

    // Simulate interrupted migration 154: table exists, version 154 not recorded yet.
    reopened
        .writer()
        .execute("DELETE FROM schema_migrations WHERE version = 154", [])
        .unwrap();
    drop(reopened);
    let reapplied = Store::open(&path, "epoch-3").unwrap();
    assert_eq!(reapplied.get_harness_receipt(&rec.key).unwrap(), Some(rec));

    reapplied
        .writer()
        .execute("DELETE FROM threads WHERE id = 't1'", [])
        .unwrap();
    assert!(reapplied.list_harness_receipts("r1").unwrap().is_empty());
}
