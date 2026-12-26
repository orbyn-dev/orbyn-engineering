//! Queued direct messages: editing the prompt or removing the waiting item before it starts,
//! refusing anything already started, and keeping another thread's queue apart.

use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    DirectBotAction, DirectBotMessageEditRequest, DirectBotMessageRequest, DirectBotMessageStatus,
    ProjectCrewProfile, ProjectCrewProfileState,
};

use super::replay::{arc, lighthouse};
use super::support::harness::{Turn, World, report};
use crate::error::CoreError;

fn bot(id: &str, name: &str, role: CrewBotRole) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: id.to_owned(),
        name: name.to_owned(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".to_owned(),
        provider: "alpha".to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    }
}

fn save_roster(w: &World, project: &str, max_parallel_bots: u32) {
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
        roster: vec![
            bot("builder", "Builder", CrewBotRole::Builder),
            bot("reviewer", "Reviewer", CrewBotRole::Reviewer),
        ],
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

fn edit(text: &str) -> DirectBotMessageEditRequest {
    DirectBotMessageEditRequest {
        text: text.to_owned(),
    }
}

pub(super) fn other_thread(w: &World, project: &str, title: &str) -> String {
    crate::crew::fixtures::thread(
        &w.core,
        crate::crew::fixtures::ThreadSeed::new(project, title, "alpha", &w.repo.to_string_lossy()),
    )
    .id
}

async fn wait_delivered(w: &World, id: &str) {
    w.until("the direct message is delivered", |w| {
        w.core
            .store
            .direct_bot_message(id)
            .unwrap()
            .is_some_and(|message| message.status == DirectBotMessageStatus::Delivered)
    })
    .await;
}

async fn wait_turn_ended(w: &World, worker: &str) {
    w.until("the bot turn ends", |w| {
        let thread = w.core.store.thread(worker).unwrap();
        thread.active_run.is_none() && thread.last_run_state.is_some()
    })
    .await;
}

fn queued_text(w: &World, thread: &str, bot_id: &str, id: &str) -> Option<String> {
    w.core
        .crew_direct_bot_messages(thread, bot_id)
        .unwrap()
        .messages
        .into_iter()
        .find(|message| message.id == id)
        .and_then(|message| message.queued_text)
}

#[tokio::test]
async fn queued_prompt_can_be_edited_and_the_worker_receives_the_edited_text() {
    let release = Arc::new(tokio::sync::Notify::new());
    let held = release.clone();
    let w = lighthouse(arc(move |turn, _| match turn {
        0 => Turn::Linger(report("held first turn"), held.clone()),
        _ => Turn::Silent,
    }))
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project, 4);

    let first = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-first", "hold the first turn"),
        )
        .await
        .unwrap();
    wait_delivered(&w, &first.message.id).await;
    let worker = w
        .core
        .store
        .direct_bot_message(&first.message.id)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .expect("the held turn has a worker thread");

    // The second message waits behind the held turn and exposes its queue prompt as queued_text.
    let second = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-second", "original second prompt"),
        )
        .await
        .unwrap();
    assert_eq!(second.message.status, DirectBotMessageStatus::Queued);
    assert_eq!(
        second.message.queued_text.as_deref(),
        Some("original second prompt")
    );
    let task_id = second.message.task_id.clone().expect("a queue task id");
    assert_eq!(
        queued_text(&w, &w.lead, "builder", &second.message.id).as_deref(),
        Some("original second prompt")
    );

    // Editing replaces the waiting prompt and keeps the same durable task id.
    let edited = w
        .core
        .crew_edit_direct_bot_message(
            &w.lead,
            "builder",
            &second.message.id,
            &edit("edited second prompt"),
        )
        .unwrap();
    assert_eq!(edited.message.status, DirectBotMessageStatus::Queued);
    assert_eq!(
        edited.message.queued_text.as_deref(),
        Some("edited second prompt")
    );
    assert_eq!(edited.message.task_id.as_deref(), Some(task_id.as_str()));
    assert!(!edited.replayed);
    assert!(
        edited
            .delegated_bots
            .iter()
            .any(|bot| bot.bot_id == "builder" && bot.queue_depth == 1),
        "the queue depth still counts the edited item: {:?}",
        edited.delegated_bots
    );
    assert_eq!(
        queued_text(&w, &w.lead, "builder", &second.message.id).as_deref(),
        Some("edited second prompt")
    );

    // Another bot's message, another thread's message and an unknown id are refused as unknown.
    let wrong_bot = w.core.crew_edit_direct_bot_message(
        &w.lead,
        "reviewer",
        &second.message.id,
        &edit("wrong bot"),
    );
    assert!(matches!(wrong_bot, Err(CoreError::NotFound(_))));
    let other = other_thread(&w, &project, "Other");
    let wrong_thread = w.core.crew_edit_direct_bot_message(
        &other,
        "builder",
        &second.message.id,
        &edit("wrong thread"),
    );
    assert!(matches!(wrong_thread, Err(CoreError::NotFound(_))));
    let unknown = w.core.crew_edit_direct_bot_message(
        &w.lead,
        "builder",
        "missing-message",
        &edit("unknown"),
    );
    assert!(matches!(unknown, Err(CoreError::NotFound(_))));
    // The already-started first message is refused with a plain 409, and the queued prompt stays edited.
    let started = w.core.crew_edit_direct_bot_message(
        &w.lead,
        "builder",
        &first.message.id,
        &edit("too late"),
    );
    assert!(matches!(started, Err(CoreError::CrewTaskBusy(_))));
    assert_eq!(
        queued_text(&w, &w.lead, "builder", &second.message.id).as_deref(),
        Some("edited second prompt")
    );

    // Release the held turn: the item starts with the edited prompt, never the replaced one.
    release.notify_one();
    wait_delivered(&w, &second.message.id).await;
    let delivered = w
        .core
        .store
        .direct_bot_message(&second.message.id)
        .unwrap()
        .unwrap();
    assert_eq!(delivered.status, DirectBotMessageStatus::Delivered);
    assert_eq!(delivered.queued_text, None);
    assert_eq!(delivered.worker_thread_id.as_deref(), Some(worker.as_str()));
    assert_eq!(
        queued_text(&w, &w.lead, "builder", &second.message.id),
        None,
        "a delivered row exposes no queued prompt"
    );
    w.until("the edited prompt reaches the worker", |w| {
        w.sent_to(&worker)
            .iter()
            .any(|text| text.contains("edited second prompt"))
    })
    .await;
    let sent = w.sent_to(&worker);
    assert!(
        sent.iter()
            .all(|text| !text.contains("original second prompt")),
        "the replaced prompt must never reach the worker: {sent:?}"
    );
    wait_turn_ended(&w, &worker).await;
    assert_eq!(w.core.store.run_count(&worker).unwrap(), 2);

    // Once delivered, editing is refused and nothing is revived.
    let late = w.core.crew_edit_direct_bot_message(
        &w.lead,
        "builder",
        &second.message.id,
        &edit("after delivery"),
    );
    assert!(matches!(late, Err(CoreError::CrewTaskBusy(_))));
}

#[tokio::test]
async fn removing_a_queued_message_declines_it_idempotently_and_never_starts_it() {
    let release = Arc::new(tokio::sync::Notify::new());
    let held = release.clone();
    let w = lighthouse(arc(move |turn, _| match turn {
        0 => Turn::Linger(report("held first turn"), held.clone()),
        _ => Turn::Silent,
    }))
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project, 4);

    let first = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-first", "hold the first turn"),
        )
        .await
        .unwrap();
    wait_delivered(&w, &first.message.id).await;
    let worker = w
        .core
        .store
        .direct_bot_message(&first.message.id)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .expect("the held turn has a worker thread");
    let second = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-second", "remove before start"),
        )
        .await
        .unwrap();
    let task_id = second.message.task_id.clone().expect("a queue task id");
    assert_eq!(
        queued_text(&w, &w.lead, "builder", &second.message.id).as_deref(),
        Some("remove before start")
    );

    // Removing the waiting item declines the message with the plain reason, never delivered.
    let removed = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &second.message.id)
        .unwrap();
    assert_eq!(removed.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        removed.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert_eq!(removed.message.queued_text, None);
    assert_eq!(removed.message.task_id.as_deref(), Some(task_id.as_str()));
    assert!(!removed.replayed);
    assert!(
        removed
            .delegated_bots
            .iter()
            .any(|bot| bot.bot_id == "builder" && bot.queue_depth == 0),
        "the removed item leaves the queue depth at zero: {:?}",
        removed.delegated_bots
    );
    assert!(
        w.core
            .crew_bot_drain()
            .peek_queued_item(&w.lead, "builder", &task_id)
            .is_none()
    );
    assert_eq!(
        queued_text(&w, &w.lead, "builder", &second.message.id),
        None
    );

    // Repeating the removal is idempotent on that removed record: same declined row, no error.
    let again = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &second.message.id)
        .unwrap();
    assert_eq!(again.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        again.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert!(!again.replayed);

    // The started first message cannot be removed; unknown, other-bot and other-thread ids are 404.
    let started = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &first.message.id);
    assert!(matches!(started, Err(CoreError::CrewTaskBusy(_))));
    let wrong_bot = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "reviewer", &second.message.id);
    assert!(matches!(wrong_bot, Err(CoreError::NotFound(_))));
    let other = other_thread(&w, &project, "Other");
    let wrong_thread = w
        .core
        .crew_remove_direct_bot_message(&other, "builder", &second.message.id);
    assert!(matches!(wrong_thread, Err(CoreError::NotFound(_))));
    let unknown = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", "missing-message");
    assert!(matches!(unknown, Err(CoreError::NotFound(_))));

    // Releasing the held turn starts nothing else: the removed item never reaches a worker.
    release.notify_one();
    wait_turn_ended(&w, &worker).await;
    w.until("the queue stays empty", |w| {
        w.core.store.thread(&worker).unwrap().active_run.is_none()
            && w.core.store.run_count(&worker).unwrap() == 1
    })
    .await;
    let sent = w.sent_to(&worker);
    assert!(
        sent.iter()
            .all(|text| !text.contains("remove before start")),
        "a removed queued prompt must never reach the worker: {sent:?}"
    );
    assert_eq!(
        w.core
            .store
            .direct_bot_message(&second.message.id)
            .unwrap()
            .unwrap()
            .status,
        DirectBotMessageStatus::Declined
    );
}

#[tokio::test]
async fn a_queued_edit_or_removal_leaves_another_threads_queue_alone() {
    let w = lighthouse(arc(|_, _| Turn::Hang)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project, 1);
    let other = other_thread(&w, &project, "Other");

    // The first held turn fills the project's only slot; follow-ups on both threads wait.
    let first = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-a1", "hold thread A"),
        )
        .await
        .unwrap();
    wait_delivered(&w, &first.message.id).await;
    let queued_a = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-a2", "thread A queued"),
        )
        .await
        .unwrap();
    let queued_b = w
        .core
        .crew_send_direct_bot_message(
            &other,
            "builder",
            &request(&project, "client-b1", "thread B queued"),
        )
        .await
        .unwrap();
    assert_eq!(queued_a.message.status, DirectBotMessageStatus::Queued);
    assert_eq!(queued_b.message.status, DirectBotMessageStatus::Queued);
    assert_eq!(
        queued_a.message.queued_text.as_deref(),
        Some("thread A queued")
    );
    assert_eq!(
        queued_b.message.queued_text.as_deref(),
        Some("thread B queued")
    );

    // Editing thread B's queued prompt leaves thread A's prompt untouched.
    w.core
        .crew_edit_direct_bot_message(
            &other,
            "builder",
            &queued_b.message.id,
            &edit("thread B edited"),
        )
        .unwrap();
    assert_eq!(
        queued_text(&w, &other, "builder", &queued_b.message.id).as_deref(),
        Some("thread B edited")
    );
    assert_eq!(
        queued_text(&w, &w.lead, "builder", &queued_a.message.id).as_deref(),
        Some("thread A queued")
    );

    // Removing thread A's queued item leaves thread B's edited item waiting and the active task intact.
    let removed = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &queued_a.message.id)
        .unwrap();
    assert_eq!(removed.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        queued_text(&w, &other, "builder", &queued_b.message.id).as_deref(),
        Some("thread B edited")
    );
    let task_b = queued_b.message.task_id.clone().expect("a queue task id");
    assert_eq!(
        w.core
            .crew_bot_drain()
            .peek_queued_item(&other, "builder", &task_b)
            .unwrap()
            .prompt,
        "thread B edited"
    );
    assert!(
        w.core
            .crew_bot_drain()
            .peek_queued_item(
                &w.lead,
                "builder",
                queued_a.message.task_id.as_deref().unwrap()
            )
            .is_none()
    );
    let task_a = first.message.task_id.clone().expect("an active task id");
    assert_eq!(
        w.core
            .crew_bot_drain()
            .peek_active_item(&w.lead, "builder")
            .unwrap()
            .task_id,
        task_a,
        "removing a queued item never touches the running task"
    );

    // Removing thread B's queued item works too and leaves thread A's active task alone.
    let removed_b = w
        .core
        .crew_remove_direct_bot_message(&other, "builder", &queued_b.message.id)
        .unwrap();
    assert_eq!(removed_b.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        w.core
            .crew_bot_drain()
            .peek_active_item(&w.lead, "builder")
            .unwrap()
            .task_id,
        task_a
    );
}

#[tokio::test]
async fn removing_a_snapshot_blocks_delayed_retries_even_after_cleanup() {
    use orbyn_contracts::{
        AttachmentSource, DIRECT_REMOVED_BEFORE_START_REASON, DirectAttachmentKind,
        DirectBotAttachment,
    };
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project, 4);
    let image = w
        .core
        .add_attachment(&w.lead, "shot.png", "image/png", b"png")
        .unwrap();
    w.core
        .set_attachment_source(
            &image.id,
            AttachmentSource::SnapShot {
                captured_at: "2026-11-22T10:00:00Z".into(),
                app_name: "Browser".into(),
                window_title: "Example".into(),
                app_id: None,
                accessible_text: None,
            },
        )
        .unwrap();
    let request = || crate::store::NewDirectBotMessage {
        thread_id: &w.lead,
        project_id: &project,
        bot_id: "builder",
        client_message_id: "removed-snapshot",
        action: DirectBotAction::Send,
    };
    let store = &w.core.store;
    let (msg, _) = store
        .begin_direct_bot_message_with_attachments(
            request(),
            &[DirectBotAttachment {
                id: image.id.clone(),
                name: image.name,
                mime: image.mime,
                kind: DirectAttachmentKind::Image,
                size: image.size,
            }],
        )
        .unwrap();
    store
        .set_direct_bot_message(
            &msg.id,
            DirectBotMessageStatus::Declined,
            None,
            None,
            Some(DIRECT_REMOVED_BEFORE_START_REASON),
        )
        .unwrap();
    w.core.remove_attachment(&image.id).unwrap();
    let (receipt, replayed) = store.begin_direct_bot_message(request()).unwrap();
    assert!(replayed);
    assert_eq!(receipt.id, msg.id);
    assert_eq!(receipt.status, DirectBotMessageStatus::Declined);
    assert_eq!(store.pending_direct_bot_messages_count(&w.lead).unwrap(), 0);
}
