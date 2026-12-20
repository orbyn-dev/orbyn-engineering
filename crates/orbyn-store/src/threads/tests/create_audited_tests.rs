//! Atomicity tests for `Store::create_thread_audited`.

use serde_json::Value;

use crate::testing::TempDir;
use crate::{AuditRecord, NewProject, NewThread, Store};

fn fixture() -> (TempDir, Store, String) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
    let project_id = store
        .add_project(NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id;
    (dir, store, project_id)
}

fn sample_thread(project_id: &str, parent_thread_id: Option<&str>) -> NewThread {
    NewThread {
        project_id: project_id.to_owned(),
        title: "Delegated task".into(),
        engine: "fake".into(),
        model: None,
        cwd: "/repo".into(),
        worktree: None,
        skill_profile: None,
        parent_thread_id: parent_thread_id.map(str::to_owned),
        relation: parent_thread_id.map(|_| "subagent".to_owned()),
        scratch: false,
    }
}

fn delegate_audit(parent_id: &str) -> AuditRecord {
    AuditRecord {
        actor: "user".into(),
        action: "thread.delegate".into(),
        target: parent_id.to_owned(),
        decision: None,
        source: "user".into(),
        thread_id: None,
        run_id: None,
        detail: Value::Null,
    }
}

#[test]
fn create_thread_audited_persists_thread_parent_run_and_audit_atomically() {
    let (_dir, store, project_id) = fixture();
    let parent = store
        .create_thread(sample_thread(&project_id, None))
        .unwrap();
    let child = store
        .create_thread_audited(
            sample_thread(&project_id, Some(&parent.id)),
            Some("run-parent-1"),
            &delegate_audit(&parent.id),
        )
        .unwrap();
    let parent_run_id: Option<String> = store
        .reader()
        .query_row(
            "SELECT parent_run_id FROM threads WHERE id = ?1",
            [&child.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(parent_run_id.as_deref(), Some("run-parent-1"));
    let audits = store
        .list_audit_by_action("thread.delegate", None, 10)
        .unwrap();
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].actor, "user");
    assert_eq!(audits[0].target, parent.id);
    assert_eq!(audits[0].source, "user");
    assert_eq!(audits[0].decision, None);
    assert_eq!(audits[0].thread_id, None);
    assert_eq!(audits[0].run_id, None);
    assert_eq!(audits[0].detail, Value::Null);
}

#[test]
fn create_thread_audited_rolls_back_thread_when_audit_insert_fails() {
    let (_dir, store, project_id) = fixture();
    let parent = store
        .create_thread(sample_thread(&project_id, None))
        .unwrap();
    store
        .writer()
        .execute_batch(
            "CREATE TRIGGER reject_delegate_audit BEFORE INSERT ON audit_events \
             WHEN NEW.action = 'thread.delegate' \
             BEGIN SELECT RAISE(ABORT, 'test audit failure'); END;",
        )
        .unwrap();
    let result = store.create_thread_audited(
        sample_thread(&project_id, Some(&parent.id)),
        Some("run-parent-1"),
        &delegate_audit(&parent.id),
    );
    assert!(result.is_err());
    let threads = store.list_all_threads(&project_id).unwrap();
    assert_eq!(
        threads.len(),
        1,
        "child thread must roll back with audit failure"
    );
    assert_eq!(threads[0].id, parent.id);
    assert!(
        store
            .list_audit_by_action("thread.delegate", None, 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn create_thread_audited_writes_no_phantom_audit_when_thread_insert_fails() {
    let (_dir, store, _) = fixture();
    let result = store.create_thread_audited(
        sample_thread("missing-project-id", None),
        Some("run-parent-1"),
        &delegate_audit("parent-thread-id"),
    );
    assert!(result.is_err());
    assert!(
        store
            .list_audit_by_action("thread.delegate", None, 10)
            .unwrap()
            .is_empty(),
        "failed thread creation must not leave a phantom thread.delegate audit row"
    );
}
