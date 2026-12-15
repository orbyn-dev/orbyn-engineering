//! Check outcomes, retries, withdrawals, constraints, and diff/approval binding tests.

use orbyn_contracts::{EscapeActor, EscapeCheckState, EscapeEventKind, EscapeState};

use super::*;

#[test]
fn the_core_records_a_proven_or_failed_end_once_and_only_for_its_own_task() {
    let (_dir, store, _task, id) = confirmed();
    writing(&store, &id);
    let wrong = store
        .finish_escape_check(
            &id,
            "sha256:other",
            &CheckFinish::Proven(proof(true, true)),
            AT + 2,
        )
        .unwrap();
    assert!(!wrong);
    assert_eq!(
        store.crew_escape_check(&id).unwrap().unwrap().state,
        EscapeCheckState::Writing
    );

    let wrote = store
        .finish_escape_check(&id, TASK, &CheckFinish::Proven(proof(true, true)), AT + 3)
        .unwrap();
    assert!(wrote);
    let check = store.crew_escape_check(&id).unwrap().unwrap();
    assert_eq!(check.state, EscapeCheckState::Proven);
    assert_eq!(check.proof, Some(proof(true, true)));
    let events = store.crew_escape_events(&id, 50).unwrap();
    let last = events.last().unwrap();
    assert_eq!(
        (last.kind, last.decided_by, last.cause.as_str()),
        (
            EscapeEventKind::CheckProven,
            EscapeActor::Core,
            format!("core:{TASK}:1").as_str()
        )
    );
    // Recorded once: a second end writes nothing.
    assert!(
        !store
            .finish_escape_check(
                &id,
                TASK,
                &CheckFinish::Failed {
                    proof: None,
                    note: "late".into()
                },
                AT + 4
            )
            .unwrap()
    );
    assert_eq!(
        kinds(&store, &id)
            .iter()
            .filter(|k| **k == EscapeEventKind::CheckFailed)
            .count(),
        0
    );
    // The merge of a proven check is recorded once.
    assert!(store.merge_escape_check(&id, TASK, AT + 5).unwrap());
    assert!(!store.merge_escape_check(&id, TASK, AT + 6).unwrap());
    assert_eq!(
        store.crew_escape_check(&id).unwrap().unwrap().state,
        EscapeCheckState::Merged
    );
    assert_eq!(
        kinds(&store, &id).last(),
        Some(&EscapeEventKind::CheckMerged)
    );
}

#[test]
fn a_failed_check_is_retried_to_a_proposal_that_only_accept_starts() {
    let (_dir, store, _task, id) = confirmed();
    writing(&store, &id);
    store
        .finish_escape_check(
            &id,
            TASK,
            &CheckFinish::Failed {
                proof: Some(proof(false, true)),
                note: "It passes on the escaped merge too, so it proves nothing.".into(),
            },
            AT + 2,
        )
        .unwrap();
    let failed = store.crew_escape_check(&id).unwrap().unwrap();
    assert_eq!(failed.state, EscapeCheckState::Failed);
    assert_eq!(failed.proof, Some(proof(false, true)));
    assert_eq!(
        kinds(&store, &id).last(),
        Some(&EscapeEventKind::CheckFailed)
    );

    let seen_failed = seen(EscapeState::Confirmed, Some(EscapeCheckState::Failed));
    // Accept is for a proposal only.
    let early = store.accept_escape_check(PROJECT, &id, &seen_failed, &proposal(), TASK, AT + 3);
    assert!(matches!(early, Err(CoreError::Invalid(_))), "{early:?}");

    let (_, retried) = store
        .retry_escape_check(PROJECT, &id, &seen_failed, AT + 4)
        .unwrap();
    assert_eq!(
        (retried.state, retried.task_id, retried.proof, retried.note),
        (EscapeCheckState::Proposed, None, None, None)
    );
    assert_eq!(audits(&store).last().unwrap(), "crew.escape.check.retry");
    let last = store.crew_escape_events(&id, 50).unwrap().pop().unwrap();
    assert_eq!(last.kind, EscapeEventKind::CheckProposed);
    assert!(last.cause.starts_with("retry:"), "{}", last.cause);
    // Retrying again changes nothing; retrying a check that has not failed is refused.
    let (_, same) = store
        .retry_escape_check(PROJECT, &id, &seen_failed, AT + 5)
        .unwrap();
    assert_eq!(same.state, EscapeCheckState::Proposed);
    assert_eq!(
        audits(&store)
            .iter()
            .filter(|a| a.ends_with("retry"))
            .count(),
        1
    );
    writing(&store, &id);
    let busy = store.retry_escape_check(
        PROJECT,
        &id,
        &seen(EscapeState::Confirmed, Some(EscapeCheckState::Writing)),
        AT + 6,
    );
    assert!(matches!(busy, Err(CoreError::Invalid(_))), "{busy:?}");
}

#[test]
fn withdraw_works_from_each_open_state_once_and_never_after_the_merge() {
    for state in ["proposed", "writing", "failed", "proven"] {
        let (_dir, store, _task, id) = confirmed();
        match state {
            "proposed" => proposed(&store, &id),
            "writing" => writing(&store, &id),
            "failed" => {
                writing(&store, &id);
                store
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
            }
            _ => {
                writing(&store, &id);
                store
                    .finish_escape_check(&id, TASK, &CheckFinish::Proven(proof(true, true)), AT + 2)
                    .unwrap();
            }
        }
        let now = store.crew_escape_check(&id).unwrap().unwrap().state;
        let (_, check, was) = store
            .withdraw_escape_check(
                PROJECT,
                &id,
                &seen(EscapeState::Confirmed, Some(now)),
                AT + 9,
            )
            .unwrap();
        assert_eq!(check.state, EscapeCheckState::Withdrawn, "{state}");
        assert_eq!(was, Some(now), "{state}");
        assert_eq!(
            kinds(&store, &id).last(),
            Some(&EscapeEventKind::CheckWithdrawn)
        );
        let (_, again, was) = store
            .withdraw_escape_check(
                PROJECT,
                &id,
                &seen(EscapeState::Confirmed, Some(EscapeCheckState::Withdrawn)),
                AT + 10,
            )
            .unwrap();
        assert_eq!((again.state, was), (EscapeCheckState::Withdrawn, None));
        // A late end of the worker cannot revive a withdrawn check.
        assert!(
            !store
                .finish_escape_check(&id, TASK, &CheckFinish::Proven(proof(true, true)), AT + 11)
                .unwrap()
        );
        assert_eq!(
            store.crew_escape_check(&id).unwrap().unwrap().state,
            EscapeCheckState::Withdrawn
        );
    }

    let (_dir, store, _task, id) = confirmed();
    writing(&store, &id);
    store
        .finish_escape_check(&id, TASK, &CheckFinish::Proven(proof(true, true)), AT + 2)
        .unwrap();
    store.merge_escape_check(&id, TASK, AT + 3).unwrap();
    let merged = store.withdraw_escape_check(
        PROJECT,
        &id,
        &seen(EscapeState::Confirmed, Some(EscapeCheckState::Merged)),
        AT + 4,
    );
    assert!(matches!(merged, Err(CoreError::Invalid(_))), "{merged:?}");
}

#[test]
fn a_withdrawn_check_may_be_proposed_again_and_a_live_one_may_not() {
    let (_dir, store, _task, id) = confirmed();
    proposed(&store, &id);
    let other = CheckProposal {
        path: "tests/other.txt",
        ..proposal()
    };
    let busy = store.propose_escape_check(
        PROJECT,
        &id,
        &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
        &other,
        AT + 1,
    );
    assert!(matches!(busy, Err(CoreError::Invalid(_))), "{busy:?}");
    store
        .withdraw_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
            AT + 2,
        )
        .unwrap();
    let (_, fresh) = store
        .propose_escape_check(
            PROJECT,
            &id,
            &seen(EscapeState::Confirmed, Some(EscapeCheckState::Withdrawn)),
            &other,
            AT + 3,
        )
        .unwrap();
    assert_eq!(
        (fresh.state, fresh.path.as_str(), fresh.attempts),
        (EscapeCheckState::Proposed, "tests/other.txt", 0)
    );
}

#[test]
fn the_table_refuses_a_writing_check_with_no_task_and_an_unknown_state_and_follows_its_escape() {
    let (_dir, store, _task, id) = confirmed();
    proposed(&store, &id);
    let writer = store.writer();
    for (col, val) in [
        ("state", "'writing'"),
        ("state", "'running'"),
        ("fix_commit", "'abc'"),
        ("proof", "'not json'"),
    ] {
        let sql = format!("UPDATE crew_escape_checks SET {col} = {val} WHERE escape_id = ?1");
        assert!(
            is_constraint(&writer.execute(&sql, [&id]).unwrap_err()),
            "{col}={val}"
        );
    }
    drop(writer);

    // Damaged rows fail the read, never a guess.
    store
        .writer()
        .execute_batch("UPDATE crew_escape_checks SET proof = '{\"x\":1}'")
        .unwrap();
    assert!(matches!(
        store.crew_escape_check(&id),
        Err(CoreError::Unreadable(_))
    ));
}

#[test]
fn a_diff_is_recorded_for_the_writing_check_of_that_task_only_and_a_new_one_clears_the_approval() {
    let (_dir, store, _task, id) = confirmed();
    proposed(&store, &id);
    // A proposal has no diff.
    assert!(!record_diff(&store, &id, COMMIT, HASH));
    writing(&store, &id);
    assert!(
        !store
            .record_escape_check_diff(&id, "sha256:other", COMMIT, HASH, &[], AT + 5)
            .unwrap(),
        "another task's diff is not recorded"
    );
    assert!(record_diff(&store, &id, COMMIT, HASH));
    assert!(
        !record_diff(&store, &id, COMMIT, HASH),
        "the same change twice changes nothing"
    );
    let check = store.crew_escape_check(&id).unwrap().unwrap();
    assert_eq!(
        (
            check.diff_commit.as_deref(),
            check.diff_hash.as_deref(),
            check.diff_paths.as_slice()
        ),
        (
            Some(COMMIT),
            Some(HASH),
            &["tests/escape_check.txt".to_owned()][..]
        )
    );
    store
        .approve_escape_check(PROJECT, &id, &writing_seen(), COMMIT, HASH, AT + 6)
        .unwrap();
    assert!(
        store
            .crew_escape_check(&id)
            .unwrap()
            .unwrap()
            .approved_commit
            .is_some()
    );
    // A different change drops the approval of the earlier one.
    assert!(record_diff(&store, &id, &"d".repeat(40), HASH));
    let check = store.crew_escape_check(&id).unwrap().unwrap();
    assert_eq!((check.approved_commit, check.approved_hash), (None, None));
}

#[test]
fn an_approval_binds_the_exact_commit_and_hash_with_the_audit_row_first_and_a_repeat_changes_nothing()
 {
    let (_dir, store, _task, id) = confirmed();
    writing(&store, &id);
    // Nothing waits yet.
    let none = store.approve_escape_check(PROJECT, &id, &writing_seen(), COMMIT, HASH, AT + 6);
    assert!(matches!(none, Err(CoreError::Invalid(_))), "{none:?}");
    record_diff(&store, &id, COMMIT, HASH);
    let audits_before = audits(&store).len();
    for (commit, hash) in [(&"a".repeat(40)[..], HASH), (COMMIT, &"b".repeat(64)[..])] {
        let wrong = store.approve_escape_check(PROJECT, &id, &writing_seen(), commit, hash, AT + 6);
        assert!(matches!(wrong, Err(CoreError::Stale(_))), "{wrong:?}");
    }
    let old_view = store.approve_escape_check(
        PROJECT,
        &id,
        &seen(EscapeState::Confirmed, Some(EscapeCheckState::Proposed)),
        COMMIT,
        HASH,
        AT + 6,
    );
    assert!(matches!(old_view, Err(CoreError::Stale(_))), "{old_view:?}");
    let elsewhere = store.approve_escape_check(
        "another-project",
        &id,
        &writing_seen(),
        COMMIT,
        HASH,
        AT + 6,
    );
    assert!(
        matches!(elsewhere, Err(CoreError::NotFound(_))),
        "{elsewhere:?}"
    );
    assert_eq!(
        audits(&store).len(),
        audits_before,
        "a refused approval writes nothing"
    );

    let (_, check, written) = store
        .approve_escape_check(PROJECT, &id, &writing_seen(), COMMIT, HASH, AT + 6)
        .unwrap();
    assert!(written);
    assert_eq!(
        (
            check.approved_commit.as_deref(),
            check.approved_hash.as_deref()
        ),
        (Some(COMMIT), Some(HASH))
    );
    assert_eq!(audits(&store).last().unwrap(), "crew.escape.check.approve");
    let detail: String = store
        .reader()
        .query_row(
            "SELECT detail FROM audit_events WHERE action = 'crew.escape.check.approve'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(detail.contains(COMMIT) && detail.contains(HASH), "{detail}");
    let (_, again, written) = store
        .approve_escape_check(PROJECT, &id, &writing_seen(), COMMIT, HASH, AT + 9)
        .unwrap();
    assert!(!written);
    assert_eq!(again, check);
    assert_eq!(audits(&store).len(), audits_before + 1);
    // A withdrawn check cannot be approved.
    store
        .withdraw_escape_check(PROJECT, &id, &writing_seen(), AT + 10)
        .unwrap();
    let late = store.approve_escape_check(
        PROJECT,
        &id,
        &seen(EscapeState::Confirmed, Some(EscapeCheckState::Withdrawn)),
        "e".repeat(40).as_str(),
        HASH,
        AT + 11,
    );
    assert!(matches!(late, Err(CoreError::Invalid(_))), "{late:?}");
}
