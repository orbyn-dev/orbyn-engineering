use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{
    ActionKind, AgUiEvent, ApprovalState, PolicyDecision, PolicyEffect, RunState,
};
use serde_json::json;

use super::*;
use crate::error::CoreError;
use crate::testing::TempDir;
use rusqlite::ErrorCode::ConstraintViolation;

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
        .add_project(crate::store::NewProject {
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

fn pending(store: &Store, run: &str) -> orbyn_contracts::Approval {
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

fn delta() -> AgUiEvent {
    AgUiEvent::TextMessageContent {
        message_id: "m".into(),
        delta: "x".into(),
    }
}

#[test]
fn stored_and_new_thread_ids_keep_the_ulid_format() {
    // A lowercase ULID in the format written by previous releases.
    let previous_id = "01arz3ndektsv4rrffq69g5fav";
    let f = fixture();
    let project = f.store.thread(&f.thread).unwrap().project_id;
    let stored = f
        .store
        .create_registered_thread(
            previous_id,
            NewThread {
                project_id: project,
                title: "previous".into(),
                engine: "fake".into(),
                model: None,
                cwd: "/repo".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            },
            None,
        )
        .unwrap();
    assert_eq!(stored.id, previous_id);

    let new_id = f.thread.clone();
    assert_eq!(new_id.len(), 26);
    assert!(
        new_id
            .bytes()
            .all(|byte| b"0123456789abcdefghjkmnpqrstvwxyz".contains(&byte))
    );
    assert_eq!(
        new_id
            .parse::<ulid::Ulid>()
            .unwrap()
            .to_string()
            .to_lowercase(),
        new_id
    );

    drop(f.store);
    let reopened = Store::open(&f.path, "epoch-b").unwrap();
    assert_eq!(reopened.thread(previous_id).unwrap().id, previous_id);
    assert_eq!(reopened.thread(&new_id).unwrap().id, new_id);
}

#[test]
fn second_admission_loses_while_a_run_is_active() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    assert!(matches!(
        admit(&f.store, &f.thread),
        Err(CoreError::ThreadBusy)
    ));
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    assert!(admit(&f.store, &f.thread).is_ok());
}

#[test]
fn racing_admissions_produce_exactly_one_run() {
    let f = fixture();
    let store = Arc::new(f.store);
    let wins = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let store = store.clone();
                let thread = f.thread.clone();
                scope.spawn(move || admit(&store, &thread).is_ok())
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .filter(|won| *won)
            .count()
    });
    assert_eq!(wins, 1);
}

#[test]
fn untrusted_folder_is_refused_at_admission() {
    let f = fixture();
    let project = f
        .store
        .add_project(crate::store::NewProject {
            path: "/other",
            name: "other",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = thread_in(&f.store, &project.id);
    assert!(matches!(
        admit(&f.store, &thread),
        Err(CoreError::FolderUntrusted)
    ));
    assert_eq!(f.store.latest_seq(&thread).unwrap(), 0);
}

#[test]
fn late_event_after_terminal_state_is_rejected_and_not_logged() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    let before = f.store.latest_seq(&f.thread).unwrap();
    assert!(matches!(
        f.store.append_run_event(&run, &delta()),
        Err(CoreError::RunClosed)
    ));
    assert_eq!(f.store.latest_seq(&f.thread).unwrap(), before);
    assert_eq!(f.store.run(&run).unwrap().state, RunState::Completed);
}

#[test]
fn terminal_state_never_changes_even_by_direct_sql() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    f.store
        .finish_run(&run, RunState::Failed, Some("no"))
        .unwrap();
    assert!(matches!(
        f.store.finish_run(&run, RunState::Completed, None),
        Err(CoreError::RunClosed)
    ));
    let res = f
        .store
        .writer()
        .execute("UPDATE runs SET state = 'running' WHERE id = ?1", [&run]);
    assert!(res.unwrap_err().sqlite_error_code() == Some(ConstraintViolation));
}

#[test]
fn interrupted_is_reserved_for_recovery() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    assert!(matches!(
        f.store.finish_run(&run, RunState::Interrupted, None),
        Err(CoreError::InvalidTransition { .. })
    ));
}

#[test]
fn stale_owner_cannot_write_run_or_decide() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    let stale = Store::open(&f.path, "epoch-b").unwrap();
    assert!(matches!(
        stale.append_run_event(&run, &delta()),
        Err(CoreError::StaleOwner)
    ));
    assert!(matches!(
        stale.finish_run(&run, RunState::Completed, None),
        Err(CoreError::StaleOwner)
    ));
    assert!(matches!(
        stale.decide_approval(&approval.id, true, false, "x"),
        Err(CoreError::StaleOwner)
    ));
    assert!(matches!(
        stale.set_engine_session(&run, "s"),
        Err(CoreError::StaleOwner)
    ));
}

#[test]
fn recovery_interrupts_dead_owners_runs_and_expires_their_approvals() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    let successor = Store::open(&f.path, "epoch-b").unwrap();
    let recovery = successor.recover().unwrap();
    assert_eq!(
        recovery,
        Recovery {
            interrupted_runs: 1,
            expired_approvals: 1,
            interrupted_threads: vec![f.thread.clone()],
            ..Recovery::default()
        }
    );
    assert_eq!(successor.run(&run).unwrap().state, RunState::Interrupted);
    assert_eq!(
        successor.approval(&approval.id).unwrap().state,
        ApprovalState::Expired
    );
    // The dead owner, if it were somehow alive, is shut out too.
    assert!(matches!(
        f.store.append_run_event(&run, &delta()),
        Err(CoreError::RunClosed)
    ));
    // Recovery is idempotent and the thread is usable again.
    assert_eq!(successor.recover().unwrap(), Recovery::default());
    assert!(admit(&successor, &f.thread).is_ok());
}

#[test]
fn accepted_stop_wins_terminal_commit_keeps_handoff_and_holds_queue() {
    for outcome in [RunState::Completed, RunState::Failed] {
        let f = fixture();
        f.store
            .set_handoff(&f.thread, "keep after cancellation")
            .unwrap();
        let run = running(&f.store, &f.thread);
        let queued = f
            .store
            .enqueue(&f.thread, "held after stop", &[], &Default::default())
            .unwrap();
        f.store.request_stop(&run).unwrap();
        let (closed, _) = f
            .store
            .finish_run_with_sign_in(
                &run,
                outcome,
                Some("late startup failure"),
                Some(&json!({ "command": "fixture-login" })),
            )
            .unwrap();
        assert_eq!(closed.state, RunState::Cancelled);
        assert!(closed.error.is_none());
        assert!(f.store.queued(&queued.id).unwrap().held);
        assert_eq!(
            f.store.pending_handoff(&f.thread).unwrap().as_deref(),
            Some("keep after cancellation")
        );
        let events = f.store.events_after(&f.thread, 0, 100).unwrap();
        assert!(
            matches!(&events.last().unwrap().event, AgUiEvent::RunFinished { outcome: Some(value), .. } if value["type"] == "cancelled")
        );
        assert!(!events.iter().any(|event| matches!(&event.event, AgUiEvent::Custom { name, .. } if name == "engine.sign_in_required")));
        assert!(matches!(
            f.store.finish_run(&run, RunState::Failed, Some("later")),
            Err(CoreError::RunClosed)
        ));
    }
}

#[test]
fn failed_result_and_sign_in_guidance_commit_together() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let (closed, _) = f
        .store
        .finish_run_with_sign_in(
            &run,
            RunState::Failed,
            Some("not signed in"),
            Some(&json!({ "command": "fixture-login" })),
        )
        .unwrap();
    assert_eq!(closed.state, RunState::Failed);
    let events = f.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(
        matches!(&events[events.len()-2].event, AgUiEvent::Custom { name, value } if name == "engine.sign_in_required" && value["command"] == "fixture-login")
    );
    assert!(matches!(
        &events.last().unwrap().event,
        AgUiEvent::RunError { .. }
    ));
}

#[test]
fn stop_cannot_mark_a_terminal_or_foreign_owner_run() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let stale = Store::open(&f.path, "epoch-b").unwrap();
    assert!(matches!(
        stale.request_stop(&run),
        Err(CoreError::StaleOwner)
    ));
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    assert!(matches!(
        f.store.request_stop(&run),
        Err(CoreError::RunClosed)
    ));
    let stopped: bool = f
        .store
        .reader()
        .query_row(
            "SELECT stop_requested FROM runs WHERE id = ?1",
            [&run],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!stopped);
    assert_eq!(f.store.run(&run).unwrap().state, RunState::Completed);
}

#[test]
fn committed_completion_clears_only_its_own_engine_handoff() {
    let f = fixture();
    f.store.set_handoff(&f.thread, "completed context").unwrap();
    let run = running(&f.store, &f.thread);
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    assert!(f.store.pending_handoff(&f.thread).unwrap().is_none());
    f.store
        .set_handoff(&f.thread, "other engine context")
        .unwrap();
    let run = running(&f.store, &f.thread);
    f.store
        .writer()
        .execute(
            "UPDATE threads SET engine = 'other-engine' WHERE id = ?1",
            [&f.thread],
        )
        .unwrap();
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    assert_eq!(
        f.store.pending_handoff(&f.thread).unwrap().as_deref(),
        Some("other engine context")
    );
}

#[test]
fn an_accepted_stop_fences_late_session_recovery_mutation() {
    let f = fixture();
    f.store
        .set_handoff(&f.thread, "keep original context")
        .unwrap();
    let run = running(&f.store, &f.thread);
    f.store
        .set_engine_session(&run, "keep original provider session")
        .unwrap();
    f.store.request_stop(&run).unwrap();
    assert!(matches!(
        f.store.set_run_handoff(&run, "late SessionLost recovery"),
        Err(CoreError::RunClosed)
    ));
    assert_eq!(
        f.store.engine_session(&f.thread).unwrap().as_deref(),
        Some("keep original provider session")
    );
    assert_eq!(
        f.store.pending_handoff(&f.thread).unwrap().as_deref(),
        Some("keep original context")
    );
    let (closed, _) = f
        .store
        .finish_run(&run, RunState::Failed, Some("late SessionLost"))
        .unwrap();
    assert_eq!(closed.state, RunState::Cancelled);
}

#[test]
fn rejected_steer_holds_stopped_source_but_preserves_normal_enqueue_policy() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let ordinary = f
        .store
        .requeue_failed_steer(&run, &f.thread, "steer-1", "active rejected steer")
        .unwrap();
    assert!(!ordinary.held);
    // The refusal names the message it moved, so a timeline can mark that one.
    let failed = f
        .store
        .events_after(&f.thread, 0, 100)
        .unwrap()
        .into_iter()
        .find_map(|event| match event.event {
            AgUiEvent::Custom { name, value } if name == "steer.failed" => Some(value),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        failed,
        json!({ "message_id": "steer-1", "prompt": "active rejected steer" })
    );
    f.store.remove_queued(&ordinary.id).unwrap();
    f.store.request_stop(&run).unwrap();
    let stopped = f
        .store
        .requeue_failed_steer(&run, &f.thread, "steer-2", "stopped rejected steer")
        .unwrap();
    assert!(stopped.held);
    let owner: Option<String> = f
        .store
        .reader()
        .query_row(
            "SELECT preparation_run_id FROM queued_messages WHERE id = ?1",
            [&stopped.id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(owner.is_none());
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    let late = f
        .store
        .requeue_failed_steer(&run, &f.thread, "steer-3", "late rejected steer")
        .unwrap();
    assert!(late.held);
    f.store.remove_queued(&stopped.id).unwrap();
    f.store.remove_queued(&late.id).unwrap();
    let user = f
        .store
        .enqueue(
            &f.thread,
            "new explicit user message",
            &[],
            &Default::default(),
        )
        .unwrap();
    assert!(
        !user.held,
        "a later user message keeps its existing admission policy"
    );
}

#[test]
fn rejected_steer_rejects_foreign_epoch_or_thread_without_a_note() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let before = f.store.latest_seq(&f.thread).unwrap();
    let stale = Store::open(&f.path, "epoch-b").unwrap();
    assert!(matches!(
        stale.requeue_failed_steer(&run, &f.thread, "steer-4", "stale"),
        Err(CoreError::StaleOwner)
    ));
    assert!(matches!(
        f.store
            .requeue_failed_steer(&run, "other-thread", "steer-5", "wrong target"),
        Err(CoreError::StaleOwner)
    ));
    assert_eq!(f.store.latest_seq(&f.thread).unwrap(), before);
    assert!(f.store.list_queue(&f.thread).unwrap().is_empty());
}

#[test]
fn rejected_steer_note_failure_rolls_back_its_queue_insertion() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let before = f.store.latest_seq(&f.thread).unwrap();
    f.store.writer().execute_batch("CREATE TRIGGER fixture_reject_event BEFORE INSERT ON thread_events BEGIN SELECT RAISE(ABORT, 'fixture note failure'); END;").unwrap();
    assert!(matches!(
        f.store.requeue_failed_steer(&run, &f.thread, "steer-6", "all or nothing"),
        Err(CoreError::Store(e)) if e.sqlite_error_code() == Some(ConstraintViolation)
    ));
    assert!(f.store.list_queue(&f.thread).unwrap().is_empty());
    assert_eq!(f.store.latest_seq(&f.thread).unwrap(), before);
}

#[test]
fn a_stop_saved_before_a_crash_ends_cancelled_rather_than_interrupted() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    f.store.request_stop(&run).unwrap();
    let successor = Store::open(&f.path, "epoch-b").unwrap();
    let recovery = successor.recover().unwrap();
    assert_eq!(recovery.stopped_runs, 1);
    assert_eq!(recovery.interrupted_runs, 0);
    assert_eq!(successor.run(&run).unwrap().state, RunState::Cancelled);
}

#[test]
fn a_tool_left_open_by_a_crash_is_closed_with_a_note() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    for (id, close) in [("open", false), ("done", true)] {
        let start = AgUiEvent::ToolCallStart {
            tool_call_id: id.into(),
            tool_call_name: "x".into(),
        };
        f.store.append_run_event(&run, &start).unwrap();
        if close {
            let end = AgUiEvent::ToolCallEnd {
                tool_call_id: id.into(),
            };
            f.store.append_run_event(&run, &end).unwrap();
            let result = AgUiEvent::ToolCallResult {
                message_id: format!("res-{id}"),
                tool_call_id: id.into(),
                content: "completed".into(),
                role: Some("tool".into()),
            };
            f.store.append_run_event(&run, &result).unwrap();
        }
    }
    let successor = Store::open(&f.path, "epoch-b").unwrap();
    successor.recover().unwrap();
    let notes: Vec<String> = successor
        .events_after(&f.thread, 0, 1000)
        .unwrap()
        .into_iter()
        .filter_map(|event| match event.event {
            AgUiEvent::ToolCallResult {
                tool_call_id,
                content,
                ..
            } => Some(format!("{tool_call_id}: {content}")),
            _ => None,
        })
        .collect();
    assert_eq!(
        notes,
        ["done: completed", "open: Interrupted before a result."]
    );
}

#[test]
fn a_message_that_never_reached_an_engine_returns_held_to_the_queue() {
    let f = fixture();
    let run = f
        .store
        .admit_run(Admission {
            thread_id: &f.thread,
            prompt: "typed by hand",
            actor: "t",
        })
        .unwrap();
    let successor = Store::open(&f.path, "epoch-b").unwrap();
    let recovery = successor.recover().unwrap();
    assert_eq!(recovery.returned_messages, 1);
    assert_eq!(successor.run(&run.id).unwrap().state, RunState::Interrupted);
    let queue = successor.list_queue(&f.thread).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].prompt, "typed by hand");
    assert!(queue[0].held, "nothing is sent again without a person");
    assert_eq!(successor.recover().unwrap(), Recovery::default());
}

#[test]
fn a_running_message_is_not_sent_twice() {
    let f = fixture();
    running(&f.store, &f.thread);
    let successor = Store::open(&f.path, "epoch-b").unwrap();
    assert_eq!(successor.recover().unwrap().returned_messages, 0);
    assert!(successor.list_queue(&f.thread).unwrap().is_empty());
}

#[test]
fn recovery_leaves_the_current_owners_runs_alone() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    assert_eq!(f.store.recover().unwrap(), Recovery::default());
    assert_eq!(f.store.run(&run).unwrap().state, RunState::Running);
}

#[test]
fn first_decision_wins_and_duplicate_reports_it() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    assert_eq!(f.store.run(&run).unwrap().state, RunState::AwaitingApproval);
    let first = f
        .store
        .decide_approval(&approval.id, true, false, "a")
        .unwrap();
    assert_eq!(first.state, ApprovalState::Allowed);
    assert_eq!(f.store.run(&run).unwrap().state, RunState::Running);
    match f.store.decide_approval(&approval.id, false, false, "b") {
        Err(CoreError::AlreadyDecided(existing)) => {
            assert_eq!(existing.state, ApprovalState::Allowed);
            assert_eq!(existing.decided_by.as_deref(), Some("a"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn racing_decisions_have_one_winner() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    let store = Arc::new(f.store);
    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|index| {
                let store = store.clone();
                let id = approval.id.clone();
                scope.spawn(move || store.decide_approval(&id, index % 2 == 0, false, "racer"))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Err(CoreError::AlreadyDecided(_))))
            .count(),
        7
    );
}

#[test]
fn timeout_cannot_overturn_a_decision() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    f.store
        .decide_approval(&approval.id, true, false, "a")
        .unwrap();
    let standing = f.store.expire_approval(&approval.id, "timeout").unwrap();
    assert_eq!(standing.state, ApprovalState::Allowed);
}

#[test]
fn finishing_expires_pending_approvals_and_blocks_new_ones() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    let (_, expired) = f.store.finish_run(&run, RunState::Cancelled, None).unwrap();
    assert_eq!(expired.len(), 1);
    assert!(matches!(
        f.store.decide_approval(&approval.id, true, false, "late"),
        Err(CoreError::AlreadyDecided(_))
    ));
    let late = f.store.create_approval(NewApproval {
        id: new_id(),
        run_id: run.clone(),
        engine: "fake".into(),
        kind: ActionKind::Command,
        target: "x".into(),
        summary: "x".into(),
        detail: json!({}),
        decision: PolicyDecision {
            effect: PolicyEffect::Ask,
            rule_id: None,
            source: "default".into(),
            reason: String::new(),
        },
        via: None,
    });
    assert!(matches!(late, Err(CoreError::RunClosed)));
}

#[test]
fn remember_stores_an_exact_rule_never_a_wildcard() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    f.store
        .decide_approval(&approval.id, true, true, "a")
        .unwrap();
    let rules = f.store.list_rules().unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].effect, PolicyEffect::Allow);
    assert_eq!(rules[0].pattern, "=ls *");
    assert_eq!(rules[0].engine.as_deref(), Some("fake"));
}

#[test]
fn denied_decision_does_not_remember() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let approval = pending(&f.store, &run);
    f.store
        .decide_approval(&approval.id, false, true, "a")
        .unwrap();
    assert!(f.store.list_rules().unwrap().is_empty());
}

#[test]
fn audit_is_append_only_at_the_database() {
    let f = fixture();
    assert!(!f.store.list_audit(None, 10).unwrap().is_empty());
    let conn = f.store.writer();
    let update = conn.execute("UPDATE audit_events SET actor = 'x'", []);
    assert!(update.unwrap_err().to_string().contains("append-only"));
    let delete = conn.execute("DELETE FROM audit_events", []);
    assert!(delete.unwrap_err().to_string().contains("append-only"));
}

#[test]
fn newer_database_is_refused_unchanged() {
    let f = fixture();
    f.store
        .writer()
        .execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (9999, 'x')",
            [],
        )
        .unwrap();
    assert!(matches!(
        Store::open(&f.path, "epoch-b").err(),
        Some(CoreError::DatabaseTooNew { found: 9999, .. })
    ));
}

#[test]
fn migration_versions_run_from_one_with_no_gap_through_the_account_owner() {
    let versions: Vec<i64> = migrations::MIGRATIONS
        .iter()
        .map(|(version, _)| *version)
        .collect();
    assert!(
        versions.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "a gap or a repeat"
    );
    assert_eq!(versions.first(), Some(&1));
    // 33 and 34 are the Crew's; 35 adds the account's owning column.
    for version in [33, 34, 35] {
        assert!(
            versions.contains(&version),
            "migration {version} is missing"
        );
    }
    // A database from before the owner column, with a sync zone already in it, upgraded through the store's own path:
    // the zone has no owner until one is claimed, so migration 35 must not invent one by defaulting the column.
    let dir = TempDir::new();
    let path = dir.path().join("before-the-owner.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version <= 34)
    {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO account_sync (zone, capture, device) VALUES ('zone-1', 1, 'device-1')",
        [],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&path, "epoch-b").unwrap();
    assert_eq!(
        store.account_owner("zone-1").unwrap(),
        None,
        "a zone from before the owner column has no owner, not a defaulted one"
    );
    store.account_claim("zone-1", "account-1").unwrap();
    assert_eq!(
        store.account_owner("zone-1").unwrap().as_deref(),
        Some("account-1"),
        "the column migration 35 adds holds the owner once one is claimed"
    );
}

#[test]
fn migrations_apply_once() {
    let f = fixture();
    drop(Store::open(&f.path, "epoch-b").unwrap());
    let count: i64 = f
        .store
        .reader()
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(count, migrations::MIGRATIONS.len() as i64);
}

#[test]
fn fresh_database_reports_storage_and_preserves_writes_after_reopen() {
    let f = fixture();
    let (bytes, reclaimable) = f.store.database_storage().unwrap();
    assert!(bytes > 0);
    assert!(reclaimable <= bytes);
    f.store.set_setting("storage-test", "persisted").unwrap();
    drop(f.store);

    let reopened = Store::open(&f.path, "epoch-b").unwrap();
    assert_eq!(
        reopened.setting("storage-test").unwrap().as_deref(),
        Some("persisted")
    );
}

#[test]
fn events_are_gapless_per_thread_and_survive_reopen() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    f.store.append_run_event(&run, &delta()).unwrap();
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    let reopened = Store::open(&f.path, "epoch-b").unwrap();
    let events = reopened.events_after(&f.thread, 0, 100).unwrap();
    let seqs: Vec<i64> = events.iter().map(|event| event.seq).collect();
    assert_eq!(seqs, (1..=seqs.len() as i64).collect::<Vec<_>>());
    assert!(matches!(events[0].event, AgUiEvent::RunStarted { .. }));
    assert!(matches!(
        events.last().unwrap().event,
        AgUiEvent::RunFinished { .. }
    ));
}

#[test]
fn hub_wakes_only_after_commit() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    let receiver = f.store.hub().subscribe(&f.thread);
    assert!(!receiver.has_changed().unwrap());
    // A rejected write commits nothing, so nothing wakes.
    let _ = f.store.append_run_event("missing", &delta());
    assert!(!receiver.has_changed().unwrap());
    let event = f.store.append_run_event(&run, &delta()).unwrap();
    assert!(receiver.has_changed().unwrap());
    assert_eq!(*receiver.borrow(), event.seq);
}

#[test]
fn deleting_an_active_thread_is_refused_and_audit_survives_deletion() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    assert!(matches!(
        f.store.delete_thread(&f.thread, "a"),
        Err(CoreError::ThreadBusy)
    ));
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    f.store.delete_thread(&f.thread, "a").unwrap();
    assert!(!f.store.list_audit(Some(&f.thread), 50).unwrap().is_empty());
}

#[test]
fn migration_105_adds_runs_usage_and_keeps_terminal_usage_immutable() {
    let dir = TempDir::new();
    let path = dir.path().join("before-105.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version < 105)
    {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO projects (id, name, path, trusted, is_git, created_at) VALUES ('p1', 'p', '/p', 1, 1, 'now')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at) VALUES ('t1', 'p1', 't', 'claude', '/p', 'now', 'now')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at) VALUES ('r1', 't1', 'claude', 'completed', 'e', 'now', 'now')",
        [],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path, "epoch-b").unwrap();
    let err = store
        .writer()
        .execute("UPDATE runs SET usage = '{}' WHERE id = 'r1'", [])
        .unwrap_err();
    assert!(
        err.to_string().contains("terminal run is final"),
        "expected terminal trigger error, got {err}"
    );
    // `runs.engine_session` move on terminal runs (migration 103) remains allowed.
    store
        .writer()
        .execute(
            "UPDATE runs SET engine_session = 'moved' WHERE id = 'r1'",
            [],
        )
        .unwrap();
}

fn thread_with_engine(store: &Store, project: &str, engine: &str) -> String {
    store
        .create_thread(NewThread {
            project_id: project.to_owned(),
            title: engine.to_owned(),
            engine: engine.to_owned(),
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

#[test]
fn thread_cumulative_tokens_aggregates_per_engine_without_double_counting_codex() {
    use orbyn_contracts::ThreadUsage;

    let f = fixture();
    let project = f.store.thread(&f.thread).unwrap().project_id;

    // 1. Thread with no recorded usage returns None/None/None (never 0).
    let empty_t = thread_with_engine(&f.store, &project, "claude");
    let _empty_run = running(&f.store, &empty_t);
    assert_eq!(
        f.store.thread_cumulative_tokens(&empty_t).unwrap(),
        CumulativeTokens::default()
    );

    // 2. Claude multi-run sum (includes cache_read_input_tokens and cache_creation_input_tokens).
    let claude_t = thread_with_engine(&f.store, &project, "claude");
    let c_r1 = running(&f.store, &claude_t);
    f.store
        .record_usage(
            &c_r1,
            &ThreadUsage {
                total_tokens: Some(180),
                context_window: None,
                raw: json!({
                    "input_tokens": 100,
                    "cache_read_input_tokens": 40,
                    "cache_creation_input_tokens": 10,
                    "output_tokens": 30
                }),
            },
        )
        .unwrap();
    f.store
        .finish_run(&c_r1, RunState::Completed, None)
        .unwrap();
    let c_r2 = running(&f.store, &claude_t);
    f.store
        .record_usage(
            &c_r2,
            &ThreadUsage {
                total_tokens: Some(70),
                context_window: None,
                raw: json!({ "input_tokens": 50, "output_tokens": 20 }),
            },
        )
        .unwrap();
    f.store
        .finish_run(&c_r2, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store.thread_cumulative_tokens(&claude_t).unwrap(),
        CumulativeTokens {
            tokens_in: Some(200),
            tokens_out: Some(50),
            tokens_cached: Some(50),
            tokens_total: Some(250),
        }
    );

    // 3. Codex: same engine_session keeps only latest rowid (anti-double-count), distinct sessions sum.
    let codex_t = thread_with_engine(&f.store, &project, "codex");
    let x_r1 = running(&f.store, &codex_t);
    f.store.set_engine_session(&x_r1, "sess-1").unwrap();
    f.store
        .record_usage(
            &x_r1,
            &ThreadUsage {
                total_tokens: Some(120),
                context_window: Some(1000),
                raw: json!({
                    "total": { "inputTokens": 100, "cachedInputTokens": 40, "outputTokens": 20, "totalTokens": 120 },
                    "last": { "inputTokens": 100, "cachedInputTokens": 40, "outputTokens": 20, "totalTokens": 120 }
                }),
            },
        )
        .unwrap();
    f.store
        .finish_run(&x_r1, RunState::Completed, None)
        .unwrap();

    // Second turn in the SAME session `sess-1`: cumulative total grew to 300, must NOT add 120 + 300.
    let x_r2 = running(&f.store, &codex_t);
    f.store.set_engine_session(&x_r2, "sess-1").unwrap();
    f.store
        .record_usage(
            &x_r2,
            &ThreadUsage {
                total_tokens: Some(300),
                context_window: Some(1000),
                raw: json!({
                    "total": { "inputTokens": 250, "cachedInputTokens": 80, "outputTokens": 50, "totalTokens": 300 },
                    "last": { "inputTokens": 150, "cachedInputTokens": 40, "outputTokens": 30, "totalTokens": 180 }
                }),
            },
        )
        .unwrap();
    f.store
        .finish_run(&x_r2, RunState::Completed, None)
        .unwrap();

    // Third turn in a DIFFERENT session `sess-2`: adds to `sess-1`'s latest reading.
    let x_r3 = running(&f.store, &codex_t);
    f.store.set_engine_session(&x_r3, "sess-2").unwrap();
    f.store
        .record_usage(
            &x_r3,
            &ThreadUsage {
                total_tokens: Some(90),
                context_window: Some(1000),
                raw: json!({
                    "total": { "inputTokens": 70, "cachedInputTokens": 10, "outputTokens": 20, "totalTokens": 90 }
                }),
            },
        )
        .unwrap();
    f.store
        .finish_run(&x_r3, RunState::Completed, None)
        .unwrap();

    assert_eq!(
        f.store.thread_cumulative_tokens(&codex_t).unwrap(),
        CumulativeTokens {
            tokens_in: Some(320),
            tokens_out: Some(70),
            tokens_cached: Some(90),
            tokens_total: Some(390),
        }
    );

    // 4. Codex sessionless with `/last` sums per turn; sessionless without `/last` keeps latest single reading.
    let codex_no_sess_last = thread_with_engine(&f.store, &project, "codex");
    for (in_t, out_t, tot) in [(10, 5, 15), (20, 10, 30)] {
        let r = running(&f.store, &codex_no_sess_last);
        f.store
            .record_usage(
                &r,
                &ThreadUsage {
                    total_tokens: Some(100 + tot),
                    context_window: None,
                    raw: json!({
                        "total": { "inputTokens": 100, "outputTokens": out_t, "totalTokens": 100 + tot },
                        "last": { "inputTokens": in_t, "outputTokens": out_t, "totalTokens": tot }
                    }),
                },
            )
            .unwrap();
        f.store.finish_run(&r, RunState::Completed, None).unwrap();
    }
    assert_eq!(
        f.store
            .thread_cumulative_tokens(&codex_no_sess_last)
            .unwrap(),
        CumulativeTokens {
            tokens_in: Some(30),
            tokens_out: Some(15),
            tokens_cached: None,
            tokens_total: Some(45),
        }
    );

    let codex_no_sess_total_only = thread_with_engine(&f.store, &project, "codex");
    for (in_t, out_t, tot) in [(10, 5, 15), (40, 15, 55)] {
        let r = running(&f.store, &codex_no_sess_total_only);
        f.store
            .record_usage(
                &r,
                &ThreadUsage {
                    total_tokens: Some(tot),
                    context_window: None,
                    raw: json!({
                        "total": { "inputTokens": in_t, "outputTokens": out_t, "totalTokens": tot }
                    }),
                },
            )
            .unwrap();
        f.store.finish_run(&r, RunState::Completed, None).unwrap();
    }
    assert_eq!(
        f.store
            .thread_cumulative_tokens(&codex_no_sess_total_only)
            .unwrap(),
        CumulativeTokens {
            tokens_in: Some(40),
            tokens_out: Some(15),
            tokens_cached: None,
            tokens_total: Some(55),
        }
    );

    // 5. Cursor/Pi/Muse camelCase + total-only fallback + unknown/ACP empty usage.
    let cursor_t = thread_with_engine(&f.store, &project, "cursor");
    let cu1 = running(&f.store, &cursor_t);
    f.store
        .record_usage(
            &cu1,
            &ThreadUsage {
                total_tokens: Some(220),
                context_window: None,
                raw: json!({
                    "inputTokens": 200,
                    "outputTokens": 20,
                    "cacheReadTokens": 180,
                    "cacheWriteTokens": 0
                }),
            },
        )
        .unwrap();
    f.store.finish_run(&cu1, RunState::Completed, None).unwrap();
    let cu2 = running(&f.store, &cursor_t);
    f.store
        .record_usage(
            &cu2,
            &ThreadUsage {
                total_tokens: Some(50),
                context_window: None,
                raw: json!({ "tokens": 50 }),
            },
        )
        .unwrap();
    f.store.finish_run(&cu2, RunState::Completed, None).unwrap();
    assert_eq!(
        f.store.thread_cumulative_tokens(&cursor_t).unwrap(),
        CumulativeTokens {
            tokens_in: Some(200),
            tokens_out: Some(20),
            tokens_cached: Some(180),
            tokens_total: Some(270),
        }
    );

    let total_only_t = thread_with_engine(&f.store, &project, "pi");
    let to1 = running(&f.store, &total_only_t);
    f.store
        .record_usage(
            &to1,
            &ThreadUsage {
                total_tokens: Some(88),
                context_window: None,
                raw: json!({ "tokens": 88 }),
            },
        )
        .unwrap();
    assert_eq!(
        f.store.thread_cumulative_tokens(&total_only_t).unwrap(),
        CumulativeTokens {
            tokens_in: None,
            tokens_out: None,
            tokens_cached: None,
            tokens_total: Some(88),
        }
    );

    let acp_t = thread_with_engine(&f.store, &project, "acp-unknown");
    let acp1 = running(&f.store, &acp_t);
    f.store
        .record_usage(
            &acp1,
            &ThreadUsage {
                total_tokens: None,
                context_window: None,
                raw: json!({}),
            },
        )
        .unwrap();
    assert_eq!(
        f.store.thread_cumulative_tokens(&acp_t).unwrap(),
        CumulativeTokens::default()
    );

    // 6. Batch lookup matches individual lookups and omits/defaults empty threads.
    let batch = f
        .store
        .threads_cumulative_tokens(&[
            empty_t.clone(),
            claude_t.clone(),
            codex_t.clone(),
            cursor_t.clone(),
            total_only_t.clone(),
        ])
        .unwrap();
    assert_eq!(
        batch.get(&empty_t).copied().unwrap_or_default(),
        CumulativeTokens::default()
    );
    assert_eq!(
        batch.get(&claude_t),
        Some(&CumulativeTokens {
            tokens_in: Some(200),
            tokens_out: Some(50),
            tokens_cached: Some(50),
            tokens_total: Some(250),
        })
    );
    assert_eq!(
        batch.get(&codex_t),
        Some(&CumulativeTokens {
            tokens_in: Some(320),
            tokens_out: Some(70),
            tokens_cached: Some(90),
            tokens_total: Some(390),
        })
    );
    assert_eq!(
        batch.get(&cursor_t),
        Some(&CumulativeTokens {
            tokens_in: Some(200),
            tokens_out: Some(20),
            tokens_cached: Some(180),
            tokens_total: Some(270),
        })
    );
    assert_eq!(
        batch.get(&total_only_t),
        Some(&CumulativeTokens {
            tokens_in: None,
            tokens_out: None,
            tokens_cached: None,
            tokens_total: Some(88),
        })
    );
}

#[test]
fn last_session_model_resets_at_session_restarted_boundary() {
    let f = fixture();
    f.store
        .note_thread_event(&f.thread, "engine.selection", json!({ "model": "gpt-5" }))
        .unwrap();
    assert_eq!(
        f.store.last_session_model(&f.thread).unwrap(),
        Some(Some("gpt-5".to_owned()))
    );
    f.store
        .note_thread_event(&f.thread, "engine.session_restarted", json!({}))
        .unwrap();
    assert_eq!(f.store.last_session_model(&f.thread).unwrap(), None);
}

#[test]
fn terminal_run_cannot_be_mutated_by_late_event_or_second_close() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    f.store.finish_run(&run, RunState::Cancelled, None).unwrap();
    let count_after_cancel = f.store.events_after(&f.thread, 0, 100).unwrap().len();

    assert!(matches!(
        f.store.append_run_event(
            &run,
            &AgUiEvent::Custom {
                name: "steer.state".into(),
                value: json!({ "message_id": "m1", "state": "delivered" }),
            },
        ),
        Err(CoreError::RunClosed)
    ));
    assert!(matches!(
        f.store.finish_run(&run, RunState::Completed, None),
        Err(CoreError::RunClosed)
    ));
    assert_eq!(f.store.run(&run).unwrap().state, RunState::Cancelled);
    assert_eq!(
        f.store.events_after(&f.thread, 0, 100).unwrap().len(),
        count_after_cancel
    );
}

#[test]
fn recovery_marks_open_mutating_tool_call_uncertain_and_allows_read_only() {
    let f = fixture();
    let project_id = f.store.thread(&f.thread).unwrap().project_id;
    let mutating_run = running(&f.store, &f.thread);
    f.store
        .append_run_event(
            &mutating_run,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc-bash".into(),
                tool_call_name: "Bash".into(),
            },
        )
        .unwrap();

    // A mutating tool whose args finished streaming (`ToolCallEnd`) before crash, with no `ToolCallResult` yet.
    let ended_no_result_thread = thread_in(&f.store, &project_id);
    let ended_no_result_run = running(&f.store, &ended_no_result_thread);
    f.store
        .append_run_event(
            &ended_no_result_run,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc-edit".into(),
                tool_call_name: "Edit".into(),
            },
        )
        .unwrap();
    f.store
        .append_run_event(
            &ended_no_result_run,
            &AgUiEvent::ToolCallEnd {
                tool_call_id: "tc-edit".into(),
            },
        )
        .unwrap();

    let clean_thread = thread_in(&f.store, &project_id);
    let readonly_run = running(&f.store, &clean_thread);
    f.store
        .append_run_event(
            &readonly_run,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc-read".into(),
                tool_call_name: "Read".into(),
            },
        )
        .unwrap();

    let successor = Store::open(&f.path, "epoch-c").unwrap();
    let recovery = successor.recover().unwrap();
    assert_eq!(recovery.interrupted_runs, 3);
    assert!(recovery.interrupted_threads.contains(&f.thread));
    assert!(
        recovery
            .interrupted_threads
            .contains(&ended_no_result_thread)
    );
    assert!(recovery.interrupted_threads.contains(&clean_thread));
    assert!(
        recovery.uncertain_threads.contains(&f.thread),
        "open Bash tool call must mark thread uncertain"
    );
    assert!(
        recovery.uncertain_threads.contains(&ended_no_result_thread),
        "Edit tool call with ToolCallEnd but no ToolCallResult must still mark thread uncertain"
    );
    assert!(
        !recovery.uncertain_threads.contains(&clean_thread),
        "open read-only Read tool call should not mark thread uncertain"
    );
    assert_eq!(
        successor.run(&mutating_run).unwrap().state,
        RunState::Interrupted
    );
    assert_eq!(
        successor.run(&ended_no_result_run).unwrap().state,
        RunState::Interrupted
    );
    assert_eq!(
        successor.run(&readonly_run).unwrap().state,
        RunState::Interrupted
    );

    // `tc-edit` already had `ToolCallEnd`, so recovery must synthesize only `ToolCallResult` (no duplicate `ToolCallEnd`).
    let edit_events = successor
        .events_after(&ended_no_result_thread, 0, 100)
        .unwrap();
    let edit_ends = edit_events
        .iter()
        .filter(|e| matches!(&e.event, AgUiEvent::ToolCallEnd { tool_call_id } if tool_call_id == "tc-edit"))
        .count();
    let edit_results = edit_events
        .iter()
        .filter(|e| matches!(&e.event, AgUiEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "tc-edit"))
        .count();
    assert_eq!(edit_ends, 1, "must not synthesize duplicate ToolCallEnd");
    assert_eq!(edit_results, 1, "must synthesize ToolCallResult");

    // `tc-bash` had neither `ToolCallEnd` nor `ToolCallResult`, so recovery synthesizes both.
    let bash_events = successor.events_after(&f.thread, 0, 100).unwrap();
    let bash_ends = bash_events
        .iter()
        .filter(|e| matches!(&e.event, AgUiEvent::ToolCallEnd { tool_call_id } if tool_call_id == "tc-bash"))
        .count();
    let bash_results = bash_events
        .iter()
        .filter(|e| matches!(&e.event, AgUiEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "tc-bash"))
        .count();
    assert_eq!(bash_ends, 1, "must synthesize ToolCallEnd");
    assert_eq!(bash_results, 1, "must synthesize ToolCallResult");
}
