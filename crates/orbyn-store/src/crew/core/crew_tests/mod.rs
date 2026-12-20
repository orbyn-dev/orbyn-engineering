//! Crew tables: verified objects in, the answer key kept apart, immutable rows, and the
//! migration that creates them.

use orbyn_contracts::{AnswerKey, Brief, CrewObject};
use serde_json::Value;

use crate::testing::TempDir;
pub(super) use crate::{
    CoreError, ForgeMerge, ForgePhase, ForgeResolution, NewProject, NewThread, Store, migrations,
    usable_pull_url,
};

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
mod automation_migration_replay_tests;
mod checkpoint_requests_tests;
mod comparison_tests;
mod counterexample_delete_tests;
mod counterexample_migration_tests;
mod counterexample_retention_tests;
mod counterexample_revision_tests;
mod counterexample_settlement_tests;
mod dispatch_intent_tests;
mod forge_tests;
mod lifecycle_tests;
mod objects_and_migrations_tests;
mod queue_tests;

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

pub(super) fn open() -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    (dir, store)
}

pub(super) fn refused_invalid(error: CoreError) -> String {
    match error {
        CoreError::Invalid(why) => why,
        other => panic!("expected Invalid, got {other:?}"),
    }
}

pub(super) fn refused_by_table(result: rusqlite::Result<usize>, what: &str) {
    match result {
        Err(rusqlite::Error::SqliteFailure(error, message)) => assert_eq!(
            error.code,
            rusqlite::ErrorCode::ConstraintViolation,
            "{what}: {message:?}"
        ),
        other => panic!("{what} was not refused by a table constraint: {other:?}"),
    }
}

/// A store write refused by a database constraint, through the store's own error variant.
pub(super) fn refused_by_constraint(error: CoreError, what: &str) {
    match error {
        CoreError::Store(rusqlite::Error::SqliteFailure(code, message)) => assert_eq!(
            code.code,
            rusqlite::ErrorCode::ConstraintViolation,
            "{what}: {message:?}"
        ),
        other => panic!("{what}: expected a constraint refusal, got {other:?}"),
    }
}

/// A write refused because the row it expects is not there: a stale revision is a store row miss.
pub(super) fn refused_stale_row(error: CoreError, what: &str) {
    match error {
        CoreError::Store(rusqlite::Error::QueryReturnedNoRows) => {}
        other => panic!("{what}: expected the absent row, got {other:?}"),
    }
}

pub(super) fn task(store: &Store) -> String {
    store
        .create_crew_task(&brief(), &key(), "run-01")
        .unwrap()
        .id
}

pub(super) fn columns(store: &Store, table: &str) -> Vec<String> {
    let conn = store.reader();
    let mut statement = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    let rows = statement
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap();
    rows.collect::<rusqlite::Result<Vec<_>>>().unwrap()
}
