//! Minimal pure-store fixtures for `orbyn-store` unit tests.

use orbyn_contracts::{AnswerKey, Brief, CrewObject};
use serde_json::{Value, json};

use crate::testing::TempDir;
use crate::{MergeEntry, MergeRecord, NewBackground, Store};

pub(crate) fn store(dir: &TempDir) -> Store {
    Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap()
}

pub(crate) fn object(text: &str) -> CrewObject {
    CrewObject::parse(&serde_json::from_str::<Value>(text).unwrap()).unwrap()
}

pub(crate) fn brief() -> Brief {
    match object(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/crew/protocol/schemas/examples/brief.valid.basic.json"
    ))) {
        CrewObject::Brief(brief) => brief,
        other => panic!("{other:?}"),
    }
}

pub(crate) fn key() -> AnswerKey {
    match object(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/crew/protocol/schemas/examples/answer-key.valid.basic.json"
    ))) {
        CrewObject::AnswerKey(key) => key,
        other => panic!("{other:?}"),
    }
}

pub(crate) fn refused_by_table(result: rusqlite::Result<usize>, what: &str) {
    match result {
        Err(rusqlite::Error::SqliteFailure(error, message)) => assert_eq!(
            error.code,
            rusqlite::ErrorCode::ConstraintViolation,
            "{what}: {message:?}"
        ),
        other => panic!("{what} was not refused by a table constraint: {other:?}"),
    }
}

pub(crate) fn new_crew<'a>(name: &'a str, settings: &'a Value) -> NewBackground<'a> {
    NewBackground {
        project_id: "project-1",
        name,
        template: "fix_failing_ci",
        trigger_kind: "ci_failure",
        trigger_settings: settings,
        budget_turns: 10,
        budget_minutes: 30,
        daily_runs: 4,
        daily_turns: 40,
        utc_offset_minutes: 600,
    }
}

/// A merge that reached `branch` in `repo`, with `text` in each free-text field.
pub(crate) fn merge_record(task: &str, repo: &str, branch: &str, text: &str) -> MergeRecord {
    MergeRecord {
        id: 0,
        task_id: task.to_owned(),
        crew_id: "crew-1".to_owned(),
        repo: repo.to_owned(),
        branch: branch.to_owned(),
        before_commit: "a".repeat(40),
        merge_commit: "b".repeat(40),
        candidate: "c".repeat(40),
        risk: "high".to_owned(),
        reasons: json!(["touches CI", text]),
        areas: vec!["src/app".to_owned()],
        engine: "claude".to_owned(),
        mode: "full".to_owned(),
        files: 3,
        lines: 30,
        proof: json!({ "cost": null, "task_checks": [], "note": text }),
        not_verified: json!([text]),
        merged_unix: crate::util::unix_now(),
        due_unix: None,
        review_state: "waiting".to_owned(),
        comment: None,
        watch: "unknown".to_owned(),
        reverted_commit: None,
        reverted_reason: None,
        needs_person: None,
    }
}

/// A queue entry waiting for a person, with `text` in each free-text field.
pub(crate) fn merge_entry(task: &str, repo: &str, text: &str) -> MergeEntry {
    MergeEntry {
        task_id: task.to_owned(),
        crew_id: "crew-1".to_owned(),
        repo: repo.to_owned(),
        branch: "main".to_owned(),
        candidate: "c".repeat(40),
        state: "waiting".to_owned(),
        risk: "high".to_owned(),
        reasons: json!([text]),
        areas: vec!["src".to_owned()],
        samples: vec![text.to_owned()],
        engine: "claude".to_owned(),
        files: 1,
        lines: 1,
        mode: "full".to_owned(),
        note: Some(text.to_owned()),
        released: false,
        queued_unix: 1,
    }
}
