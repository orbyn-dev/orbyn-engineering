//! R16 structured direct-message failure codes: one stable `reason_code` on the three known
//! terminal failure cases, derived from the durable status+reason (no migration), absent for
//! free-form acquire/setup failures, stop/archive/restart settlements and legacy rows without a
//! known reason. Visible reason text and statuses never change.

use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    DirectBotAction, DirectBotMessage, DirectBotMessageEditRequest, DirectBotMessageRequest,
    DirectBotMessageStatus, ProjectCrewProfile, ProjectCrewProfileState, SELECTION_RECORD_VERSION,
    SelectionRecord,
};

use serde_json::json;
use tokio::sync::Notify;

use super::replay::{arc, board, lighthouse};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::support::harness::{Turn, World};

fn builder(enabled: bool) -> CrewBotConfig {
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
        enabled,
    }
}

fn save_profile(w: &World, project: &str, enabled: bool) {
    let profile = ProjectCrewProfile {
        project_id: project.to_owned(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        max_parallel_bots: 1,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        roster: vec![builder(enabled)],
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    w.core
        .store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
}

fn request(
    project: &str,
    client: &str,
    text: &str,
    action: DirectBotAction,
) -> DirectBotMessageRequest {
    DirectBotMessageRequest {
        project_id: project.to_owned(),
        client_message_id: client.to_owned(),
        text: text.to_owned(),
        action,
        reply_to_task_id: None,
        attachment_ids: Vec::new(),
    }
}

fn record(model: &str) -> SelectionRecord {
    SelectionRecord {
        version: SELECTION_RECORD_VERSION,
        provider: "alpha".into(),
        model: model.into(),
        effort: None,
        options: BTreeMap::new(),
        identity: None,
        legacy_original: None,
    }
}

fn history_row(w: &World, id: &str) -> DirectBotMessage {
    w.core
        .crew_direct_bot_messages(&w.lead, "builder")
        .unwrap()
        .messages
        .into_iter()
        .find(|row| row.id == id)
        .expect("message in history")
}

async fn wait_status(w: &World, id: &str, wanted: DirectBotMessageStatus) {
    w.until("the direct message reaches its expected state", |w| {
        w.core
            .store
            .direct_bot_message(id)
            .unwrap()
            .is_some_and(|message| message.status == wanted)
    })
    .await;
}

#[tokio::test]
async fn dispatch_failure_sets_not_dispatched_code_and_keeps_the_free_form_reason() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;

    // A disabled bot declines early with a free-form reason: no code.
    save_profile(&w, &project, false);
    let disabled = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-disabled", "hello", DirectBotAction::Send),
        )
        .await
        .unwrap();
    assert_eq!(disabled.message.status, DirectBotMessageStatus::Declined);
    assert!(
        disabled
            .message
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("disabled"))
    );
    assert_eq!(disabled.message.reason_code, None);
    assert_eq!(history_row(&w, &disabled.message.id).reason_code, None);

    // A claimed goal owns dispatch: the send fails inside dispatch, keeping the same reason text.
    save_profile(&w, &project, true);
    w.core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    let req = request(
        &project,
        "client-dispatch-fail",
        "please run",
        DirectBotAction::Send,
    );
    let failed = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert_eq!(failed.message.status, DirectBotMessageStatus::Declined);
    let reason = failed
        .message
        .reason
        .clone()
        .expect("free-form reason kept");
    assert!(
        reason.starts_with("The message was not dispatched: "),
        "{reason}"
    );
    assert!(reason.contains("Stop or finish this goal"), "{reason}");
    assert_eq!(
        failed.message.reason_code.as_deref(),
        Some("not_dispatched")
    );
    assert!(failed.message.task_id.is_none());

    // The durable/raw read and the history read both carry the code and the unchanged reason.
    let stored = w
        .core
        .store
        .direct_bot_message(&failed.message.id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, DirectBotMessageStatus::Declined);
    assert_eq!(stored.reason.as_deref(), Some(reason.as_str()));
    assert_eq!(stored.reason_code.as_deref(), Some("not_dispatched"));
    let history = history_row(&w, &failed.message.id);
    assert_eq!(history.status, DirectBotMessageStatus::Declined);
    assert_eq!(history.reason.as_deref(), Some(reason.as_str()));
    assert_eq!(history.reason_code.as_deref(), Some("not_dispatched"));

    // A declined retry reuses the durable id and keeps the code; nothing ran.
    let retry = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert!(
        !retry.replayed,
        "a declined record is retried, not replayed"
    );
    assert_eq!(retry.message.id, failed.message.id);
    assert_eq!(retry.message.reason_code.as_deref(), Some("not_dispatched"));
    assert_eq!(w.core.store.run_count(&w.lead).unwrap(), 0);
    assert!(w.core.store.child_threads(&w.lead).unwrap().is_empty());
    assert_eq!(
        w.core
            .crew_direct_bot_messages(&w.lead, "builder")
            .unwrap()
            .messages
            .iter()
            .filter(|row| row.id == failed.message.id)
            .count(),
        1
    );
}

#[tokio::test]
async fn removed_message_sets_removed_code_while_edit_replay_and_retry_keep_absence() {
    let w = lighthouse(arc(|turn, _| match turn {
        0 => Turn::Hang,
        _ => Turn::Silent,
    }))
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, true);

    // Hold the bot with one running turn so the next message waits in the FIFO.
    let first = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-hold",
                "hold the slot",
                DirectBotAction::Send,
            ),
        )
        .await
        .unwrap();
    assert_eq!(first.message.reason_code, None);
    wait_status(&w, &first.message.id, DirectBotMessageStatus::Delivered).await;
    let worker = w
        .core
        .store
        .direct_bot_message(&first.message.id)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .expect("worker thread");
    w.until("the held run started", |w| {
        w.core.store.thread(&worker).unwrap().active_run.is_some()
    })
    .await;

    let req = request(
        &project,
        "client-remove",
        "waiting prompt",
        DirectBotAction::Queue,
    );
    let queued = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert_eq!(queued.message.status, DirectBotMessageStatus::Queued);
    assert_eq!(queued.message.reason_code, None);
    w.until("the second message waits in the queue", |w| {
        w.core
            .crew_direct_bot_messages(&w.lead, "builder")
            .unwrap()
            .messages
            .iter()
            .any(|row| {
                row.id == queued.message.id && row.queued_text.as_deref() == Some("waiting prompt")
            })
    })
    .await;

    // Editing a waiting message keeps it waiting and sets no code.
    let edited = w
        .core
        .crew_edit_direct_bot_message(
            &w.lead,
            "builder",
            &queued.message.id,
            &DirectBotMessageEditRequest {
                text: "edited waiting prompt".into(),
            },
        )
        .unwrap();
    assert_eq!(edited.message.status, DirectBotMessageStatus::Queued);
    assert_eq!(
        edited.message.queued_text.as_deref(),
        Some("edited waiting prompt")
    );
    assert_eq!(edited.message.reason_code, None);
    assert_eq!(edited.message.reason, None);

    // Replaying the same client id returns the queued row as-is: still no code.
    let replay = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.message.id, queued.message.id);
    assert_eq!(replay.message.status, DirectBotMessageStatus::Queued);
    assert_eq!(replay.message.reason_code, None);
    assert_eq!(
        replay.message.queued_text.as_deref(),
        Some("edited waiting prompt")
    );

    // Removing sets the unchanged copy and the stable code; repeating is idempotent.
    let removed = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &queued.message.id)
        .unwrap();
    assert_eq!(removed.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        removed.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert_eq!(
        removed.message.reason_code.as_deref(),
        Some("removed_before_start")
    );
    assert_eq!(removed.message.queued_text, None);
    let again = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &queued.message.id)
        .unwrap();
    assert_eq!(again.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        again.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert_eq!(
        again.message.reason_code.as_deref(),
        Some("removed_before_start")
    );
    let history = history_row(&w, &queued.message.id);
    assert_eq!(history.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        history.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert_eq!(history.reason_code.as_deref(), Some("removed_before_start"));

    // A retry with the same client id resets the declined record: queued again, reason/code clear.
    let retry = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-remove",
                "retry after removal",
                DirectBotAction::Queue,
            ),
        )
        .await
        .unwrap();
    assert!(!retry.replayed);
    assert_eq!(retry.message.id, queued.message.id);
    assert_eq!(retry.message.status, DirectBotMessageStatus::Queued);
    assert_eq!(retry.message.reason, None);
    assert_eq!(retry.message.reason_code, None);
    assert_eq!(
        retry.message.queued_text.as_deref(),
        Some("retry after removal")
    );
    let history = history_row(&w, &queued.message.id);
    assert_eq!(history.status, DirectBotMessageStatus::Queued);
    assert_eq!(history.reason_code, None);
}

#[tokio::test]
async fn unconfirmed_admission_sets_run_unconfirmed_code_and_replay_preserves_it() {
    // One slot: the first turn reports and stays open so the second message waits in the FIFO.
    // Dispatch of the second message happens before any goal exists (so dispatch succeeds), then a
    // goal is created before that message is admitted to its run: launch refuses to start unclaimed
    // work during a Crew goal, so admission is not confirmed and the row becomes uncertain.
    let release = Arc::new(Notify::new());
    let held = release.clone();
    let w = lighthouse(arc(move |turn, _| match turn {
        0 => Turn::Linger(json!({ "summary": "held open" }), held.clone()),
        _ => Turn::Silent,
    }))
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, true);

    let first = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-hold-admission",
                "hold",
                DirectBotAction::Send,
            ),
        )
        .await
        .unwrap();
    wait_status(&w, &first.message.id, DirectBotMessageStatus::Delivered).await;
    let worker = w
        .core
        .store
        .direct_bot_message(&first.message.id)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .expect("worker thread");
    w.until("the held run is active", |w| {
        w.core.store.thread(&worker).unwrap().active_run.is_some()
    })
    .await;

    let req = request(
        &project,
        "client-unconfirmed",
        "run once",
        DirectBotAction::Send,
    );
    let sent = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert_eq!(sent.message.status, DirectBotMessageStatus::Queued);
    assert_eq!(sent.message.reason_code, None);
    w.until("the second message waits in the queue", |w| {
        w.core
            .crew_direct_bot_messages(&w.lead, "builder")
            .unwrap()
            .messages
            .iter()
            .any(|row| row.id == sent.message.id && row.queued_text.is_some())
    })
    .await;

    // The goal now owns the thread; the queued direct item was already dispatched, so its launch
    // is the step that fails admission (unclaimed work cannot start during a goal).
    w.core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    release.notify_one();

    wait_status(&w, &sent.message.id, DirectBotMessageStatus::Uncertain).await;
    let row = w
        .core
        .store
        .direct_bot_message(&sent.message.id)
        .unwrap()
        .unwrap();
    assert_eq!(row.status, DirectBotMessageStatus::Uncertain);
    assert_eq!(
        row.reason.as_deref(),
        Some("The bot session did not confirm the run.")
    );
    assert_eq!(row.reason_code.as_deref(), Some("run_unconfirmed"));
    let history = history_row(&w, &sent.message.id);
    assert_eq!(history.status, DirectBotMessageStatus::Uncertain);
    assert_eq!(
        history.reason.as_deref(),
        Some("The bot session did not confirm the run.")
    );
    assert_eq!(history.reason_code.as_deref(), Some("run_unconfirmed"));

    // Replaying the same client id returns the uncertain row and preserves the code; nothing runs.
    // The first (held) direct run has its own worker child; replay must not add another.
    let children_before = w.core.store.child_threads(&w.lead).unwrap().len();
    let runs_before = w.core.store.run_count(&worker).unwrap();
    let replay = w
        .core
        .crew_send_direct_bot_message(&w.lead, "builder", &req)
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.message.id, sent.message.id);
    assert_eq!(replay.message.status, DirectBotMessageStatus::Uncertain);
    assert_eq!(
        replay.message.reason.as_deref(),
        Some("The bot session did not confirm the run.")
    );
    assert_eq!(
        replay.message.reason_code.as_deref(),
        Some("run_unconfirmed")
    );
    assert_eq!(
        w.core.store.child_threads(&w.lead).unwrap().len(),
        children_before,
        "replay starts no new worker"
    );
    assert_eq!(w.core.store.run_count(&worker).unwrap(), runs_before);
    assert_eq!(
        w.core
            .crew_direct_bot_messages(&w.lead, "builder")
            .unwrap()
            .messages
            .iter()
            .filter(|row| row.id == sent.message.id)
            .count(),
        1
    );
}

#[tokio::test]
async fn acquire_failure_stays_free_form_with_no_reason_code() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, true);
    // A saved selection naming a model the live provider no longer offers holds the run in
    // fail_acquiring with a free-form NoSilentModelSwap reason; no code is attached.
    w.core
        .save_crew_bot_selection(None, "builder", Some(&record("gone-model")))
        .unwrap();
    let sent = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-acquire", "hello", DirectBotAction::Send),
        )
        .await
        .unwrap();
    wait_status(&w, &sent.message.id, DirectBotMessageStatus::Declined).await;
    let row = w
        .core
        .store
        .direct_bot_message(&sent.message.id)
        .unwrap()
        .unwrap();
    let reason = row.reason.clone().expect("free-form acquire reason");
    assert!(
        reason.contains("NoSilentModelSwap") && reason.contains("gone-model"),
        "{reason}"
    );
    assert_eq!(row.reason_code, None);
    assert_eq!(history_row(&w, &sent.message.id).reason_code, None);
    assert!(w.core.store.child_threads(&w.lead).unwrap().is_empty());
    assert_eq!(w.core.store.run_count(&w.lead).unwrap(), 0);

    // An untrusted project fails at the acquire step (worker hold) with a free-form reason too.
    w.core.store.untrust_project_for_test(&project);
    let untrusted = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-acquire-untrusted",
                "hello",
                DirectBotAction::Send,
            ),
        )
        .await
        .unwrap();
    wait_status(&w, &untrusted.message.id, DirectBotMessageStatus::Declined).await;
    let row = w
        .core
        .store
        .direct_bot_message(&untrusted.message.id)
        .unwrap()
        .unwrap();
    let reason = row.reason.clone().expect("free-form acquire reason");
    assert!(reason.contains("not trusted"), "{reason}");
    assert_eq!(row.reason_code, None);
    assert_eq!(history_row(&w, &untrusted.message.id).reason_code, None);
}
