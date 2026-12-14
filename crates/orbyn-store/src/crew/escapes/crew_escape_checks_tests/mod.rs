//! The created check at rest (migration 52): the migration follows 51 and leaves older tables alone, each person's act with its audit
//! row first, an idempotent repeat, the refused transitions, a stale view, isolation between projects, the core's own steps, and the
//! table checks. Nothing here starts a worker or runs git: the store never does.

use orbyn_contracts::{
    EscapeCheckProof, EscapeCheckSeen, EscapeCheckState, EscapeEventKind, EscapeState,
};

pub(super) use super::crew_escapes_tests::{PROJECT, escapes, open, seed};
use crate::testing::TempDir;
pub(super) use crate::{CheckFinish, CheckProposal, CoreError, EscapeDecision, Store, migrations};

mod approval_and_events;
mod proposals;
mod transitions;

pub(super) const AT: i64 = 7_000;
pub(super) const FIX: &str = "f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1";
pub(super) const TASK: &str =
    "sha256:00000000000000000000000000000000000000000000000000000000000000aa";
pub(super) const COMMIT: &str = "c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0";
pub(super) const HASH: &str = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";

pub(super) fn seen(escape: EscapeState, check: Option<EscapeCheckState>) -> EscapeCheckSeen {
    EscapeCheckSeen {
        state: escape,
        gap: None,
        check,
    }
}

pub(super) fn proposal() -> CheckProposal<'static> {
    CheckProposal {
        path: "tests/escape_check.txt",
        asserts: "The parser rejects an empty input.",
        run: "git grep --no-index -q x -- tests/escape_check.txt",
        fix_commit: FIX,
    }
}

/// A store with one reverted merge whose escape a person confirmed.
pub(super) fn confirmed() -> (TempDir, Store, String, String) {
    let (dir, store) = open();
    let task = seed(&store.writer(), 1, "waiting", None, "alpha", 100);
    store.set_merge_reverted(&task, "feed01").unwrap();
    let id = escapes(&store)[0].id.clone();
    store
        .decide_escape(
            PROJECT,
            &id,
            EscapeDecision::Confirm,
            &orbyn_contracts::EscapeSeen {
                state: EscapeState::Possible,
                gap: None,
            },
            None,
            AT - 1,
        )
        .unwrap();
    (dir, store, task, id)
}

pub(super) fn proposed(store: &Store, id: &str) {
    store
        .propose_escape_check(
            PROJECT,
            id,
            &seen(EscapeState::Confirmed, None),
            &proposal(),
            AT,
        )
        .unwrap();
}

pub(super) fn writing(store: &Store, id: &str) {
    proposed(store, id);
    store
        .accept_escape_check(
            PROJECT,
            id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
            &proposal(),
            TASK,
            AT + 1,
        )
        .unwrap();
}

pub(super) fn audits(store: &Store) -> Vec<String> {
    store
        .reader()
        .prepare(
            "SELECT action FROM audit_events WHERE action LIKE 'crew.escape.check.%' ORDER BY id",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

pub(super) fn kinds(store: &Store, id: &str) -> Vec<EscapeEventKind> {
    store
        .crew_escape_events(id, 50)
        .unwrap()
        .iter()
        .map(|e| e.kind)
        .collect()
}

pub(super) fn proof(fails: bool, passes: bool) -> EscapeCheckProof {
    EscapeCheckProof {
        escaped_commit: "e".repeat(40),
        fix_commit: FIX.into(),
        fails_on_escape: fails,
        passes_on_fix: passes,
    }
}

pub(super) fn is_constraint(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _) if e.code == rusqlite::ErrorCode::ConstraintViolation
    )
}

pub(super) fn writing_seen() -> EscapeCheckSeen {
    seen(EscapeState::Confirmed, Some(EscapeCheckState::Writing))
}

pub(super) fn record_diff(store: &Store, id: &str, commit: &str, hash: &str) -> bool {
    store
        .record_escape_check_diff(
            id,
            TASK,
            commit,
            hash,
            &["tests/escape_check.txt".to_owned()],
            AT + 5,
        )
        .unwrap()
}
