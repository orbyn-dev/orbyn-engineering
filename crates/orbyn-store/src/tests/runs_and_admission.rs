//! Run admission, state transitions, stop/steer fencing, and crash recovery tests.

mod stream_batches;

use std::sync::Arc;

use orbyn_contracts::{AgUiEvent, ApprovalState, RunState};
use rusqlite::ErrorCode::ConstraintViolation;
use serde_json::json;

use super::{admit, delta, fixture, pending, running, thread_in};
use crate::error::CoreError;
use crate::*;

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
        .add_project(crate::NewProject {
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
fn deepseek_sign_in_required_emits_bundled_false() {
    let f = fixture();
    let project = f.store.thread(&f.thread).unwrap().project_id;
    for engine in ["deepseek", "deepseek:chat"] {
        let thread = f
            .store
            .create_thread(NewThread {
                project_id: project.clone(),
                title: engine.into(),
                engine: engine.into(),
                model: None,
                cwd: "/repo".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap()
            .id;
        let run = running(&f.store, &thread);
        let (closed, _) = f
            .store
            .finish_run_with_sign_in(
                &run,
                RunState::Failed,
                Some("not signed in"),
                Some(&json!({ "command": "dsh login" })),
            )
            .unwrap();
        assert_eq!(closed.state, RunState::Failed);
        let events = f.store.events_after(&thread, 0, 100).unwrap();
        assert!(matches!(
            &events[events.len() - 2].event,
            AgUiEvent::Custom { name, value }
                if name == "engine.sign_in_required"
                    && value["engine"] == engine
                    && value["bundled"] == false
                    && value["command"] == "dsh login"
        ));
    }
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
