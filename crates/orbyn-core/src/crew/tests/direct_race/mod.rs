//! W5-2: a removed direct message re-sent with the same client id while DELETE races it must settle
//! honestly — one durable row, no orphan queue item, no lost or duplicate delivery; DELETE is
//! idempotent, and the removed-row state survives a restart without letting a retry duplicate it.

use std::collections::BTreeSet;
use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    DirectBotAction, DirectBotMessageRequest, DirectBotMessageStatus, ProjectCrewProfile,
    ProjectCrewProfileState,
};

use super::replay::{arc, lighthouse};
use super::support::harness::{Turn, World, report};
use crate::CoreConfig;
use crate::store::{NewDirectBotMessage, NewProject, NewThread, Store};

fn builder() -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: "builder".into(),
        name: "Builder".into(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    }
}

fn save_profile(w: &World, project: &str) {
    w.core
        .store
        .save_project_crew_profile(
            &ProjectCrewProfile {
                project_id: project.to_owned(),
                state: ProjectCrewProfileState::Ready,
                stale_reasons: Vec::new(),
                default_thread_mode: Some(CrewThreadMode::Team),
                work_mode: CrewWorkMode::Isolated,
                max_parallel_bots: 4,
                turn_budget: 20,
                cleanup_worktrees: true,
                max_depth: 1,
                checks: Vec::new(),
                detected_stack: Vec::new(),
                roster: vec![builder()],
                updated_at: None,
            },
            "test",
        )
        .unwrap();
}

fn request(project: &str, client: &str, text: &str) -> DirectBotMessageRequest {
    DirectBotMessageRequest {
        project_id: project.to_owned(),
        client_message_id: client.to_owned(),
        text: text.to_owned(),
        action: DirectBotAction::Send,
        reply_to_task_id: None,
        attachment_ids: Vec::new(),
    }
}

/// One bot session with its first turn held open by the test, so later direct messages wait in the
/// FIFO queue while DELETE and the same-id retry race each other.
async fn held_bot() -> (World, String, Arc<tokio::sync::Notify>, String) {
    let release = Arc::new(tokio::sync::Notify::new());
    let held = release.clone();
    let w = lighthouse(arc(move |turn, _| match turn {
        0 => Turn::Linger(report("held first turn"), held.clone()),
        _ => Turn::Silent,
    }))
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project);
    let first = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-first", "hold the first turn"),
        )
        .await
        .unwrap();
    w.until("the held first message is delivered", |w| {
        w.core
            .store
            .direct_bot_message(&first.message.id)
            .unwrap()
            .is_some_and(|message| message.status == DirectBotMessageStatus::Delivered)
    })
    .await;
    let worker = w
        .core
        .store
        .direct_bot_message(&first.message.id)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .expect("the held turn has a worker thread");
    w.until("the held run is active", |w| {
        w.core.store.thread(&worker).unwrap().active_run.is_some()
    })
    .await;
    (w, project, release, worker)
}

/// Every live queue item belongs to exactly one queued direct row; a declined/removed row owns no
/// queue item and no row is duplicated by task id. The held first turn may still own the active slot.
fn assert_queue_matches_rows(w: &World) {
    let rows = w
        .core
        .crew_direct_bot_messages(&w.lead, "builder")
        .unwrap()
        .messages;
    let snapshot = w
        .core
        .crew_bot_drain()
        .snapshot(&w.lead, "builder")
        .expect("the bot session snapshot");
    let queued: Vec<_> = rows
        .iter()
        .filter(|row| row.status == DirectBotMessageStatus::Queued)
        .collect();
    let queued_tasks: BTreeSet<&str> = queued
        .iter()
        .filter_map(|row| row.task_id.as_deref())
        .collect();
    assert_eq!(
        queued_tasks.len(),
        queued.len(),
        "every queued row has its own task id"
    );
    let snapshot_tasks: BTreeSet<&str> = snapshot
        .queued_task_ids
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(
        queued_tasks, snapshot_tasks,
        "queue items and queued rows must be the same set (no orphan queue item, no lost row)"
    );
    assert_eq!(snapshot.queue_depth as usize, queued.len());
    for row in &rows {
        let task = row.task_id.as_deref();
        match row.status {
            DirectBotMessageStatus::Queued => {
                let task = task.expect("a queued row names its queue task");
                assert!(snapshot.queued_task_ids.iter().any(|id| id == task));
                assert_ne!(snapshot.active_task_id.as_deref(), Some(task));
                assert!(row.queued_text.is_some(), "a queued row exposes its prompt");
            }
            DirectBotMessageStatus::Declined => {
                assert!(row.queued_text.is_none());
                if let Some(task) = task {
                    assert!(
                        !snapshot.queued_task_ids.iter().any(|id| id == task),
                        "declined row {task} must not keep a queue item",
                    );
                    assert_ne!(snapshot.active_task_id.as_deref(), Some(task));
                }
            }
            _ => {}
        }
    }
    assert_eq!(
        w.core
            .store
            .pending_direct_bot_messages(Some(&w.lead))
            .unwrap()
            .len(),
        rows.iter()
            .filter(|row| matches!(
                row.status,
                DirectBotMessageStatus::Queued | DirectBotMessageStatus::Accepted
            ))
            .count(),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_delete_and_same_id_resend_keep_one_row_and_no_orphan_queue_item() {
    let (w, project, release, worker) = held_bot().await;
    let mut raced = Vec::new();
    for index in 0..8 {
        let client = format!("client-race-{index}");
        let prompt = format!("race prompt {index}");
        let initial = w
            .core
            .crew_send_direct_bot_message(&w.lead, "builder", &request(&project, &client, &prompt))
            .await
            .unwrap();
        assert_eq!(initial.message.status, DirectBotMessageStatus::Queued);
        let id = initial.message.id.clone();
        let delete_core = w.core.clone();
        let delete_lead = w.lead.clone();
        let delete_id = id.clone();
        let delete = tokio::spawn(async move {
            delete_core.crew_remove_direct_bot_message(&delete_lead, "builder", &delete_id)
        });
        let send_core = w.core.clone();
        let send_lead = w.lead.clone();
        let resend_request = request(&project, &client, &prompt);
        let resend = tokio::spawn(async move {
            send_core
                .crew_send_direct_bot_message(&send_lead, "builder", &resend_request)
                .await
        });
        let (deleted, resent) = tokio::join!(delete, resend);
        let deleted = deleted.expect("delete task").expect("delete reply");
        let resent = resent.expect("resend task").expect("resend reply");
        assert_eq!(deleted.message.id, id);
        assert_eq!(deleted.message.status, DirectBotMessageStatus::Declined);
        assert_eq!(
            deleted.message.reason.as_deref(),
            Some("Removed before it started.")
        );
        assert_eq!(
            resent.message.id, id,
            "the retry reuses the one durable row"
        );
        assert_eq!(resent.message.status, DirectBotMessageStatus::Queued);
        let rows = w
            .core
            .crew_direct_bot_messages(&w.lead, "builder")
            .unwrap()
            .messages;
        assert_eq!(
            rows.iter()
                .filter(|row| row.client_message_id.as_str() == client.as_str())
                .count(),
            1,
            "no duplicate row for {client}"
        );
        assert_queue_matches_rows(&w);
        let row = w
            .core
            .crew_direct_bot_messages(&w.lead, "builder")
            .unwrap()
            .messages
            .into_iter()
            .find(|row| row.id == id)
            .expect("the raced row is listed");
        match row.status {
            DirectBotMessageStatus::Queued => {
                assert_eq!(row.queued_text.as_deref(), Some(prompt.as_str()));
            }
            DirectBotMessageStatus::Declined => {
                assert_eq!(row.reason.as_deref(), Some("Removed before it started."));
                assert!(row.queued_text.is_none());
            }
            other => panic!("unexpected raced status {other:?} for {client}"),
        }
        raced.push((client, prompt));
    }
    assert_queue_matches_rows(&w);

    // Release the held first turn: every final queued message runs exactly once; removed ones never
    // run, and no prompt is lost or delivered twice.
    release.notify_one();
    w.until("every raced direct message settles", |w| {
        let rows = w
            .core
            .crew_direct_bot_messages(&w.lead, "builder")
            .unwrap()
            .messages;
        rows.iter().all(|row| {
            !matches!(
                row.status,
                DirectBotMessageStatus::Queued | DirectBotMessageStatus::Accepted
            )
        }) && w.core.store.thread(&worker).unwrap().active_run.is_none()
            && w.core
                .crew_bot_drain()
                .snapshot(&w.lead, "builder")
                .is_ok_and(|snapshot| {
                    snapshot.queue_depth == 0 && snapshot.active_task_id.is_none()
                })
    })
    .await;
    let rows = w
        .core
        .crew_direct_bot_messages(&w.lead, "builder")
        .unwrap()
        .messages;
    let sent = w.sent_to(&worker);
    let mut delivered = 0usize;
    for (client, prompt) in &raced {
        let row = rows
            .iter()
            .find(|row| row.client_message_id.as_str() == client.as_str())
            .unwrap_or_else(|| panic!("row {client} vanished"));
        let hits = sent
            .iter()
            .filter(|text| text.contains(prompt.as_str()))
            .count();
        match row.status {
            DirectBotMessageStatus::Delivered => {
                assert_eq!(hits, 1, "delivered prompt {prompt} reaches the worker once");
                delivered += 1;
            }
            DirectBotMessageStatus::Declined => {
                assert_eq!(row.reason.as_deref(), Some("Removed before it started."));
                assert_eq!(hits, 0, "removed prompt {prompt} never reaches the worker");
            }
            other => panic!("raced message {client} ended {other:?}"),
        }
    }
    let final_snapshot = w
        .core
        .crew_bot_drain()
        .snapshot(&w.lead, "builder")
        .unwrap();
    assert_eq!(final_snapshot.queue_depth, 0);
    assert!(final_snapshot.active_task_id.is_none());
    assert_eq!(
        w.core
            .store
            .pending_direct_bot_messages(Some(&w.lead))
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        w.core.store.run_count(&worker).unwrap(),
        1 + delivered as i64
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_deletes_are_idempotent_and_a_later_same_id_retry_recreates_cleanly() {
    let (w, project, _release, _worker) = held_bot().await;
    let initial = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-double-delete", "remove me twice"),
        )
        .await
        .unwrap();
    let id = initial.message.id.clone();
    let old_task = initial.message.task_id.clone().expect("initial queue task");
    let delete_core = w.core.clone();
    let delete_lead = w.lead.clone();
    let delete_id = id.clone();
    let first_delete = tokio::spawn(async move {
        delete_core.crew_remove_direct_bot_message(&delete_lead, "builder", &delete_id)
    });
    let delete_core = w.core.clone();
    let delete_lead = w.lead.clone();
    let delete_id = id.clone();
    let second_delete = tokio::spawn(async move {
        delete_core.crew_remove_direct_bot_message(&delete_lead, "builder", &delete_id)
    });
    let (first, second) = tokio::join!(first_delete, second_delete);
    let first = first.expect("delete task").expect("first delete");
    let second = second.expect("delete task").expect("second delete");
    for reply in [&first, &second] {
        assert_eq!(reply.message.id, id);
        assert_eq!(reply.message.status, DirectBotMessageStatus::Declined);
        assert_eq!(
            reply.message.reason.as_deref(),
            Some("Removed before it started.")
        );
    }
    assert_queue_matches_rows(&w);
    assert_eq!(
        w.core
            .store
            .pending_direct_bot_messages(Some(&w.lead))
            .unwrap()
            .len(),
        0
    );

    // A later retry with the same client id recreates exactly one clean queued row and queue item,
    // then another DELETE removes it again and stays idempotent.
    let retried = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-double-delete", "remove me twice"),
        )
        .await
        .unwrap();
    assert_eq!(retried.message.id, id);
    assert_eq!(retried.message.status, DirectBotMessageStatus::Queued);
    assert_ne!(retried.message.task_id.as_deref(), Some(old_task.as_str()));
    assert_eq!(
        retried.message.queued_text.as_deref(),
        Some("remove me twice")
    );
    assert_queue_matches_rows(&w);
    let removed = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &id)
        .unwrap();
    assert_eq!(removed.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        removed.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    let again = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &id)
        .unwrap();
    assert_eq!(again.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        w.core
            .crew_direct_bot_messages(&w.lead, "builder")
            .unwrap()
            .messages
            .iter()
            .filter(|row| row.client_message_id == "client-double-delete")
            .count(),
        1,
        "the retry never creates a second durable row"
    );
    assert_queue_matches_rows(&w);
}

#[test]
fn removed_row_is_idempotent_across_restart_and_a_same_id_retry_reuses_one_row() {
    let dir = crate::testing::TempDir::new();
    let data = dir.path().join("data");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let store = Arc::new(Store::open(&data.join("orbyn.sqlite3"), "seed").unwrap());
    let project = store
        .add_project(NewProject {
            path: &repo.to_string_lossy(),
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: repo.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    store
        .save_project_crew_profile(
            &ProjectCrewProfile {
                project_id: project.id.clone(),
                state: ProjectCrewProfileState::Ready,
                stale_reasons: Vec::new(),
                default_thread_mode: Some(CrewThreadMode::Team),
                work_mode: CrewWorkMode::Isolated,
                max_parallel_bots: 4,
                turn_budget: 20,
                cleanup_worktrees: true,
                max_depth: 1,
                checks: Vec::new(),
                detected_stack: Vec::new(),
                roster: vec![builder()],
                updated_at: None,
            },
            "test",
        )
        .unwrap();
    let new_message = || NewDirectBotMessage {
        thread_id: &thread.id,
        project_id: &project.id,
        bot_id: "builder",
        client_message_id: "client-restart-removed",
        action: DirectBotAction::Send,
    };
    let (removed, _) = store.begin_direct_bot_message(new_message()).unwrap();
    store
        .set_direct_bot_message(
            &removed.id,
            DirectBotMessageStatus::Declined,
            Some("task-old"),
            None,
            Some("Removed before it started."),
        )
        .unwrap();
    drop(store);

    // Restart: the removed row is durable and a repeated DELETE stays idempotent, with no queue item.
    let mut config = CoreConfig::new(data.clone(), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = crate::Core::open(config).unwrap();
    assert_eq!(
        core.store
            .direct_bot_message(&removed.id)
            .unwrap()
            .unwrap()
            .status,
        DirectBotMessageStatus::Declined
    );
    let again = core
        .crew_remove_direct_bot_message(&thread.id, "builder", &removed.id)
        .unwrap();
    assert_eq!(again.message.id, removed.id);
    assert_eq!(again.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        again.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert!(
        core.store
            .pending_direct_bot_messages(Some(&thread.id))
            .unwrap()
            .is_empty()
    );
    assert!(core.store.list_crew_bot_queue_items().unwrap().is_empty());

    // Retrying the same client id after restart reuses the one durable row, and a removal of that
    // recreated row settles cleanly with no duplicate row or orphan queue entry.
    let (retried, replayed) = core.store.begin_direct_bot_message(new_message()).unwrap();
    assert!(!replayed, "a declined row is reset for an explicit retry");
    assert_eq!(retried.id, removed.id, "one durable row for one client id");
    assert_eq!(retried.status, DirectBotMessageStatus::Queued);
    core.store
        .set_direct_bot_message(
            &retried.id,
            DirectBotMessageStatus::Queued,
            Some("task-retry"),
            None,
            None,
        )
        .unwrap();
    let removed_again = core
        .crew_remove_direct_bot_message(&thread.id, "builder", &removed.id)
        .unwrap();
    assert_eq!(
        removed_again.message.status,
        DirectBotMessageStatus::Declined
    );
    assert_eq!(
        removed_again.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert!(core.store.list_crew_bot_queue_items().unwrap().is_empty());
    assert_eq!(
        core.crew_direct_bot_messages(&thread.id, "builder")
            .unwrap()
            .messages
            .iter()
            .filter(|row| row.client_message_id == "client-restart-removed")
            .count(),
        1
    );
    drop(core);

    // Reopen the durable state: one declined row, no queue rows, and a repeated DELETE is still
    // the same removed record (the restart left no orphan behind).
    let store = Store::open(&data.join("orbyn.sqlite3"), "reopen").unwrap();
    let row = store.direct_bot_message(&removed.id).unwrap().unwrap();
    assert_eq!(row.status, DirectBotMessageStatus::Declined);
    assert_eq!(row.reason.as_deref(), Some("Removed before it started."));
    assert!(store.list_crew_bot_queue_items().unwrap().is_empty());
    assert!(
        store
            .pending_direct_bot_messages(Some(&thread.id))
            .unwrap()
            .is_empty()
    );
    let (reopened, replayed) = store.begin_direct_bot_message(new_message()).unwrap();
    assert!(!replayed);
    assert_eq!(reopened.id, removed.id);
    store
        .set_direct_bot_message(
            &reopened.id,
            DirectBotMessageStatus::Declined,
            None,
            None,
            Some("Removed before it started."),
        )
        .unwrap();
    let count: i64 = rusqlite::Connection::open(data.join("orbyn.sqlite3"))
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM crew_direct_messages WHERE parent_thread_id = ?1 AND client_message_id = ?2",
            rusqlite::params![thread.id, "client-restart-removed"],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 1, "one durable row across restarts and retries");
}
