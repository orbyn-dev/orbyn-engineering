//! Proposal creation, validation, and start tests for escape checks.

use orbyn_contracts::{EscapeActor, EscapeCheckState, EscapeEventKind, EscapeGap, EscapeState};
use rusqlite::Connection;

use super::*;

#[test]
fn migration_52_follows_51_and_leaves_older_tables_alone() {
    let versions: Vec<i64> = migrations::MIGRATIONS.iter().map(|(v, _)| *v).collect();
    assert!(versions.windows(2).all(|w| w[1] == w[0] + 1));
    assert!(versions.contains(&52));

    let dir = TempDir::new();
    let path = dir.path().join("old.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys=ON; CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS.iter().filter(|(v, _)| *v <= 51) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1,'fixture')",
            [version],
        )
        .unwrap();
    }
    let task = seed(&conn, 1, "reverted", Some("feed01"), "alpha", 100);
    let before: (i64, i64) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM crew_escapes), (SELECT COUNT(*) FROM crew_escape_events)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    drop(conn);

    let store = Store::open(&path, "checks-upgrade").unwrap();
    let upgrade = store.upgrade().expect("an upgrade");
    assert_eq!(
        (upgrade.from, upgrade.to),
        (51, migrations::MIGRATIONS.last().unwrap().0)
    );
    let reader = store.reader();
    let after: (i64, i64, i64) = reader
        .query_row(
            "SELECT (SELECT COUNT(*) FROM crew_escapes), (SELECT COUNT(*) FROM crew_escape_events), (SELECT COUNT(*) FROM crew_escape_checks)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((after.0, after.1), before, "the escape log is untouched");
    assert_eq!(after.2, 0);
    drop(reader);
    assert_eq!(
        store.crew_escape_of_merge(&task).unwrap(),
        None,
        "the old release logged no escape, and the upgrade adds none"
    );
}

#[test]
fn a_proposal_is_one_row_one_audit_row_and_one_event_and_starts_nothing() {
    let (_dir, store, _task, id) = confirmed();
    let (escape, check) = store
        .propose_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, None),
            &proposal(),
            AT,
        )
        .unwrap();
    assert_eq!(escape.state, EscapeState::Confirmed);
    assert_eq!(
        (
            check.state,
            check.task_id.clone(),
            check.proof.clone(),
            check.attempts
        ),
        (EscapeCheckState::Proposed, None, None, 0)
    );
    assert_eq!(check.fix_commit, FIX);
    assert_eq!(audits(&store), ["crew.escape.check.propose"]);
    let events = store.crew_escape_events(&id, 10).unwrap();
    let last = events.last().unwrap();
    assert_eq!(last.kind, EscapeEventKind::CheckProposed);
    assert_eq!(last.decided_by, EscapeActor::Person);
    assert!(last.cause.starts_with("person:"), "{}", last.cause);
    assert_eq!(
        store
            .reader()
            .query_row(
                "SELECT COUNT(*) FROM crew_runs WHERE task_id = ?1",
                [TASK],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0,
        "a proposal writes no task"
    );

    // The same proposal again is the same row and writes nothing more.
    let again = store
        .propose_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
            &proposal(),
            AT + 5,
        )
        .unwrap();
    assert_eq!(again.1, check);
    assert_eq!(audits(&store).len(), 1);
    assert_eq!(kinds(&store, &id).len(), events.len());
}

#[test]
fn only_a_confirmed_escape_with_a_test_gap_can_have_a_proposal() {
    let (_dir, store) = open();
    let task = seed(&store.writer(), 1, "waiting", None, "alpha", 100);
    store.set_merge_reverted(&task, "feed01").unwrap();
    let id = escapes(&store)[0].id.clone();
    let before = audits(&store).len();
    let possible = store.propose_escape_check(
        PROJECT,
        &id,
        &seen(EscapeState::Possible, None),
        &proposal(),
        AT,
    );
    assert!(
        matches!(possible, Err(CoreError::Invalid(_))),
        "{possible:?}"
    );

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
            AT,
        )
        .unwrap();
    store
        .set_escape_gap(
            PROJECT,
            &id,
            &orbyn_contracts::EscapeSeen {
                state: EscapeState::Confirmed,
                gap: None,
            },
            EscapeGap::ToolingGap,
            AT,
        )
        .unwrap();
    let tooling = store.propose_escape_check(
        PROJECT,
        &id,
        &EscapeCheckSeen {
            state: EscapeState::Confirmed,
            gap: Some(EscapeGap::ToolingGap),
            check: None,
        },
        &proposal(),
        AT,
    );
    let Err(CoreError::Invalid(why)) = tooling else {
        panic!("a tooling gap has no proposal");
    };
    assert!(why.contains("tooling gap"), "{why}");
    assert!(store.crew_escape_check(&id).unwrap().is_none());
    assert_eq!(
        audits(&store).len(),
        before,
        "a refused proposal writes no check audit row"
    );
}

#[test]
fn a_stale_view_and_another_projects_escape_are_refused_and_write_nothing() {
    let (_dir, store, _task, id) = confirmed();
    let stale = store.propose_escape_check(
        PROJECT,
        &id,
        &seen(EscapeState::Possible, None),
        &proposal(),
        AT,
    );
    assert!(matches!(stale, Err(CoreError::Stale(_))), "{stale:?}");
    let other = store.propose_escape_check(
        "another-project",
        &id,
        &seen(EscapeState::Confirmed, None),
        &proposal(),
        AT,
    );
    assert!(matches!(other, Err(CoreError::NotFound(_))), "{other:?}");
    assert!(store.crew_escape_check(&id).unwrap().is_none());
    assert!(audits(&store).is_empty());

    proposed(&store, &id);
    // The check changed since the person looked: accepting a check seen as absent is stale.
    let accepted = store.accept_escape_check(
        PROJECT,
        &id,
        &seen(EscapeState::Confirmed, None),
        &proposal(),
        TASK,
        AT,
    );
    assert!(matches!(accepted, Err(CoreError::Stale(_))), "{accepted:?}");
    assert_eq!(audits(&store), ["crew.escape.check.propose"]);
    let elsewhere = store.accept_escape_check(
        "another-project",
        &id,
        &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
        &proposal(),
        TASK,
        AT,
    );
    assert!(
        matches!(elsewhere, Err(CoreError::NotFound(_))),
        "{elsewhere:?}"
    );
}

#[test]
fn accept_writes_the_audit_row_and_writing_with_the_task_and_a_repeat_changes_nothing() {
    let (_dir, store, _task, id) = confirmed();
    proposed(&store, &id);
    let (_, check, started) = store
        .accept_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
            &proposal(),
            TASK,
            AT + 1,
        )
        .unwrap();
    assert!(started);
    assert_eq!(
        (check.state, check.task_id.as_deref(), check.attempts),
        (EscapeCheckState::Writing, Some(TASK), 1)
    );
    assert_eq!(
        audits(&store),
        ["crew.escape.check.propose", "crew.escape.check.accept"]
    );
    let detail: String = store
        .reader()
        .query_row(
            "SELECT detail FROM audit_events WHERE action = 'crew.escape.check.accept'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(detail.contains(TASK), "{detail}");
    assert_eq!(
        store.crew_escape_check_for_task(TASK).unwrap().unwrap(),
        check
    );

    let (_, again, started) = store
        .accept_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, None),
            &proposal(),
            "sha256:other",
            AT + 9,
        )
        .unwrap();
    assert!(!started, "the same act twice starts nothing");
    assert_eq!(again, check);
    assert_eq!(audits(&store).len(), 2);
}

#[test]
fn a_start_that_failed_before_any_task_returns_the_check_to_a_proposal() {
    let (_dir, store, _task, id) = confirmed();
    writing(&store, &id);
    let back = store
        .unwind_escape_check_accept(PROJECT, &id, TASK, "No engine could take the task.", AT + 2)
        .unwrap();
    assert_eq!(
        (back.state, back.task_id, back.note.as_deref()),
        (
            EscapeCheckState::Proposed,
            None,
            Some("No engine could take the task.")
        )
    );
    assert_eq!(
        audits(&store).last().unwrap(),
        "crew.escape.check.start_failed"
    );
    // A task that is not the check's changes nothing.
    writing(&store, &id);
    let same = store
        .unwind_escape_check_accept(PROJECT, &id, "sha256:other", "x", AT + 3)
        .unwrap();
    assert_eq!(same.state, EscapeCheckState::Writing);
}
