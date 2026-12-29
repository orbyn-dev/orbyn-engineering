//! Direct human-to-bot messages: no Chief inference turn, one durable message id, real ack states.

use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    DirectBotAction, DirectBotMessageRequest, DirectBotMessageStatus, ProjectCrewProfile,
    ProjectCrewProfileState,
};
use serde_json::json;

use super::replay::{arc, lighthouse};
use crate::crew::tests::support::harness::{Turn, World};

pub(super) fn bot(id: &str, name: &str, role: CrewBotRole, enabled: bool) -> CrewBotConfig {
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
        enabled,
    }
}

pub(super) fn profile(
    project_id: &str,
    state: ProjectCrewProfileState,
    roster: Vec<CrewBotConfig>,
) -> ProjectCrewProfile {
    ProjectCrewProfile {
        project_id: project_id.to_owned(),
        state,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        roster,
        updated_at: None,
        bot_sunglasses: Default::default(),
    }
}

pub(super) fn request(
    project_id: &str,
    client_message_id: &str,
    text: &str,
    action: DirectBotAction,
) -> DirectBotMessageRequest {
    DirectBotMessageRequest {
        project_id: project_id.to_owned(),
        client_message_id: client_message_id.to_owned(),
        text: text.to_owned(),
        action,
        reply_to_task_id: None,
        attachment_ids: Vec::new(),
    }
}

fn save_roster(w: &World, project_id: &str, state: ProjectCrewProfileState, builder_enabled: bool) {
    w.core
        .store
        .save_project_crew_profile(
            &profile(
                project_id,
                state,
                vec![
                    bot("builder", "Builder", CrewBotRole::Builder, builder_enabled),
                    bot("reviewer", "Reviewer", CrewBotRole::Reviewer, true),
                ],
            ),
            "test",
        )
        .unwrap();
}

pub(super) async fn wait_delivered(w: &World, id: &str) {
    w.until("the direct message is delivered", |w| {
        w.core
            .store
            .direct_bot_message(id)
            .unwrap()
            .is_some_and(|message| message.status == DirectBotMessageStatus::Delivered)
    })
    .await;
}

pub(super) async fn wait_turn_ended(w: &World, worker: &str) {
    w.until("the bot turn ends", |w| {
        w.core.store.thread(worker).unwrap().active_run.is_none()
            && w.core
                .store
                .thread(worker)
                .unwrap()
                .last_run_state
                .is_some()
    })
    .await;
}

#[tokio::test]
async fn a_direct_send_starts_only_that_bot_without_a_chief_run_and_replays_one_durable_id() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project, ProjectCrewProfileState::Ready, true);
    assert_eq!(w.core.store.run_count(&w.lead).unwrap(), 0);

    let req = request(
        &project,
        "client-lighthouse-1",
        "Please continue the Lighthouse controls checklist.",
        DirectBotAction::Send,
    );
    let sent = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert!(!sent.replayed);
    assert_eq!(sent.message.status, DirectBotMessageStatus::Queued);
    let task_id = sent
        .message
        .task_id
        .clone()
        .expect("the queue item has a task id");
    assert!(sent.delegated_bots.iter().any(|b| b.bot_id == "builder"));
    let id = sent.message.id.clone();

    // Replaying the same client id returns the same durable message and never dispatches twice.
    let replayed = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert!(replayed.replayed);
    assert_eq!(replayed.message.id, id);
    assert_eq!(replayed.message.task_id.as_deref(), Some(task_id.as_str()));

    // Accepted and delivered come from the real bot-session acknowledgments.
    wait_delivered(&w, &id).await;
    let delivered = w.core.store.direct_bot_message(&id).unwrap().unwrap();
    let worker = delivered
        .worker_thread_id
        .clone()
        .expect("delivery names the worker session");
    assert_eq!(delivered.task_id.as_deref(), Some(task_id.as_str()));
    let child = w.core.store.thread(&worker).unwrap();
    assert_eq!(child.title, "Crew @builder");
    assert_eq!(
        child
            .lifecycle
            .as_ref()
            .and_then(|l| l.parent_thread_id.as_deref()),
        Some(w.lead.as_str())
    );
    assert_eq!(w.core.store.run_count(&worker).unwrap(), 1);
    wait_turn_ended(&w, &worker).await;

    // No Chief turn and nothing from the direct message entered the parent transcript.
    assert_eq!(
        w.core.store.run_count(&w.lead).unwrap(),
        0,
        "a direct message never starts a Chief inference turn"
    );
    let parent_events = w.core.store.events_after(&w.lead, 0, 500).unwrap();
    assert!(
        parent_events
            .iter()
            .all(|row| { !format!("{:?}", row.event).contains("Lighthouse controls checklist") })
    );
    // The worker run carries the message, so it stays in the bot's own conversation.
    assert!(
        !w.core
            .store
            .events_after(&worker, 0, 500)
            .unwrap()
            .is_empty()
    );

    // The thread-scoped bot list and message list agree on the durable record.
    let snapshot = w.core.crew_thread_bots(&w.lead).unwrap();
    assert!(
        snapshot.bots.iter().any(
            |b| b.bot_id == "builder" && b.worker_thread_id.as_deref() == Some(worker.as_str())
        )
    );
    let listed = w.core.crew_direct_bot_messages(&w.lead, "builder").unwrap();
    assert_eq!(listed.messages.len(), 1);
    assert_eq!(listed.messages[0].id, id);
    assert_eq!(listed.messages[0].status, DirectBotMessageStatus::Delivered);
}

#[tokio::test]
async fn declined_messages_keep_the_draft_and_retry_with_one_durable_id() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    // Unconfigured setup declines the message, without rerouting it to the Chief or starting anything.
    save_roster(&w, &project, ProjectCrewProfileState::Unconfigured, true);
    let req = request(
        &project,
        "client-lighthouse-retry",
        "Please fix the shared controls.",
        DirectBotAction::Send,
    );
    let declined = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert_eq!(declined.message.status, DirectBotMessageStatus::Declined);
    assert!(
        declined
            .message
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("setup is not ready"))
    );
    assert!(declined.message.task_id.is_none());
    let id = declined.message.id.clone();
    assert_eq!(w.core.store.run_count(&w.lead).unwrap(), 0);
    assert!(w.core.store.child_threads(&w.lead).unwrap().is_empty());

    // A disabled bot declines too; the retry keeps the same durable message id.
    save_roster(&w, &project, ProjectCrewProfileState::Ready, false);
    let disabled = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert!(
        !disabled.replayed,
        "a declined record is retried, not replayed"
    );
    assert_eq!(disabled.message.id, id);
    assert_eq!(disabled.message.status, DirectBotMessageStatus::Declined);
    assert!(
        disabled
            .message
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("disabled"))
    );

    // Once the bot is enabled the same retry dispatches and reaches delivered under the same id.
    save_roster(&w, &project, ProjectCrewProfileState::Ready, true);
    let queued = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert!(!queued.replayed);
    assert_eq!(queued.message.id, id);
    assert_eq!(queued.message.status, DirectBotMessageStatus::Queued);
    wait_delivered(&w, &id).await;
    assert_eq!(w.core.store.run_count(&w.lead).unwrap(), 0);
}

#[tokio::test]
async fn steer_and_continue_are_explicit_and_never_substituted_or_rerouted() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project, ProjectCrewProfileState::Ready, true);

    // Steering a bot with no running turn declines; it is never silently queued.
    let steer = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-steer-none",
                "Change the controls now.",
                DirectBotAction::Steer,
            ),
        )
        .await
        .unwrap();
    assert_eq!(steer.message.status, DirectBotMessageStatus::Declined);
    assert!(
        steer
            .message
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("no running turn"))
    );
    assert!(w.core.store.child_threads(&w.lead).unwrap().is_empty());

    // Continuing a bot that never ran declines; nothing is redirected elsewhere.
    let cont = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-continue-none",
                "Carry on.",
                DirectBotAction::Continue,
            ),
        )
        .await
        .unwrap();
    assert_eq!(cont.message.status, DirectBotMessageStatus::Declined);
    assert!(
        cont.message
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("no eligible session"))
    );
    assert!(w.core.store.child_threads(&w.lead).unwrap().is_empty());

    // A first direct message starts the session; an explicit Continue reuses that same session.
    let first = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-first",
                "Own the shared controls.",
                DirectBotAction::Send,
            ),
        )
        .await
        .unwrap();
    let first_id = first.message.id.clone();
    wait_delivered(&w, &first_id).await;
    let worker = w
        .core
        .store
        .direct_bot_message(&first_id)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .unwrap();
    wait_turn_ended(&w, &worker).await;
    let runs_before = w.core.store.run_count(&worker).unwrap();

    let continued = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-continue-1",
                "Continue with the review notes.",
                DirectBotAction::Continue,
            ),
        )
        .await
        .unwrap();
    assert!(!continued.replayed);
    let cont_id = continued.message.id.clone();
    wait_delivered(&w, &cont_id).await;
    let second_worker = w
        .core
        .store
        .direct_bot_message(&cont_id)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .unwrap();
    assert_eq!(
        second_worker, worker,
        "Continue reuses the same eligible session"
    );
    assert_eq!(
        w.core.store.child_threads(&w.lead).unwrap(),
        vec![worker.clone()],
        "no replacement session was created"
    );
    wait_turn_ended(&w, &worker).await;
    assert_eq!(w.core.store.run_count(&worker).unwrap(), runs_before + 1);
    assert_eq!(w.core.store.run_count(&w.lead).unwrap(), 0);

    // Replaying the continue returns the same durable message and runs nothing again.
    let replay = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-continue-1",
                "Continue with the review notes.",
                DirectBotAction::Continue,
            ),
        )
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.message.id, cont_id);
    assert_eq!(w.core.store.run_count(&worker).unwrap(), runs_before + 1);
}

#[tokio::test]
async fn direct_messages_reject_unknown_targets_and_authority_overrides() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project, ProjectCrewProfileState::Ready, true);

    let unknown = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "ghost",
            &request(&project, "client-ghost", "Hello.", DirectBotAction::Send),
        )
        .await;
    assert!(matches!(unknown, Err(crate::error::CoreError::Invalid(_))));

    // A message cannot name a permission, model or lease override: the wire request refuses it.
    let overridden = serde_json::from_value::<DirectBotMessageRequest>(json!({
        "project_id": project,
        "client_message_id": "client-override",
        "text": "Hello.",
        "permission_mode": "full_access"
    }));
    assert!(
        overridden.is_err(),
        "unknown fields are refused at the wire boundary"
    );

    // Another project's thread refuses the message before any record or dispatch.
    let other_project = w.core.new_project("other", false, None).await.unwrap();
    let mismatch = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &other_project.id,
                "client-mismatch",
                "Hello.",
                DirectBotAction::Send,
            ),
        )
        .await;
    assert!(matches!(mismatch, Err(crate::error::CoreError::Invalid(_))));

    // An attachment not owned by this thread is refused; a known one is declined explicitly.
    let mut with_attachment = request(
        &project,
        "client-attach",
        "See attached.",
        DirectBotAction::Send,
    );
    with_attachment.attachment_ids = vec!["not-an-attachment".into()];
    let refused = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &with_attachment)
        .await;
    assert!(matches!(refused, Err(crate::error::CoreError::Invalid(_))));
    assert!(
        w.core
            .store
            .direct_bot_messages(&w.lead, "builder", 100)
            .unwrap()
            .is_empty()
    );

    // A task-specific reply is refused explicitly rather than silently ignored.
    let mut reply = request(
        &project,
        "client-reply",
        "Reply to the task.",
        DirectBotAction::Send,
    );
    reply.reply_to_task_id = Some("task-any".into());
    let refused_reply = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &reply)
        .await;
    assert!(matches!(
        refused_reply,
        Err(crate::error::CoreError::Invalid(_))
    ));

    // Nothing above started a Chief turn or a bot session.
    assert_eq!(w.core.store.run_count(&w.lead).unwrap(), 0);
    assert!(w.core.store.child_threads(&w.lead).unwrap().is_empty());
}
