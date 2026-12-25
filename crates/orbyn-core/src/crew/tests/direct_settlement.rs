//! Direct-message lifecycle hygiene: Stop/Stop All/restart settle queued or accepted rows whose
//! queue item is gone (declined/uncertain with a plain reason) instead of leaving stuck `queued`
//! rows, and a lost persisted queue row is reported as no longer waiting and can be removed.

use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, BotFaceShape, BotQueueItem, CrewBotConfig, CrewBotRole, CrewThreadMode,
    CrewWorkMode, DelegationOrigin, DirectBotAction, DirectBotMessageRequest,
    DirectBotMessageStatus, ProjectCrewProfile, ProjectCrewProfileState,
};

use super::replay::{arc, lighthouse};
use super::support::harness::{Turn, World};
use crate::CoreConfig;
use crate::error::CoreError;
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
        model: "alpha-model".into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    }
}

fn save_profile(w: &World, project: &str, max_parallel_bots: u32) {
    let profile = ProjectCrewProfile {
        project_id: project.to_owned(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        max_parallel_bots,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        roster: vec![builder()],
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    w.core
        .store
        .save_project_crew_profile(&profile, "test")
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

async fn send(w: &World, thread: &str, project: &str, client: &str, text: &str) -> String {
    let sent = w
        .core
        .crew_send_direct_bot_message(thread, "builder", &request(project, client, text))
        .await
        .unwrap();
    sent.message.id
}

async fn wait_status(w: &World, id: &str, status: DirectBotMessageStatus) {
    w.until("the direct message reaches its settled state", |w| {
        w.core
            .store
            .direct_bot_message(id)
            .unwrap()
            .is_some_and(|message| message.status == status)
    })
    .await;
}

fn other_thread(w: &World, project: &str, title: &str) -> String {
    crate::crew::fixtures::thread(
        &w.core,
        crate::crew::fixtures::ThreadSeed::new(project, title, "alpha", &w.repo.to_string_lossy()),
    )
    .id
}

/// Stop All clears every queue and active slot; queued direct messages are declined and an accepted
/// row whose run never confirmed becomes uncertain. A delivered message stays delivered and no
/// pending row (or stale `queued_text`) is left behind for edit/remove to trip over.
#[tokio::test]
async fn stop_all_settles_queued_and_unconfirmed_direct_messages() {
    let w = lighthouse(arc(|turn, _| match turn {
        0 => Turn::Hang,
        _ => Turn::Silent,
    }))
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, 4);

    let first = send(&w, &w.lead, &project, "client-hold", "hold the slot").await;
    w.until("the first message is delivered", |w| {
        w.core
            .store
            .direct_bot_message(&first)
            .unwrap()
            .is_some_and(|message| message.status == DirectBotMessageStatus::Delivered)
    })
    .await;
    let worker = w
        .core
        .store
        .direct_bot_message(&first)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .expect("worker thread");
    w.until("the held run started", |w| {
        w.core.store.thread(&worker).unwrap().active_run.is_some()
    })
    .await;

    let second = send(&w, &w.lead, &project, "client-queued", "waiting behind it").await;
    w.until("the second message waits in the queue", |w| {
        w.core
            .crew_direct_bot_messages(&w.lead, "builder")
            .unwrap()
            .messages
            .iter()
            .any(|message| {
                message.id == second && message.queued_text.as_deref() == Some("waiting behind it")
            })
    })
    .await;

    // An accepted row whose slot was granted but whose run never confirmed is settled as uncertain.
    let (accepted, _) = w
        .core
        .store
        .begin_direct_bot_message(NewDirectBotMessage {
            thread_id: &w.lead,
            project_id: &project,
            bot_id: "builder",
            client_message_id: "client-accepted",
            action: DirectBotAction::Send,
        })
        .unwrap();
    w.core
        .store
        .set_direct_bot_message(
            &accepted.id,
            DirectBotMessageStatus::Accepted,
            Some("task-never-confirmed"),
            None,
            None,
        )
        .unwrap();

    w.core.crew_stop_all_thread_bots(&w.lead).unwrap();
    wait_status(&w, &second, DirectBotMessageStatus::Declined).await;
    wait_status(&w, &accepted.id, DirectBotMessageStatus::Uncertain).await;

    let second_row = w.core.store.direct_bot_message(&second).unwrap().unwrap();
    assert_eq!(
        second_row.reason.as_deref(),
        Some("Stopped all bots before this message started.")
    );
    let accepted_row = w
        .core
        .store
        .direct_bot_message(&accepted.id)
        .unwrap()
        .unwrap();
    assert_eq!(
        accepted_row.reason.as_deref(),
        Some("Stopped all bots before the run was confirmed.")
    );
    // The delivered message keeps its delivery; Stop All does not rewrite history.
    assert_eq!(
        w.core
            .store
            .direct_bot_message(&first)
            .unwrap()
            .unwrap()
            .status,
        DirectBotMessageStatus::Delivered
    );
    // No stuck queued row, no stale queued_text, and no pending row left for edit/remove.
    let listed = w.core.crew_direct_bot_messages(&w.lead, "builder").unwrap();
    assert!(
        listed
            .messages
            .iter()
            .all(|message| message.status != DirectBotMessageStatus::Queued),
        "{listed:?}"
    );
    assert!(
        listed
            .messages
            .iter()
            .all(|message| message.queued_text.is_none()),
        "{listed:?}"
    );
    assert!(
        w.core
            .store
            .pending_direct_bot_messages(Some(&w.lead))
            .unwrap()
            .is_empty()
    );
    // Edit and remove both report a plain settled refusal rather than a lost queue item.
    let edit = w.core.crew_edit_direct_bot_message(
        &w.lead,
        "builder",
        &second,
        &orbyn_contracts::DirectBotMessageEditRequest {
            text: "too late".into(),
        },
    );
    assert!(matches!(edit, Err(CoreError::CrewTaskBusy(_))));
    let remove = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &second);
    assert!(matches!(remove, Err(CoreError::CrewTaskBusy(_))));
}

/// Stop Bot on a session that holds only queued work clears that session's queue; its queued direct
/// messages become declined while another thread's active bot is untouched.
#[tokio::test]
async fn stop_bot_with_only_queued_work_settles_its_threads_messages() {
    let w = lighthouse(arc(|_, _| Turn::Hang)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, 1);
    let other = other_thread(&w, &project, "Other");

    // The first thread's held turn fills the only project slot.
    let active = send(&w, &w.lead, &project, "client-active", "hold the slot").await;
    w.until("the active message is delivered", |w| {
        w.core
            .store
            .direct_bot_message(&active)
            .unwrap()
            .is_some_and(|message| message.status == DirectBotMessageStatus::Delivered)
    })
    .await;
    let waiting = send(
        &w,
        &other,
        &project,
        "client-waiting",
        "queued on the other thread",
    )
    .await;
    w.until("the other thread's message waits", |w| {
        w.core
            .crew_direct_bot_messages(&other, "builder")
            .unwrap()
            .messages
            .iter()
            .any(|message| {
                message.id == waiting && message.status == DirectBotMessageStatus::Queued
            })
    })
    .await;

    // Stop only the other thread's bot: its session is Queued, so the waiting item is dropped.
    w.core.crew_stop_thread_bot(&other, "builder").unwrap();
    wait_status(&w, &waiting, DirectBotMessageStatus::Declined).await;
    let row = w.core.store.direct_bot_message(&waiting).unwrap().unwrap();
    assert_eq!(
        row.reason.as_deref(),
        Some("Stopped before this message started.")
    );
    assert!(row.queued_text.is_none());
    // The first thread's active bot and its delivered message are untouched.
    assert_eq!(
        w.core
            .store
            .direct_bot_message(&active)
            .unwrap()
            .unwrap()
            .status,
        DirectBotMessageStatus::Delivered
    );
    assert!(
        w.core
            .crew_bot_drain()
            .peek_active_item(&w.lead, "builder")
            .is_some(),
        "stopping another thread must not touch the active bot"
    );
    assert!(
        w.core
            .store
            .pending_direct_bot_messages(Some(&other))
            .unwrap()
            .is_empty()
    );
}

/// A queued row whose persisted queue row vanished (a partial removal/crash) is reported as no
/// longer waiting on edit, never as already started, and DELETE settles it as removed instead of
/// leaving a row edit/remove cannot clear.
#[tokio::test]
async fn lost_queue_row_edit_reports_no_longer_waiting_and_remove_clears_it() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, 4);
    let profile = w
        .core
        .store
        .project_crew_profile(&project)
        .unwrap()
        .unwrap();
    let bot = profile.roster[0].clone();
    // Enqueue without a drain kick, then lose the persisted queue row while the in-memory item waits.
    let (task_id, _, _) = w
        .core
        .crew
        .channels
        .dispatch_bot_delegation(&w.lead, &profile, &bot, "waiting prompt", Vec::new(), 0)
        .unwrap();
    let (message, _) = w
        .core
        .store
        .begin_direct_bot_message(NewDirectBotMessage {
            thread_id: &w.lead,
            project_id: &project,
            bot_id: "builder",
            client_message_id: "client-lost-row",
            action: DirectBotAction::Send,
        })
        .unwrap();
    w.core
        .store
        .set_direct_bot_message(
            &message.id,
            DirectBotMessageStatus::Queued,
            Some(&task_id),
            None,
            None,
        )
        .unwrap();
    w.core.store.remove_crew_bot_queue_item(&task_id).unwrap();
    // Lose the in-memory waiting item too, as a partial removal/crash does; only the direct row
    // still claims queued.
    w.core
        .crew_bot_drain()
        .remove_queued_item(&w.lead, "builder", &task_id)
        .unwrap();

    let edit = w.core.crew_edit_direct_bot_message(
        &w.lead,
        "builder",
        &message.id,
        &orbyn_contracts::DirectBotMessageEditRequest {
            text: "edited while lost".into(),
        },
    );
    let Err(CoreError::CrewTaskBusy(reason)) = edit else {
        panic!("a lost queue row must not be editable: {edit:?}");
    };
    assert!(
        reason.contains("no longer waiting in the queue"),
        "{reason}"
    );
    assert!(!reason.contains("already started"), "{reason}");
    // The queue is gone, so the read exposes no waiting prompt; DELETE below still clears the row.
    assert!(
        w.core
            .crew_direct_bot_messages(&w.lead, "builder")
            .unwrap()
            .messages
            .iter()
            .find(|row| row.id == message.id)
            .unwrap()
            .queued_text
            .is_none()
    );

    let removed = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &message.id)
        .unwrap();
    assert_eq!(removed.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        removed.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert!(removed.message.queued_text.is_none());
    assert!(
        w.core
            .crew_bot_drain()
            .peek_queued_item(&w.lead, "builder", &task_id)
            .is_none()
    );
    // Repeating the removal is idempotent on that removed record.
    let again = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &message.id)
        .unwrap();
    assert_eq!(again.message.status, DirectBotMessageStatus::Declined);
}

/// Startup reconciliation after queue rehydration: a lost queued row becomes declined, an accepted
/// row with no active item becomes uncertain, and a row whose persisted queue item survived stays
/// queued with its `queued_text` readable.
#[test]
fn restart_settles_orphaned_queued_and_accepted_direct_messages() {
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
        .enqueue_crew_bot_queue_item(&BotQueueItem {
            task_id: "task-live".into(),
            thread_id: thread.id.clone(),
            project_id: project.id.clone(),
            bot_id: "builder".into(),
            prompt: "survived the restart".into(),
            cursor: 0,
            owned_paths: Vec::new(),
            worktree_path: None,
            is_writer: false,
            depth: 0,
            origin: DelegationOrigin::Human,
            batch_run_id: None,
            provider: None,
            model: None,
            effort: None,
            enqueued_at: "2026-12-16T00:00:00Z".into(),
        })
        .unwrap();
    let seed = |client: &str, task: &str, status: DirectBotMessageStatus| {
        let (message, _) = store
            .begin_direct_bot_message(NewDirectBotMessage {
                thread_id: &thread.id,
                project_id: &project.id,
                bot_id: "builder",
                client_message_id: client,
                action: DirectBotAction::Send,
            })
            .unwrap();
        store
            .set_direct_bot_message(&message.id, status, Some(task), None, None)
            .unwrap();
        message.id
    };
    let live = seed("live", "task-live", DirectBotMessageStatus::Queued);
    let lost = seed("lost", "task-lost", DirectBotMessageStatus::Queued);
    let orphaned = seed(
        "accepted",
        "task-accepted",
        DirectBotMessageStatus::Accepted,
    );
    drop(store);

    let mut config = CoreConfig::new(data, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = crate::Core::open(config).unwrap();

    let live_row = core.store.direct_bot_message(&live).unwrap().unwrap();
    assert_eq!(live_row.status, DirectBotMessageStatus::Queued);
    assert_eq!(
        core.crew_direct_bot_messages(&thread.id, "builder")
            .unwrap()
            .messages
            .iter()
            .find(|row| row.id == live)
            .unwrap()
            .queued_text
            .as_deref(),
        Some("survived the restart")
    );
    let lost_row = core.store.direct_bot_message(&lost).unwrap().unwrap();
    assert_eq!(lost_row.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        lost_row.reason.as_deref(),
        Some("Interrupted before this message started.")
    );
    let no_slot = core.store.direct_bot_message(&orphaned).unwrap().unwrap();
    assert_eq!(no_slot.status, DirectBotMessageStatus::Uncertain);
    assert_eq!(
        no_slot.reason.as_deref(),
        Some("Interrupted before the run was confirmed.")
    );
}
