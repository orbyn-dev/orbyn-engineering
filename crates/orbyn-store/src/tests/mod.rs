//! Store integration and persistence tests.

use std::path::PathBuf;

use orbyn_contracts::{ActionKind, AgUiEvent, PolicyDecision, PolicyEffect};
use serde_json::json;

use crate::error::Result;
use crate::testing::TempDir;
use crate::util::new_id;
use crate::{Admission, NewApproval, NewThread, Store};

mod approvals_and_migrations;
mod chief_comms;
mod chief_comms_reply;
mod corrupt_json;

mod crew_batch_budgets;
mod hydration;
mod migration_checksums;
mod perf_budgets;
mod permissions;
mod read_pool;
mod runs_and_admission;
mod scrub_reads;
mod store_cascades;
mod store_integrity;
mod thread_tool_events;
mod usage_and_recovery;
mod usage_query;
mod usage_retention;

pub(super) struct Fixture {
    pub(super) path: PathBuf,
    pub(super) store: Store,
    pub(super) thread: String,
    _dir: TempDir,
}

/// Opens a pre-migration SQLite database with `MIGRATIONS` replayed through `through` (inclusive).
pub(crate) fn legacy_db_at(
    filename: &str,
    through: i64,
    foreign_keys: bool,
) -> (TempDir, PathBuf, rusqlite::Connection) {
    let dir = TempDir::new();
    let path = dir.path().join(filename);
    let conn = rusqlite::Connection::open(&path).unwrap();
    if foreign_keys {
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    }
    // Commit the historical fixture before the test opens or upgrades it. On
    // Windows each autocommitted statement can require another disk flush.
    let fixture = conn.unchecked_transaction().unwrap();
    fixture
        .execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
        )
        .unwrap();
    for (version, sql) in crate::migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version <= through)
    {
        fixture.execute_batch(sql).unwrap();
        fixture
            .execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'fixture')",
                [version],
            )
            .unwrap();
    }
    fixture.commit().unwrap();
    (dir, path, conn)
}

pub(super) fn fixture() -> Fixture {
    let dir = TempDir::new();
    let path = dir.path().join("orbyn.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let project = store
        .add_project(crate::NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    let thread = thread_in(&store, &project.id);
    Fixture {
        _dir: dir,
        path,
        store,
        thread,
    }
}

pub(super) fn thread_in(store: &Store, project: &str) -> String {
    store
        .create_thread(NewThread {
            project_id: project.to_owned(),
            title: "t".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id
}

pub(super) fn admit(store: &Store, thread: &str) -> Result<orbyn_contracts::Run> {
    store.admit_run(Admission {
        thread_id: thread,
        prompt: "hi",
        actor: "tester",
    })
}

pub(super) fn pending(store: &Store, run: &str) -> orbyn_contracts::Approval {
    store
        .create_approval(NewApproval {
            id: new_id(),
            run_id: run.to_owned(),
            engine: "fake".into(),
            kind: ActionKind::Command,
            target: "ls *".into(),
            summary: "ls".into(),
            detail: json!({}),
            decision: PolicyDecision {
                effect: PolicyEffect::Ask,
                rule_id: None,
                source: "default".into(),
                reason: "no rule".into(),
            },
            via: None,
        })
        .unwrap()
}

pub(super) fn running(store: &Store, thread: &str) -> String {
    let run = admit(store, thread).unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    run.id
}

pub(super) fn delta() -> AgUiEvent {
    AgUiEvent::TextMessageContent {
        message_id: "m".into(),
        delta: "x".into(),
    }
}

pub(crate) fn seed_attachment(store: &crate::Store, thread: &str, id: &str) {
    store
        .writer()
        .execute(
            "INSERT INTO attachments (id,thread_id,name,mime,size,path,created_at)
         VALUES (?1,?2,'shot.png','image/png',4,'test','now')",
            [id, thread],
        )
        .unwrap();
}
