use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{
    ActionKind, AgUiEvent, ApprovalState, PolicyDecision, PolicyEffect, RunState,
};
use serde_json::json;

use super::*;
use crate::error::CoreError;
use crate::testing::TempDir;

pub(super) struct Fixture {
    path: PathBuf,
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

fn admit(store: &Store, thread: &str) -> Result<orbyn_contracts::Run> {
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

fn running(store: &Store, thread: &str) -> String {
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
    let result = f
        .store
        .writer()
        .execute("UPDATE runs SET state = 'running' WHERE id = ?1", [&run]);
    assert!(result.is_err());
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
    assert!(
        f.store
            .requeue_failed_steer(&run, &f.thread, "steer-6", "all or nothing")
            .is_err()
    );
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
    assert_eq!(notes, ["open: Interrupted before a result."]);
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

fn rules(now: i64, days: Option<i64>) -> LifecycleRules {
    LifecycleRules {
        now,
        idle_seconds: days.map(|days| days * 86_400),
        keep_pull_requests: false,
    }
}

const DAY: i64 = 86_400;

fn patch() -> orbyn_contracts::UpdateThread {
    orbyn_contracts::UpdateThread::default()
}

#[test]
fn idle_threads_settle_but_recent_or_opted_out_ones_stay() {
    let f = fixture();
    let now = crate::util::unix_now();
    assert!(
        f.store
            .lifecycle_tick(rules(now, Some(3)))
            .unwrap()
            .settled
            .is_empty()
    );
    let later = now + 4 * DAY;
    assert!(
        f.store
            .lifecycle_tick(rules(later, None))
            .unwrap()
            .settled
            .is_empty()
    );

    let mut disabled = patch();
    disabled.auto_settle = Some(orbyn_contracts::AutoSettleChoice::Disabled);
    f.store.update_thread(&f.thread, &disabled, "t").unwrap();
    assert!(
        f.store
            .lifecycle_tick(rules(later, Some(3)))
            .unwrap()
            .settled
            .is_empty()
    );

    let mut enabled = patch();
    enabled.auto_settle = Some(orbyn_contracts::AutoSettleChoice::Enabled);
    f.store.update_thread(&f.thread, &enabled, "t").unwrap();
    let report = f.store.lifecycle_tick(rules(later, None)).unwrap();
    assert_eq!(report.settled, std::slice::from_ref(&f.thread));
}

#[test]
fn a_running_thread_or_child_never_auto_settles() {
    let f = fixture();
    let later = crate::util::unix_now() + 10 * DAY;
    let project = f.store.thread(&f.thread).unwrap().project_id;
    let child = f
        .store
        .create_thread(NewThread {
            project_id: project,
            title: "child".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(f.thread.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let run = running(&f.store, &child.id);
    let report = f.store.lifecycle_tick(rules(later, Some(3))).unwrap();
    assert!(report.settled.is_empty(), "{report:?}");
    assert!(matches!(
        f.store.delete_thread(&f.thread, "t"),
        Err(CoreError::ThreadBusy)
    ));
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    assert_eq!(f.store.delete_thread(&f.thread, "t").unwrap().len(), 2);
    assert!(f.store.thread(&child.id).is_err());
}

#[test]
fn unsettle_holds_off_auto_settle_until_new_activity() {
    let f = fixture();
    let later = crate::util::unix_now() + 10 * DAY;
    let mut settle = patch();
    settle.settled = Some(true);
    f.store.update_thread(&f.thread, &settle, "t").unwrap();
    let mut unsettle = patch();
    unsettle.settled = Some(false);
    f.store.update_thread(&f.thread, &unsettle, "t").unwrap();
    assert!(
        f.store
            .lifecycle_tick(rules(later, Some(3)))
            .unwrap()
            .settled
            .is_empty()
    );
    let run = running(&f.store, &f.thread);
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    let report = f.store.lifecycle_tick(rules(later, Some(3))).unwrap();
    assert_eq!(report.settled, std::slice::from_ref(&f.thread));
}

#[test]
fn due_snooze_wakes_unread_and_early_one_stays() {
    let f = fixture();
    let now = crate::util::unix_now();
    let mut snooze = patch();
    snooze.snoozed_until = Some("2999-01-01T00:00:00Z".into());
    f.store.update_thread(&f.thread, &snooze, "t").unwrap();
    assert!(
        f.store
            .lifecycle_tick(rules(now, None))
            .unwrap()
            .woken
            .is_empty()
    );
    let end = crate::util::parse_time("2999-01-01T00:00:01Z").unwrap();
    let report = f.store.lifecycle_tick(rules(end, None)).unwrap();
    assert_eq!(report.woken, std::slice::from_ref(&f.thread));
    let thread = f.store.thread(&f.thread).unwrap();
    let lifecycle = thread.lifecycle.unwrap();
    assert!(lifecycle.snoozed_until.is_none());
    assert!(lifecycle.unread);
}

#[test]
fn snoozed_threads_do_not_auto_settle_and_lifecycle_changes_reach_followers() {
    let f = fixture();
    let receiver = f.store.hub().subscribe(&f.thread);
    let mut snooze = patch();
    snooze.snoozed_until = Some("2999-01-01T00:00:00Z".into());
    f.store.update_thread(&f.thread, &snooze, "t").unwrap();
    assert!(receiver.has_changed().unwrap());
    let later = crate::util::unix_now() + 10 * DAY;
    assert!(
        f.store
            .lifecycle_tick(rules(later, Some(3)))
            .unwrap()
            .settled
            .is_empty()
    );
}

#[test]
fn old_rows_gain_lifecycle_defaults() {
    let f = fixture();
    let lifecycle = f.store.thread(&f.thread).unwrap().lifecycle.unwrap();
    assert!(!lifecycle.unread);
    assert!(lifecycle.parent_thread_id.is_none());
}

fn say(store: &Store, run: &str, id: &str, role: &str, parts: &[&str]) {
    let start = AgUiEvent::TextMessageStart {
        message_id: id.into(),
        role: role.into(),
    };
    store.append_run_event(run, &start).unwrap();
    for part in parts {
        let content = AgUiEvent::TextMessageContent {
            message_id: id.into(),
            delta: (*part).into(),
        };
        store.append_run_event(run, &content).unwrap();
    }
}

#[test]
fn every_word_must_be_in_one_message_even_across_events() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    say(&f.store, &run, "a", "user", &["fix the lo", "gin page"]);
    say(&f.store, &run, "b", "assistant", &["the login"]);
    say(&f.store, &run, "c", "assistant", &["page only"]);
    let scope = crate::conversation::search::SearchScope::default();
    let found = f.store.search_messages("PAGE login", &scope).unwrap();
    assert_eq!(found.hits.len(), 1, "{found:?}");
    assert_eq!(found.hits[0].message_id, "a");
    assert_eq!(found.hits[0].role, "user");
    assert_eq!(found.hits[0].snippet, "fix the login page");
    assert!(found.hits[0].seq > 0);
}

#[test]
fn an_id_reused_on_a_later_turn_is_a_second_message() {
    let f = fixture();
    let first = running(&f.store, &f.thread);
    say(&f.store, &first, "msg", "assistant", &["alpha words"]);
    f.store
        .finish_run(&first, RunState::Completed, None)
        .unwrap();
    let second = running(&f.store, &f.thread);
    say(&f.store, &second, "msg", "assistant", &["bravo words"]);
    let scope = crate::conversation::search::SearchScope::default();
    assert_eq!(
        f.store.search_messages("words", &scope).unwrap().hits.len(),
        2
    );
    assert!(
        f.store
            .search_messages("alpha bravo", &scope)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn search_folds_any_script_and_short_queries_read_nothing() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    say(&f.store, &run, "a", "assistant", &["ÉCOLE 登录页面 ok"]);
    let scope = crate::conversation::search::SearchScope::default();
    let search = |query: &str| f.store.search_messages(query, &scope).unwrap();
    assert_eq!(search("école").hits.len(), 1, "non-ASCII case folds");
    assert_eq!(
        search("登录").hits.len(),
        1,
        "two CJK characters are enough"
    );
    let lone = search("登");
    assert!(lone.too_short && lone.hits.is_empty());
    assert!(search("ok").too_short);
    assert!(search("   ").too_short);
    assert_eq!(
        search("登录 ok").hits.len(),
        1,
        "a short word must still match"
    );
    assert!(search("登录 no").hits.is_empty());
    assert!(
        search("100%").hits.is_empty(),
        "a percent is not a wildcard"
    );
    assert!(search("o_k").hits.is_empty(), "nor is an underscore");
}

#[test]
fn old_logs_fill_the_search_table_with_the_migration() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    say(&f.store, &run, "a", "user", &["part one ", "part two"]);
    say(&f.store, &run, "b", "assistant", &["other"]);
    let conn = rusqlite::Connection::open(&f.path).unwrap();
    conn.execute_batch("DROP TABLE thread_messages").unwrap();
    let (_, migration) = super::migrations::MIGRATIONS
        .iter()
        .find(|(version, _)| *version == 14)
        .unwrap();
    conn.execute_batch(migration).unwrap();
    let scope = crate::conversation::search::SearchScope::default();
    let found = f.store.search_messages("one two", &scope).unwrap();
    assert_eq!(found.hits.len(), 1);
    assert_eq!(found.hits[0].role, "user");
    assert_eq!(found.hits[0].snippet, "part one part two");
}

#[test]
fn a_limit_stop_schedules_only_what_was_asked_and_settling_clears_it() {
    let f = fixture();
    let later = "2999-01-01T00:00:00Z";
    let stop = |resume, snooze, resets_at: Option<&str>| LimitStop {
        message: "Out of usage".into(),
        resets_at: resets_at.map(str::to_owned),
        resume,
        snooze,
    };
    let lifecycle = |store: &Store| store.thread(&f.thread).unwrap().lifecycle.unwrap();
    f.store
        .stop_on_limit(&f.thread, &stop(false, true, None))
        .unwrap();
    let saved = lifecycle(&f.store);
    assert_eq!(saved.limit.as_ref().unwrap().message, "Out of usage");
    assert_eq!(saved.limit.unwrap().resume_at, None);
    assert_eq!(
        saved.snoozed_until, None,
        "no reset, nothing to snooze until"
    );

    f.store
        .stop_on_limit(&f.thread, &stop(true, true, Some(later)))
        .unwrap();
    let saved = lifecycle(&f.store);
    assert_eq!(saved.limit.unwrap().resume_at.as_deref(), Some(later));
    assert_eq!(saved.snoozed_until.as_deref(), Some(later));
    let now = crate::util::unix_now();
    assert!(f.store.due_resumes(now).unwrap().is_empty());
    let end = crate::util::parse_time(later).unwrap();
    assert_eq!(
        f.store.due_resumes(end).unwrap(),
        std::slice::from_ref(&f.thread)
    );

    let mut settle = patch();
    settle.settled = Some(true);
    f.store.update_thread(&f.thread, &settle, "t").unwrap();
    assert!(lifecycle(&f.store).limit.is_none());
    assert!(f.store.due_resumes(end).unwrap().is_empty());
}

#[test]
fn only_an_early_end_to_a_snooze_leaves_a_note() {
    let f = fixture();
    let woke = |store: &Store| store.thread(&f.thread).unwrap().lifecycle.unwrap().woke_at;
    let mut snooze = patch();
    snooze.snoozed_until = Some("2999-01-01T00:00:00Z".into());
    f.store.update_thread(&f.thread, &snooze, "t").unwrap();
    let mut wake = patch();
    wake.wake = Some(true);
    f.store.update_thread(&f.thread, &wake, "t").unwrap();
    assert!(
        woke(&f.store).is_none(),
        "waking it yourself is no surprise"
    );

    let run = running(&f.store, &f.thread);
    f.store.update_thread(&f.thread, &snooze, "t").unwrap();
    f.store.finish_run(&run, RunState::Failed, None).unwrap();
    assert!(woke(&f.store).is_some());

    let mut dismiss = patch();
    dismiss.dismiss_woke = Some(true);
    f.store.update_thread(&f.thread, &dismiss, "t").unwrap();
    assert!(woke(&f.store).is_none());
}

#[test]
fn automatic_continuations_run_out_and_your_message_resets_them() {
    let f = fixture();
    for _ in 0..3 {
        assert!(f.store.take_resume_try(&f.thread, 3).unwrap());
    }
    assert!(!f.store.take_resume_try(&f.thread, 3).unwrap());
    let run = running(&f.store, &f.thread);
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    assert!(f.store.take_resume_try(&f.thread, 3).unwrap());
}

#[test]
fn a_refunded_continuation_leaves_the_tries_for_a_start_that_runs() {
    let f = fixture();
    for _ in 0..3 {
        assert!(f.store.take_resume_try(&f.thread, 3).unwrap());
        f.store.refund_resume_try(&f.thread).unwrap();
    }
    // Three refused starts used nothing: all three tries are still there.
    for _ in 0..3 {
        assert!(f.store.take_resume_try(&f.thread, 3).unwrap());
    }
    assert!(!f.store.take_resume_try(&f.thread, 3).unwrap());
    // A refund never goes below zero.
    let run = running(&f.store, &f.thread);
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    f.store.refund_resume_try(&f.thread).unwrap();
    assert!(f.store.take_resume_try(&f.thread, 3).unwrap());
}

fn permission_updates(store: &Store, thread: &str) -> Vec<serde_json::Value> {
    store
        .events_after(thread, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|event| match event.event {
            AgUiEvent::Custom { name, value } if name == "permission.updated" => Some(value),
            _ => None,
        })
        .collect()
}

#[test]
fn a_mode_change_during_a_live_run_says_it_applies_next_run() {
    let f = fixture();
    let mut change = patch();
    change.permission_mode = Some(orbyn_contracts::PermissionMode::Auto);
    // No run: the change simply applies, so nothing is announced.
    f.store.update_thread(&f.thread, &change, "t").unwrap();
    assert!(permission_updates(&f.store, &f.thread).is_empty());
    // A run that has not started yet is not announced.
    let queued = admit(&f.store, &f.thread).unwrap();
    f.store.update_thread(&f.thread, &change, "t").unwrap();
    assert!(permission_updates(&f.store, &f.thread).is_empty());
    f.store.mark_starting(&queued.id).unwrap();
    f.store.mark_running(&queued.id).unwrap();
    change.permission_mode = Some(orbyn_contracts::PermissionMode::FullAccess);
    f.store.update_thread(&f.thread, &change, "t").unwrap();
    assert_eq!(
        permission_updates(&f.store, &f.thread),
        vec![json!({ "mode": "full_access", "applies": "next_run" })]
    );
}

/// A run keeps whether Crew queued its prompt; a plain message, and a row from before the
/// flag existed, are the person's.
#[test]
fn a_run_keeps_whether_crew_queued_its_prompt() {
    let f = fixture();
    let person = f
        .store
        .enqueue(
            &f.thread,
            "hello",
            &[],
            &orbyn_contracts::ModelSelection::default(),
        )
        .unwrap();
    let (first, _) = f.store.admit_next(&f.thread, "t").unwrap().unwrap();
    assert!(!f.store.run_is_crew_note(&first.id).unwrap(), "{person:?}");
    f.store.mark_starting(&first.id).unwrap();
    f.store.mark_running(&first.id).unwrap();
    f.store
        .finish_run(&first.id, RunState::Completed, None)
        .unwrap();
    f.store
        .enqueue_crew_note(
            &f.thread,
            "result",
            &[],
            &orbyn_contracts::ModelSelection::default(),
        )
        .unwrap();
    let (second, _) = f.store.admit_next(&f.thread, "t").unwrap().unwrap();
    assert!(f.store.run_is_crew_note(&second.id).unwrap());
    assert!(!f.store.run_is_crew_note(&first.id).unwrap());
    assert!(!f.store.run_is_crew_note("no-such-run").unwrap());
}

#[test]
fn only_an_upgraded_database_reports_its_upgrade() {
    let dir = TempDir::new();
    let fresh = Store::open(&dir.path().join("fresh.db"), "a").unwrap();
    assert!(
        fresh.upgrade().is_none(),
        "a new database is created, not upgraded"
    );
    let path = dir.path().join("old.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    // Every migration but the newest, so this never goes stale as migrations are added.
    let (applied, _) =
        super::migrations::MIGRATIONS.split_at(super::migrations::MIGRATIONS.len() - 1);
    let previous = applied.last().unwrap().0;
    for (version, sql) in applied {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    drop(conn);
    let latest = super::migrations::MIGRATIONS.last().unwrap().0;
    let store = Store::open(&path, "b").unwrap();
    assert_eq!(
        store.upgrade(),
        Some(orbyn_contracts::DatabaseUpgrade {
            from: previous,
            to: latest,
        })
    );
    drop(store);
    // The next start finds nothing to do.
    assert!(Store::open(&path, "c").unwrap().upgrade().is_none());
}

#[test]
fn a_database_that_ran_27_without_the_run_links_gets_them_in_28() {
    let dir = TempDir::new();
    let path = dir.path().join("at27.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in super::migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version <= 27)
    {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    let has = |table: &str, column: &str| -> bool {
        conn.prepare(&format!("PRAGMA table_info({table})"))
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .any(|name| name.unwrap() == column)
    };
    assert!(!has("runs", "queued_message_id") && !has("task_runs", "queued_id"));
    drop(conn);

    let store = Store::open(&path, "a").unwrap();
    assert_eq!(
        store.upgrade(),
        Some(orbyn_contracts::DatabaseUpgrade {
            from: 27,
            to: super::migrations::MIGRATIONS.last().unwrap().0,
        })
    );
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let has = |table: &str, column: &str| -> bool {
        conn.prepare(&format!("PRAGMA table_info({table})"))
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .any(|name| name.unwrap() == column)
    };
    assert!(has("runs", "queued_message_id") && has("task_runs", "queued_id"));
}

#[test]
fn a_native_revert_needs_the_runs_own_turn_in_the_threads_session() {
    let f = fixture();
    let first = running(&f.store, &f.thread);
    f.store.set_engine_session(&first, "session-1").unwrap();
    f.store.set_engine_turn(&first, "turn-a").unwrap();
    f.store
        .finish_run(&first, RunState::Completed, None)
        .unwrap();
    let second = running(&f.store, &f.thread);
    f.store.set_engine_session(&second, "session-1").unwrap();
    assert!(
        f.store
            .native_revert_point(&f.thread, &second)
            .unwrap()
            .is_none(),
        "no turn yet"
    );
    f.store.set_engine_turn(&second, "turn-b").unwrap();
    f.store.set_engine_turn(&second, "turn-c").unwrap();
    f.store
        .finish_run(&second, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store.native_revert_point(&f.thread, &second).unwrap(),
        Some(("session-1".to_owned(), "turn-b".to_owned())),
        "the first turn stays"
    );
    // A session's first run may have carried a handoff; reverting it would lose that.
    assert!(
        f.store
            .native_revert_point(&f.thread, &first)
            .unwrap()
            .is_none()
    );
    f.store
        .writer()
        .execute(
            "UPDATE threads SET engine_session = 'session-2' WHERE id = ?1",
            [&f.thread],
        )
        .unwrap();
    assert!(
        f.store
            .native_revert_point(&f.thread, &second)
            .unwrap()
            .is_none(),
        "the thread moved to another session"
    );
}

/// The project issue-tracker binding (migration 89): one row per project, two names, a cascade from projects, and no
/// effect on the project row or the tracker connection.
#[test]
fn a_project_issue_tracker_binding_is_one_row_with_cascade() {
    let f = fixture();
    let project = f.store.list_projects().unwrap()[0].id.clone();
    let now = "2026-11-25T00:00:00Z";
    f.store
        .set_project_issue_tracker(&project, "gitlab", "team/app", now)
        .unwrap();
    assert_eq!(
        f.store
            .project_issue_tracker(&project)
            .unwrap()
            .map(|binding| (binding.tracker, binding.scope)),
        Some(("gitlab".to_owned(), "team/app".to_owned()))
    );
    {
        let conn = f.store.reader();
        let mut info = conn
            .prepare("PRAGMA table_info(project_issue_trackers)")
            .unwrap();
        let columns: Vec<(String, i64)> = info
            .query_map([], |row| Ok((row.get(1)?, row.get(5)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(
            columns,
            vec![
                ("project_id".to_owned(), 1),
                ("tracker".to_owned(), 0),
                ("scope".to_owned(), 0),
                ("created_at".to_owned(), 0),
            ],
            "the four columns, project_id the primary key"
        );
        let mut keys = conn
            .prepare("PRAGMA foreign_key_list(project_issue_trackers)")
            .unwrap();
        let foreign: Vec<(String, String, String)> = keys
            .query_map([], |row| Ok((row.get(2)?, row.get(3)?, row.get(6)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(
            foreign,
            vec![(
                "projects".to_owned(),
                "project_id".to_owned(),
                "CASCADE".to_owned()
            )],
            "a removed project takes its binding"
        );
    }
    // A bind and an unbind leave the project row and the tracker connection untouched.
    f.store
        .put_tracker(
            &TrackerConnection {
                tracker: orbyn_contracts::TrackerKind::Gitlab,
                host: Some("https://gitlab.example.test".into()),
                scopes: vec!["team/app".into()],
            },
            now,
        )
        .unwrap();
    f.store.clear_project_issue_tracker(&project).unwrap();
    assert!(f.store.project_issue_tracker(&project).unwrap().is_none());
    assert!(f.store.project(&project).is_ok());
    assert_eq!(f.store.tracker_connections().unwrap().len(), 1);
    // Deleting the project cascades the binding away; the connection stays. The fixture's own project keeps a thread,
    // so this uses a bare project row: the app removes a project softly, but the table's cascade is what is tested.
    let bare = f
        .store
        .add_project(crate::store::NewProject {
            path: "/binding-cascade",
            name: "binding",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    f.store
        .set_project_issue_tracker(&bare.id, "gitlab", "team/app", now)
        .unwrap();
    f.store
        .commit(|tx, _| {
            tx.execute("DELETE FROM projects WHERE id = ?1", [&bare.id])?;
            Ok(())
        })
        .unwrap();
    assert!(f.store.project_issue_tracker(&bare.id).unwrap().is_none());
    assert_eq!(f.store.tracker_connections().unwrap().len(), 1);
}
