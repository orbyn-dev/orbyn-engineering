//! Check proposal updates, ticks, task links, and event collision tests.

use orbyn_contracts::{EscapeCheckState, EscapeEventKind, EscapeGap, EscapeState};

use super::*;

#[test]
fn accept_is_refused_when_the_proposal_changed_or_the_escape_became_a_tooling_gap_and_clears_any_diff()
 {
    let (_dir, store, _task, id) = confirmed();
    proposed(&store, &id);
    let proposed_seen = seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed));
    for changed in [
        CheckProposal {
            path: "tests/other.txt",
            ..proposal()
        },
        CheckProposal {
            asserts: "Something else.",
            ..proposal()
        },
        CheckProposal {
            run: "git grep -q y",
            ..proposal()
        },
        CheckProposal {
            fix_commit: &"9".repeat(40),
            ..proposal()
        },
    ] {
        let refused =
            store.accept_escape_check(PROJECT, &id, &proposed_seen, &changed, TASK, AT + 1);
        assert!(matches!(refused, Err(CoreError::Stale(_))), "{refused:?}");
    }
    assert_eq!(
        store.crew_escape_check(&id).unwrap().unwrap().state,
        EscapeCheckState::Proposed
    );
    store
        .set_escape_gap(
            PROJECT,
            &id,
            &orbyn_contracts::EscapeSeen {
                state: EscapeState::Confirmed,
                gap: None,
            },
            EscapeGap::ToolingGap,
            AT + 2,
        )
        .unwrap();
    let tooling = store.accept_escape_check(
        PROJECT,
        &id,
        &EscapeCheckSeen {
            state: EscapeState::Confirmed,
            gap: Some(EscapeGap::ToolingGap),
            check: Some(EscapeCheckState::Proposed),
        },
        &proposal(),
        TASK,
        AT + 3,
    );
    assert!(matches!(tooling, Err(CoreError::Invalid(_))), "{tooling:?}");
    assert_eq!(
        store.crew_escape_check(&id).unwrap().unwrap().state,
        EscapeCheckState::Proposed
    );

    // A retry after a failure starts clean: no diff and no approval carry over.
    let (_dir, store, _task, id) = confirmed();
    writing(&store, &id);
    record_diff(&store, &id, COMMIT, HASH);
    store
        .approve_escape_check(PROJECT, &id, &writing_seen(), COMMIT, HASH, AT + 6)
        .unwrap();
    store
        .finish_escape_check(
            &id,
            TASK,
            &CheckFinish::Failed {
                note: "no".into(),
                proof: None,
            },
            AT + 7,
        )
        .unwrap();
    store
        .retry_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Failed)),
            AT + 8,
        )
        .unwrap();
    let check = store.crew_escape_check(&id).unwrap().unwrap();
    assert_eq!(
        (
            check.diff_commit,
            check.diff_hash,
            check.approved_commit,
            check.approved_hash,
            check.diff_paths.len()
        ),
        (None, None, None, None, 0)
    );
}

#[test]
fn the_tick_finds_writing_checks_with_no_task_and_withdrawn_checks_still_queued() {
    let (_dir, store, task, id) = confirmed();
    // `TASK` is no task of this store's: a writing check on it is one a crash left behind.
    writing(&store, &id);
    let stuck = store.crew_escape_checks_without_task().unwrap();
    assert_eq!(
        stuck
            .iter()
            .map(|c| c.escape_id.as_str())
            .collect::<Vec<_>>(),
        [id.as_str()]
    );
    store
        .withdraw_escape_check(PROJECT, &id, &writing_seen(), AT + 2)
        .unwrap();
    assert!(store.crew_escape_checks_without_task().unwrap().is_empty());
    assert!(
        store
            .crew_escape_checks_unproven_queued()
            .unwrap()
            .is_empty()
    );
    // A check on a real task, withdrawn while that task waits in the queue.
    let (_dir, store, _task, id2) = confirmed();
    let task2 = format!("sha256:{:064x}", 0xbb);
    store
        .reader()
        .execute(
            "INSERT INTO crew_tasks (id, crew_id, run_id, created_at, updated_at) VALUES (?1, 'crew-1', 'run-bb', 't', 't')",
            [&task2],
        )
        .unwrap();
    proposed(&store, &id2);
    store
        .accept_escape_check(
            PROJECT,
            &id2,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
            &proposal(),
            &task2,
            AT + 1,
        )
        .unwrap();
    assert!(store.crew_escape_checks_without_task().unwrap().is_empty());
    store
        .withdraw_escape_check(PROJECT, &id2, &writing_seen(), AT + 2)
        .unwrap();
    store
        .add_merge_entry(&crate::crew::test_fixtures::merge_entry(&task2, "/p", "x"))
        .unwrap();
    assert_eq!(
        store.crew_escape_checks_unproven_queued().unwrap(),
        [(id2.clone(), task2.clone())]
    );
    let _ = task;
}

#[test]
fn every_task_an_accept_created_is_recorded_for_good_and_found_through_its_escape() {
    let (_dir, store, _task, id) = confirmed();
    assert_eq!(
        store.crew_escape_check_task_status(TASK).unwrap(),
        (false, None)
    );
    writing(&store, &id);
    let (recorded, current) = store.crew_escape_check_task_status(TASK).unwrap();
    assert!(recorded);
    assert_eq!(current.unwrap().task_id.as_deref(), Some(TASK));
    // Fail, retry: the check forgets its task, the record does not.
    store
        .finish_escape_check(
            &id,
            TASK,
            &CheckFinish::Failed {
                note: "no".into(),
                proof: None,
            },
            AT + 3,
        )
        .unwrap();
    store
        .retry_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Failed)),
            AT + 4,
        )
        .unwrap();
    let (recorded, current) = store.crew_escape_check_task_status(TASK).unwrap();
    assert!(recorded);
    assert_eq!(current.unwrap().task_id, None);
    // Withdraw and propose again: the check row is replaced, the record stays.
    store
        .withdraw_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
            AT + 5,
        )
        .unwrap();
    store
        .propose_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Withdrawn)),
            &proposal(),
            AT + 6,
        )
        .unwrap();
    let (recorded, current) = store.crew_escape_check_task_status(TASK).unwrap();
    assert!(recorded);
    assert_eq!(current.unwrap().state, EscapeCheckState::Proposed);
    let count: i64 = store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM crew_escape_check_tasks WHERE task_id = ?1",
            [TASK],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn a_withdraw_is_refused_while_the_merge_lands_and_nothing_changes() {
    let (_dir, store, _task, id) = confirmed();
    let task2 = format!("sha256:{:064x}", 0xcc);
    store
        .reader()
        .execute(
            "INSERT INTO crew_tasks (id, crew_id, run_id, created_at, updated_at) VALUES (?1, 'crew-1', 'run-cc', 't', 't')",
            [&task2],
        )
        .unwrap();
    proposed(&store, &id);
    store
        .accept_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
            &proposal(),
            &task2,
            AT + 1,
        )
        .unwrap();
    store
        .add_merge_entry(&crate::crew::test_fixtures::merge_entry(&task2, "/p", "x"))
        .unwrap();
    store
        .set_merge_entry_state(&task2, &crate::OPEN_MERGE_STATES, "merging", None)
        .unwrap()
        .expect_moved();
    let audits_before = audits(&store).len();
    let refused = store.withdraw_escape_check(PROJECT, &id, &writing_seen(), AT + 2);
    assert!(
        matches!(refused, Err(CoreError::Invalid(ref why)) if why.contains("landing")),
        "{refused:?}"
    );
    assert_eq!(audits(&store).len(), audits_before);
    assert_eq!(
        store.crew_escape_check(&id).unwrap().unwrap().state,
        EscapeCheckState::Writing
    );
    store
        .set_merge_entry_state(&task2, &crate::OPEN_MERGE_STATES, "queued", None)
        .unwrap()
        .expect_moved();
    store
        .withdraw_escape_check(PROJECT, &id, &writing_seen(), AT + 3)
        .unwrap();
}

/// Every step of a check's life inside ONE clock second, even with the same task id each attempt (the worst a same-tick accept can
/// give): the unique `(escape, kind, cause)` of the trail never refuses a person's act, and the trail stays complete and in order.
#[test]
fn a_check_event_never_collides_when_the_whole_life_runs_inside_one_tick() {
    let (_dir, store, _task, id) = confirmed();
    let open = Some(EscapeCheckState::Proposed);
    let failed = || CheckFinish::Failed {
        proof: None,
        note: "no".into(),
    };
    let propose = || {
        store.propose_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, None),
            &proposal(),
            AT,
        )
    };
    // Propose, withdraw, propose again, accept, fail, retry, accept again, fail again, retry again: all at the same second.
    propose().unwrap();
    store
        .withdraw_escape_check(PROJECT, &id, &seen(EscapeState::Confirmed, open), AT)
        .unwrap();
    store
        .propose_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Withdrawn)),
            &proposal(),
            AT,
        )
        .unwrap();
    for attempt in 1..=2 {
        let (_, _, started) = store
            .accept_escape_check(
                PROJECT,
                &id,
                &seen(EscapeState::Confirmed, open),
                &proposal(),
                TASK,
                AT,
            )
            .unwrap();
        assert!(started, "attempt {attempt} starts one worker");
        assert!(store.finish_escape_check(&id, TASK, &failed(), AT).unwrap());
        store
            .retry_escape_check(
                PROJECT,
                &id,
                &seen(EscapeState::Confirmed, Some(EscapeCheckState::Failed)),
                AT,
            )
            .unwrap();
    }
    assert_eq!(store.crew_escape_check(&id).unwrap().unwrap().attempts, 2);
    use EscapeEventKind::*;
    assert_eq!(
        kinds(&store, &id),
        [
            Detected,
            Confirmed,
            CheckProposed,
            CheckWithdrawn,
            CheckProposed,
            CheckFailed,
            CheckProposed,
            CheckFailed,
            CheckProposed
        ]
    );
    let causes: std::collections::HashSet<String> = store
        .crew_escape_events(&id, 50)
        .unwrap()
        .into_iter()
        .map(|e| e.cause)
        .collect();
    assert_eq!(causes.len(), 9, "every event has its own cause: {causes:?}");
}

/// A double click on each route of a person's act is one change: the second answers with the check as it is, writes no audit row, no
/// event and no second attempt.
#[test]
fn a_double_click_on_each_act_changes_nothing_the_second_time() {
    let (_dir, store, _task, id) = confirmed();
    let proposed_seen = seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed));
    for _ in 0..2 {
        store
            .propose_escape_check(
                PROJECT,
                &id,
                &seen(EscapeState::Confirmed, None),
                &proposal(),
                AT,
            )
            .unwrap();
    }
    for _ in 0..2 {
        store
            .accept_escape_check(PROJECT, &id, &proposed_seen, &proposal(), TASK, AT)
            .unwrap();
    }
    assert_eq!(store.crew_escape_check(&id).unwrap().unwrap().attempts, 1);
    store
        .finish_escape_check(
            &id,
            TASK,
            &CheckFinish::Failed {
                proof: None,
                note: "no".into(),
            },
            AT,
        )
        .unwrap();
    for _ in 0..2 {
        store
            .retry_escape_check(
                PROJECT,
                &id,
                &seen(EscapeState::Confirmed, Some(EscapeCheckState::Failed)),
                AT,
            )
            .unwrap();
    }
    for _ in 0..2 {
        store
            .withdraw_escape_check(PROJECT, &id, &proposed_seen, AT)
            .unwrap();
    }
    use EscapeEventKind::*;
    assert_eq!(
        kinds(&store, &id),
        [
            Detected,
            Confirmed,
            CheckProposed,
            CheckFailed,
            CheckProposed,
            CheckWithdrawn
        ]
    );
    assert_eq!(
        audits(&store),
        [
            "crew.escape.check.propose",
            "crew.escape.check.accept",
            "crew.escape.check.retry",
            "crew.escape.check.withdraw"
        ]
    );
}

/// An event already on the trail for the same escape, kind and cause is "already recorded": the act still lands and nothing errors.
#[test]
fn an_event_that_is_already_recorded_is_not_an_error_to_the_person() {
    let (_dir, store, _task, id) = confirmed();
    writing(&store, &id);
    store
        .writer()
        .execute(
            "INSERT INTO crew_escape_events (escape_id, project_id, kind, decided_by, cause, at)
             VALUES (?1, ?2, 'check_failed', 'core', ?3, 1)",
            rusqlite::params![id, PROJECT, format!("core:{TASK}:1")],
        )
        .unwrap();
    let wrote = store
        .finish_escape_check(
            &id,
            TASK,
            &CheckFinish::Failed {
                proof: None,
                note: "no".into(),
            },
            AT + 2,
        )
        .unwrap();
    assert!(wrote);
    assert_eq!(
        store.crew_escape_check(&id).unwrap().unwrap().state,
        EscapeCheckState::Failed
    );
    assert_eq!(
        kinds(&store, &id)
            .iter()
            .filter(|k| **k == EscapeEventKind::CheckFailed)
            .count(),
        1
    );
}

/// Only a repeat of the same event is ignored: a row the table refuses for another reason (here a cause over 200 characters) is still
/// an error, and its act changes nothing.
#[test]
fn an_event_the_table_refuses_for_another_reason_is_still_an_error() {
    let (_dir, store, _task, id) = confirmed();
    let long = format!("sha256:{}", "a".repeat(250));
    proposed(&store, &id);
    store
        .accept_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
            &proposal(),
            &long,
            AT + 1,
        )
        .unwrap();
    let refused = store.finish_escape_check(
        &id,
        &long,
        &CheckFinish::Failed {
            proof: None,
            note: "no".into(),
        },
        AT + 2,
    );
    assert!(matches!(refused, Err(CoreError::Store(ref e)) if is_constraint(e)));
    assert_eq!(
        store.crew_escape_check(&id).unwrap().unwrap().state,
        EscapeCheckState::Writing,
        "the whole act rolled back"
    );
}
