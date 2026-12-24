//! Round-24 / S2 (G8): a stopped bot keeps its waiting direct messages editable and removable,
//! history reads start no run, and an explicit Continue resumes the same session before the
//! parked FIFO drains. No parked state/field is invented: `queued_text` plus the bot's Paused
//! drain state are the existing contract.

use orbyn_contracts::{
    BotEffort, BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole, CrewThreadMode,
    CrewWorkMode, DirectBotAction, DirectBotMessageEditRequest, DirectBotMessageRequest,
    DirectBotMessageStatus, ProjectCrewProfile, ProjectCrewProfileState,
};
use serde_json::Value;

use super::replay::{arc, lighthouse};
use super::support::harness::{Turn, World};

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

fn save_profile(w: &World, project: &str) {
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
        roster: vec![builder()],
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

fn defaults(w: &World, worker: &str) -> (Vec<Value>, Value) {
    let keys = [
        "provider_account_defaults",
        "default_model",
        "default_engine",
        "default_effort",
        "default_model_options",
    ];
    let prefs = keys
        .iter()
        .map(|key| w.core.preference(key, None).unwrap())
        .collect();
    let remembered =
        serde_json::to_value(w.core.store.remembered_selection(worker).unwrap()).unwrap();
    (prefs, remembered)
}

#[tokio::test]
async fn stopped_bot_keeps_queued_messages_editable_until_an_explicit_continue_in_fifo_order() {
    // Turn 0 hangs (the run stopped mid-turn); later turns end silently so both parked items dispatch.
    let w = lighthouse(arc(
        |turn, _| if turn == 0 { Turn::Hang } else { Turn::Silent },
    ))
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project);

    let first = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-first",
                "hold the first turn",
                DirectBotAction::Send,
            ),
        )
        .await
        .unwrap()
        .message
        .id;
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
        .expect("first run has a worker");
    w.until("the first run starts", |w| {
        w.core.store.thread(&worker).unwrap().active_run.is_some()
    })
    .await;
    // The stop must land mid-turn, after this run's script actually began (a run still starting
    // when stopped never consumes its script turn, so the later Continue would otherwise be
    // scripted as a Hang again).
    w.until("the first run begins its turn", |w| {
        w.turns_of(&worker).contains(&0)
    })
    .await;

    // Two items wait behind the held run; both expose queued_text while still in the FIFO.
    let q1 = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-q1",
                "first parked prompt",
                DirectBotAction::Queue,
            ),
        )
        .await
        .unwrap()
        .message;
    let q2 = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-q2",
                "second parked prompt",
                DirectBotAction::Queue,
            ),
        )
        .await
        .unwrap()
        .message;
    assert_eq!(q1.status, DirectBotMessageStatus::Queued);
    assert_eq!(q2.status, DirectBotMessageStatus::Queued);
    assert_eq!(q1.queued_text.as_deref(), Some("first parked prompt"));
    assert_eq!(q2.queued_text.as_deref(), Some("second parked prompt"));
    let (q1_task, q2_task) = (
        q1.task_id.clone().expect("q1 task"),
        q2.task_id.clone().expect("q2 task"),
    );
    assert_ne!(
        q1_task, q2_task,
        "each queued message has its own FIFO item"
    );

    let before_defaults = defaults(&w, &worker);
    let runs_before_stop = w.core.store.run_count(&worker).unwrap();

    // Per-bot Stop mid-run: the active turn is stopped/paused, and both waiting rows survive as
    // queued (never declined/settled) with their prompts and task ids.
    w.core.crew_stop_thread_bot(&w.lead, "builder").unwrap();
    w.until("the stopped run ends", |w| {
        w.core.store.thread(&worker).unwrap().active_run.is_none()
    })
    .await;
    let paused = w
        .core
        .crew_bot_drain()
        .snapshot(&w.lead, "builder")
        .expect("the stopped bot keeps its drain session");
    assert_eq!(paused.state, BotSessionState::Paused);
    assert_eq!(
        paused.queue_depth, 2,
        "both waiting items are parked in the queue"
    );
    assert_eq!(
        paused.queued_task_ids,
        vec![q1_task.clone(), q2_task.clone()]
    );
    // History read: queued_text is read from the live FIFO, never stored on the row; reading starts no run.
    let listed = w.core.crew_direct_bot_messages(&w.lead, "builder").unwrap();
    for (id, text, task) in [
        (&q1.id, "first parked prompt", &q1_task),
        (&q2.id, "second parked prompt", &q2_task),
    ] {
        let stored = w.core.store.direct_bot_message(id).unwrap().unwrap();
        assert_eq!(
            stored.status,
            DirectBotMessageStatus::Queued,
            "stopped rows stay queued, not declined"
        );
        assert_eq!(stored.task_id.as_deref(), Some(task.as_str()));
        let row = listed
            .messages
            .iter()
            .find(|row| row.id == *id)
            .expect("listed row");
        assert_eq!(row.status, DirectBotMessageStatus::Queued);
        assert_eq!(
            row.queued_text.as_deref(),
            Some(text),
            "the waiting prompt stays readable while paused"
        );
        assert!(row.reason.is_none());
    }
    let pending = w
        .core
        .store
        .pending_direct_bot_messages(Some(&w.lead))
        .unwrap();
    assert_eq!(
        pending
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        vec![q1.id.as_str(), q2.id.as_str()]
    );
    assert_eq!(
        w.core
            .store
            .direct_bot_message(&first)
            .unwrap()
            .unwrap()
            .status,
        DirectBotMessageStatus::Delivered,
        "stopping never rewrites the already-delivered first message"
    );

    // Inspecting history is read-only: no run starts, the queue stays parked.
    assert_eq!(listed.messages.len(), 3);
    let _ = w.core.crew_thread_bots(&w.lead).unwrap();
    assert_eq!(w.core.store.run_count(&worker).unwrap(), runs_before_stop);
    assert!(w.core.store.thread(&worker).unwrap().active_run.is_none());
    assert_eq!(
        w.core
            .crew_bot_drain()
            .snapshot(&w.lead, "builder")
            .unwrap()
            .state,
        BotSessionState::Paused,
        "history reads never resume a paused bot"
    );

    // Edit one parked row and remove the other before any dispatch; order and task ids stay.
    let edited = w
        .core
        .crew_edit_direct_bot_message(
            &w.lead,
            "builder",
            &q1.id,
            &DirectBotMessageEditRequest {
                text: "edited first parked prompt".into(),
            },
        )
        .unwrap();
    assert_eq!(edited.message.status, DirectBotMessageStatus::Queued);
    assert_eq!(
        edited.message.queued_text.as_deref(),
        Some("edited first parked prompt")
    );
    assert_eq!(edited.message.task_id.as_deref(), Some(q1_task.as_str()));
    let removed = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &q2.id)
        .unwrap();
    assert_eq!(removed.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(
        removed.message.reason.as_deref(),
        Some("Removed before it started.")
    );
    assert!(removed.message.queued_text.is_none());
    let after_changes = w
        .core
        .crew_bot_drain()
        .snapshot(&w.lead, "builder")
        .unwrap();
    assert_eq!(after_changes.state, BotSessionState::Paused);
    assert_eq!(after_changes.queued_task_ids, vec![q1_task.clone()]);
    assert_eq!(
        w.core.store.run_count(&worker).unwrap(),
        runs_before_stop,
        "editing/removing starts no run"
    );
    assert_eq!(
        w.core
            .store
            .pending_direct_bot_messages(Some(&w.lead))
            .unwrap()
            .iter()
            .map(|row| row.id.clone())
            .collect::<Vec<_>>(),
        vec![q1.id.clone()]
    );

    // An explicit Continue resumes the same session (same worker, no replacement) with the
    // Continue prompt; the parked edited item then dispatches in FIFO order.
    let continued = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-continue",
                "Continue from the parked work.",
                DirectBotAction::Continue,
            ),
        )
        .await
        .unwrap();
    assert_eq!(continued.message.status, DirectBotMessageStatus::Queued);
    let cont_id = continued.message.id.clone();
    w.until("Continue resumes the same session", |w| {
        w.core
            .store
            .direct_bot_message(&cont_id)
            .unwrap()
            .is_some_and(|row| row.status == DirectBotMessageStatus::Delivered)
    })
    .await;
    w.until("the edited parked message dispatches next", |w| {
        w.core
            .store
            .direct_bot_message(&q1.id)
            .unwrap()
            .is_some_and(|row| row.status == DirectBotMessageStatus::Delivered)
    })
    .await;
    w.until("both runs finish", |w| {
        w.core.store.thread(&worker).unwrap().active_run.is_none()
    })
    .await;
    let cont_row = w.core.store.direct_bot_message(&cont_id).unwrap().unwrap();
    assert_eq!(
        cont_row.worker_thread_id.as_deref(),
        Some(worker.as_str()),
        "Continue reuses the same session"
    );
    assert_eq!(
        w.core.store.child_threads(&w.lead).unwrap(),
        vec![worker.clone()],
        "no replacement session"
    );
    let q1_row = w.core.store.direct_bot_message(&q1.id).unwrap().unwrap();
    assert_eq!(q1_row.status, DirectBotMessageStatus::Delivered);
    assert_eq!(q1_row.worker_thread_id.as_deref(), Some(worker.as_str()));
    assert_eq!(q1_row.queued_text, None);
    let q2_row = w.core.store.direct_bot_message(&q2.id).unwrap().unwrap();
    assert_eq!(
        q2_row.status,
        DirectBotMessageStatus::Declined,
        "the removed item never dispatches"
    );

    let prompts = w.sent_to(&worker);
    assert_eq!(
        prompts.len(),
        3,
        "one initial run, one Continue resume, one edited parked item: {prompts:?}"
    );
    assert!(prompts[0].contains("hold the first turn"), "{prompts:?}");
    assert!(
        prompts[1].contains("Continue from the parked work."),
        "{prompts:?}"
    );
    assert!(
        prompts[2].contains("edited first parked prompt"),
        "{prompts:?}"
    );
    assert!(
        prompts
            .iter()
            .all(|prompt| !prompt.contains("second parked prompt")),
        "a removed prompt never reaches the worker: {prompts:?}"
    );
    assert_eq!(
        w.core.store.run_count(&worker).unwrap(),
        runs_before_stop + 2,
        "no duplicate dispatch"
    );
    assert_eq!(
        w.core.store.run_count(&w.lead).unwrap(),
        0,
        "no Chief turn was started"
    );

    // Replaying the Continue id returns the same durable row and dispatches nothing again.
    let replay = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-continue",
                "Continue from the parked work.",
                DirectBotAction::Continue,
            ),
        )
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.message.id, cont_id);
    assert_eq!(
        w.core.store.run_count(&worker).unwrap(),
        runs_before_stop + 2
    );
    assert_eq!(w.sent_to(&worker), prompts);

    // No direct message, stop, edit, remove or Continue changed any model/effort default.
    assert_eq!(
        defaults(&w, &worker),
        before_defaults,
        "model/effort defaults and remembered selection are unchanged"
    );
}
