//! Crew lessons at rest (migration 80, KC5 slice 1): the round trip, the dedupe key, the caps that hide instead of
//! deleting, the audit rows, the table's own checks and the read source 1 uses. Migration 81 adds the brief's
//! counters: a use and a use time for a lesson a brief carried, and `left_out_of` for one its key check left out.
//! Migration 84 adds the person's `rev`, the 10 s Undo and the forgotten fingerprints.

use orbyn_contracts::{AnswerKey, Brief, CrewObject};
use serde_json::Value;

pub(super) use super::crew_lessons::REPO_CAP;
use crate::testing::TempDir;
pub(super) use crate::{
    CoreError, CrewLesson, EVIDENCE_MAX, LessonEvidence, NewCrewLesson, Store, migrations,
};

mod caps_and_dedupe_tests;
mod counters_and_brief_tests;
mod rev_and_undo_tests;

macro_rules! example {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/crew/protocol/schemas/examples/",
            $name,
            ".json"
        ))
    };
}

pub(super) fn object(text: &str) -> CrewObject {
    CrewObject::parse(&serde_json::from_str::<Value>(text).unwrap()).unwrap()
}

pub(super) fn brief() -> Brief {
    match object(example!("brief.valid.basic")) {
        CrewObject::Brief(brief) => brief,
        other => panic!("{other:?}"),
    }
}

pub(super) fn key() -> AnswerKey {
    match object(example!("answer-key.valid.basic")) {
        CrewObject::AnswerKey(key) => key,
        other => panic!("{other:?}"),
    }
}

/// One project row, for the project preferences the "use lessons" switch uses.
pub(super) fn seed_project(store: &Store, project: &str) {
    store
        .writer()
        .execute(
            "INSERT OR IGNORE INTO projects (id, name, path, trusted, is_git, created_at, managed, scratch)
             VALUES (?1, 'p', ?2, 0, 1, 't', 0, 0)",
            rusqlite::params![project, format!("/{project}")],
        )
        .unwrap();
}

pub(super) fn open() -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
    (dir, store)
}

pub(super) fn lesson(
    scope: &str,
    project: Option<&str>,
    source: &str,
    text: &str,
    fingerprint: Option<&str>,
) -> NewCrewLesson {
    NewCrewLesson {
        scope: scope.to_owned(),
        project_id: project.map(str::to_owned),
        source: source.to_owned(),
        check_kind: None,
        path_class: None,
        text: text.to_owned(),
        fingerprint: fingerprint.map(str::to_owned),
        evidence: vec![LessonEvidence {
            kind: "task".to_owned(),
            id: "sha256:one".to_owned(),
        }],
        edited_by_person: source == "person",
        names_path: false,
        seen_count: None,
        window_days: None,
        correction_subtype: None,
    }
}

pub(super) fn actions(store: &Store) -> Vec<String> {
    let conn = store.reader();
    let mut statement = conn
        .prepare("SELECT action FROM audit_events ORDER BY id")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap()
}

/// One project, its lead thread, and a task with a run carrying `fingerprint`, by raw SQL.
pub(super) fn seed_task(
    store: &Store,
    project: &str,
    thread: &str,
    n: u32,
    fingerprint: &str,
    created_at: &str,
) {
    let conn = store.writer();
    conn.execute(
        "INSERT OR IGNORE INTO projects (id, name, path, trusted, is_git, created_at, managed, scratch)
         VALUES (?1, 'p', ?2, 0, 1, 't', 0, 0)",
        rusqlite::params![project, format!("/{project}")],
    )
    .unwrap();
    conn.execute(
        "INSERT OR IGNORE INTO threads (id, project_id, title, engine, cwd, created_at, updated_at)
         VALUES (?1, ?2, 'lead', 'fake', '/p', 't', 't')",
        rusqlite::params![thread, project],
    )
    .unwrap();
    let task = format!("sha256:{n:064x}");
    conn.execute(
        "INSERT INTO crew_tasks (id, crew_id, run_id, created_at, updated_at)
         VALUES (?1, 'crew-1', ?2, ?3, ?3)",
        rusqlite::params![task, format!("run-{n}"), created_at],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO crew_runs (task_id, lead_thread_id, member, fingerprint)
         VALUES (?1, ?2, 'lead-01', ?3)",
        rusqlite::params![task, thread, fingerprint],
    )
    .unwrap();
}

pub(super) fn assert_stale(error: CoreError) {
    match error {
        CoreError::Refused {
            status,
            code,
            message,
            detail,
        } => {
            assert_eq!(status, 409);
            assert_eq!(code, "stale");
            assert_eq!(message, "This lesson changed. Reload it and try again.");
            assert!(detail.is_null());
        }
        other => panic!("{other:?}"),
    }
}
