//! Store tests that depend on `orbyn-core` domain types (`Core`, `CoreConfig`, `SearchScope`,
//! `CrewGoalStore`, `BotDrainScheduler`, `waiting_count`, `record_at_merge`, `hunks_of`,
//! `attribute_by_blame`). Pure store tests live in `crates/orbyn-store/`.

use std::path::PathBuf;

use rusqlite::{Connection, params};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::store::*;
use crate::testing::TempDir;

trait StoreWriterExt {
    fn writer(&self) -> std::sync::MutexGuard<'_, Connection>;
}

impl StoreWriterExt for Store {
    fn writer(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.writer_for_test()
    }
}

mod migrations {
    pub use crate::store::MIGRATIONS;
}

mod tests {
    use super::*;

    pub(super) struct Fixture {
        pub(super) path: PathBuf,
        pub(super) store: Store,
        pub(super) thread: String,
        _dir: TempDir,
    }

    pub(super) fn fixture() -> Fixture {
        let dir = TempDir::new();
        let path = dir.path().join("orbyn.sqlite3");
        let store = Store::open(&path, "epoch-a").unwrap();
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

    pub(super) fn running(store: &Store, thread: &str) -> String {
        let run = admit(store, thread).unwrap();
        store.mark_starting(&run.id).unwrap();
        store.mark_running(&run.id).unwrap();
        run.id
    }
}

mod crew_escapes_tests {
    use super::*;

    pub(super) const PROJECT: &str = "p1";

    pub(super) fn seed(
        conn: &Connection,
        n: u32,
        review_state: &str,
        reverted: Option<&str>,
        engine: &str,
        at: i64,
    ) -> String {
        let task = format!("sha256:{n:064x}");
        conn.execute(
            "INSERT OR IGNORE INTO projects (id, name, path, trusted, is_git, created_at, managed, scratch)
             VALUES (?1, 'p', '/p', 0, 1, 't', 0, 0)",
            [PROJECT],
        )
        .unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO threads (id, project_id, title, engine, cwd, created_at, updated_at)
             VALUES ('lead-1', ?1, 'lead', 'fake', '/p', 't', 't')",
            [PROJECT],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO crew_tasks (id, crew_id, run_id, created_at, updated_at) VALUES (?1, 'crew-1', ?2, 't', 't')",
            params![task, format!("run-{n}")],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO crew_runs (task_id, lead_thread_id, member) VALUES (?1, 'lead-1', 'lead-01')",
            [&task],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO crew_merges (task_id, crew_id, repo, branch, before_commit, merge_commit, candidate, risk, reasons, areas,
                                      engine, mode, files, lines, proof, not_verified, merged_unix, review_state, reverted_commit, reviewed_unix)
             VALUES (?1, 'crew-1', '/p', 'main', 'a', 'b', 'c', 'low', '[]', '[\"src/app\"]', ?2, 'full', 1, 1, '{}', '[]', ?3, ?4, ?5, ?6)",
            params![task, engine, at, review_state, reverted, reverted.map(|_| at + 10)],
        )
        .unwrap();
        task
    }

    pub(super) fn open() -> (TempDir, Store) {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
        (dir, store)
    }

    pub(super) fn escapes(store: &Store) -> Vec<EscapeRecord> {
        store.crew_escapes_of_project(PROJECT, 0).unwrap()
    }
}

mod crew_background_tests;
mod crew_capacity_tests;
mod crew_escape_retention_tests;
mod crew_goal_tests;
mod crew_person_commits_tests;
mod crew_provenance_tests;
mod thread_lifecycle_tests;
