//! Run-path selection wiring: a saved v2 record's model and options reach the engine launch, a
//! project record overrides a global default-roster record, a global record applies until then,
//! legacy fields resolve when neither record exists, and an ambiguous or stale record holds the
//! run as `fail_acquiring` without silently defaulting.

use std::collections::BTreeMap;

use orbyn_contracts::{
    AgUiEvent, BotEffort, BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole,
    CrewThreadMode, CrewWorkMode, DirectBotAction, DirectBotMessageRequest, DirectBotMessageStatus,
    ProjectCrewProfile, ProjectCrewProfileState, SELECTION_RECORD_VERSION, SelectionRecord,
};
use serde_json::Value;

use super::replay::{arc, lighthouse};
use super::support::harness::{Turn, World};

fn builder(model: &str) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: "builder".into(),
        name: "Builder".into(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".into(),
        provider: "alpha".into(),
        model: model.into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    }
}

fn save_profile(w: &World, project: &str, bot: CrewBotConfig) {
    let profile = ProjectCrewProfile {
        project_id: project.to_owned(),
        state: ProjectCrewProfileState::Ready,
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
        roster: vec![bot],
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

fn record(model: &str, options: &[(&str, &str)]) -> SelectionRecord {
    SelectionRecord {
        version: SELECTION_RECORD_VERSION,
        provider: "alpha".into(),
        model: model.into(),
        effort: None,
        options: options
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<BTreeMap<_, _>>(),
        identity: None,
        legacy_original: None,
    }
}

fn engine_selections(w: &World, worker: &str) -> Vec<Value> {
    w.core
        .store
        .events_after(worker, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == "engine.selection" => Some(value),
            _ => None,
        })
        .collect()
}

async fn wait_selections(w: &World, worker: &str, count: usize) {
    w.until("the engine selection was recorded", |w| {
        engine_selections(w, worker).len() >= count
    })
    .await;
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

async fn send(w: &World, project: &str, client: &str, text: &str) -> String {
    let sent = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(project, client, text, DirectBotAction::Send),
        )
        .await
        .unwrap();
    wait_delivered(w, &sent.message.id).await;
    w.core
        .store
        .direct_bot_message(&sent.message.id)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .expect("worker thread")
}

/// Legacy -> global -> project precedence on the same bot: legacy fields resolve first, a global
/// default-roster record applies to the project until a project record is saved, and the project
/// record wins from then on. The worker thread is reused, so this also proves a later record's
/// options replace the earlier ones instead of leaving them on the thread.
#[tokio::test]
async fn legacy_global_and_project_selection_reach_the_engine_in_precedence_order() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, builder("alpha-model"));

    // Legacy fallback: no record, so the bot's own fields migrate against the live catalog.
    let worker = send(&w, &project, "client-legacy", "legacy fallback").await;
    wait_selections(&w, &worker, 1).await;
    let legacy = &engine_selections(&w, &worker)[0];
    assert_eq!(legacy["model"], "alpha-model", "{legacy}");
    assert!(
        legacy
            .get("options")
            .is_none_or(|options| options.as_object().is_some_and(|map| map.is_empty())),
        "{legacy}"
    );
    wait_turn_ended(&w, &worker).await;

    // Global only: no project record, so the global default-roster record applies to this project.
    w.core
        .save_crew_bot_selection(
            None,
            "builder",
            Some(&record("alpha-model", &[("service_tier", "priority")])),
        )
        .unwrap();
    assert_eq!(
        w.core
            .crew_bot_selection(Some(&project), "builder")
            .unwrap(),
        Some(record("alpha-model", &[("service_tier", "priority")]))
    );
    let worker = send(&w, &project, "client-global", "global only").await;
    wait_selections(&w, &worker, 2).await;
    let global = &engine_selections(&w, &worker)[1];
    assert_eq!(global["model"], "alpha-model", "{global}");
    assert_eq!(global["options"]["service_tier"], "priority", "{global}");
    wait_turn_ended(&w, &worker).await;

    // Project overrides global: the project record's options win and replace the earlier ones.
    let saved = w
        .core
        .crew_save_bot_selection(
            &project,
            "builder",
            record("alpha-model", &[("service_tier", "standard")]),
        )
        .await
        .unwrap();
    assert_eq!(
        saved
            .resolved
            .options
            .get("service_tier")
            .map(String::as_str),
        Some("standard")
    );
    let worker = send(&w, &project, "client-project", "project override").await;
    wait_selections(&w, &worker, 3).await;
    let project_selection = &engine_selections(&w, &worker)[2];
    assert_eq!(
        project_selection["model"], "alpha-model",
        "{project_selection}"
    );
    assert_eq!(
        project_selection["options"]["service_tier"], "standard",
        "{project_selection}"
    );
    wait_turn_ended(&w, &worker).await;
}

/// A later saved record that drops the model and options clears both on the reused worker thread;
/// neither the old model, an old option, nor the lead's model survives into the new run.
#[tokio::test]
async fn a_later_default_selection_clears_the_reused_workers_model_and_options() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, builder("alpha-model"));

    let _ = w
        .core
        .crew_save_bot_selection(
            &project,
            "builder",
            record("alpha-model", &[("service_tier", "priority")]),
        )
        .await
        .unwrap();
    let worker = send(&w, &project, "client-first", "priority run").await;
    wait_selections(&w, &worker, 1).await;
    assert_eq!(engine_selections(&w, &worker)[0]["model"], "alpha-model");
    assert_eq!(
        engine_selections(&w, &worker)[0]["options"]["service_tier"],
        "priority"
    );
    wait_turn_ended(&w, &worker).await;

    let saved = w
        .core
        .crew_save_bot_selection(&project, "builder", record("default", &[]))
        .await
        .unwrap();
    assert!(
        saved.resolved.model.is_none(),
        "the default record sends no explicit model: {saved:?}"
    );
    let worker = send(&w, &project, "client-second", "default run").await;
    wait_selections(&w, &worker, 2).await;
    let second = &engine_selections(&w, &worker)[1];
    assert!(
        second.get("model").is_none_or(Value::is_null),
        "the old model must be cleared for the engine default: {second}"
    );
    assert!(
        second
            .get("options")
            .is_none_or(|options| options.as_object().is_some_and(|map| map.is_empty())),
        "the old service tier must be cleared: {second}"
    );
    wait_turn_ended(&w, &worker).await;
}

/// An ambiguous or stale record holds the run as `fail_acquiring`: the direct message is declined
/// with the hold's plain reason and no worker run or child thread starts.
#[tokio::test]
async fn ambiguous_or_stale_selection_holds_the_direct_message_without_silent_fallback() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, builder("default"));

    // Global record whose legacy effort has no unique match: held before any engine run.
    let mut ambiguous = record("alpha-model", &[]);
    ambiguous.legacy_original = Some("Extra high".into());
    w.core
        .save_crew_bot_selection(None, "builder", Some(&ambiguous))
        .unwrap();
    let sent = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-ambiguous",
                "ambiguous run",
                DirectBotAction::Send,
            ),
        )
        .await
        .unwrap();
    w.until("the ambiguous message is declined", |w| {
        w.core
            .store
            .direct_bot_message(&sent.message.id)
            .unwrap()
            .is_some_and(|message| message.status == DirectBotMessageStatus::Declined)
    })
    .await;
    let declined = w
        .core
        .store
        .direct_bot_message(&sent.message.id)
        .unwrap()
        .unwrap();
    let reason = declined.reason.unwrap_or_default();
    assert!(
        reason.contains("saved Effort 'Extra high'") && reason.contains("no unique match"),
        "{reason}"
    );
    assert!(w.core.store.child_threads(&w.lead).unwrap().is_empty());

    // A global record naming a model the live provider no longer offers is refused, not defaulted.
    w.core
        .save_crew_bot_selection(None, "builder", Some(&record("gone-model", &[])))
        .unwrap();
    let sent = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-stale", "stale run", DirectBotAction::Send),
        )
        .await
        .unwrap();
    w.until("the stale message is declined", |w| {
        w.core
            .store
            .direct_bot_message(&sent.message.id)
            .unwrap()
            .is_some_and(|message| message.status == DirectBotMessageStatus::Declined)
    })
    .await;
    let declined = w
        .core
        .store
        .direct_bot_message(&sent.message.id)
        .unwrap()
        .unwrap();
    let reason = declined.reason.unwrap_or_default();
    assert!(
        reason.contains("NoSilentModelSwap") && reason.contains("gone-model"),
        "{reason}"
    );
    assert!(
        w.core.store.child_threads(&w.lead).unwrap().is_empty(),
        "a held selection must never create a worker thread"
    );
}

/// Continue on a paused direct conversation re-resolves the current selection: the queued prompt
/// carries no copied legacy fields, so the paused item runs with the record saved after it paused.
#[tokio::test]
async fn continuing_a_paused_bot_uses_the_current_selection() {
    let w = lighthouse(arc(|turn, _| match turn {
        0 => Turn::Hang,
        _ => Turn::Silent,
    }))
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, builder("alpha-model"));
    let _ = w
        .core
        .crew_save_bot_selection(
            &project,
            "builder",
            record("alpha-model", &[("service_tier", "priority")]),
        )
        .await
        .unwrap();
    let first = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-hold",
                "hold the turn",
                DirectBotAction::Send,
            ),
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
        .expect("worker thread");
    wait_selections(&w, &worker, 1).await;
    assert_eq!(
        engine_selections(&w, &worker)[0]["options"]["service_tier"],
        "priority"
    );

    w.core.crew_stop_thread_bot(&w.lead, "builder").unwrap();
    w.until("the bot is paused", |w| {
        w.core
            .crew_bot_drain()
            .snapshot(&w.lead, "builder")
            .is_some_and(|snap| snap.state == BotSessionState::Paused)
    })
    .await;

    // Saved after the pause: continuing must use this record, not the paused item's old fields.
    let _ = w
        .core
        .crew_save_bot_selection(
            &project,
            "builder",
            record("alpha-model", &[("service_tier", "standard")]),
        )
        .await
        .unwrap();
    let continued = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-continue",
                "continue now",
                DirectBotAction::Continue,
            ),
        )
        .await
        .unwrap();
    wait_delivered(&w, &continued.message.id).await;
    // Continuing after a stop can reuse the worker or start a fresh child; follow whichever worker
    // recorded the continued run's selection.
    let resumed_worker = w
        .core
        .store
        .direct_bot_message(&continued.message.id)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .expect("resumed worker thread");
    let expected = if resumed_worker == worker { 2 } else { 1 };
    wait_selections(&w, &resumed_worker, expected).await;
    let resumed = engine_selections(&w, &resumed_worker);
    let second = resumed.last().expect("a selection event");
    assert_eq!(second["model"], "alpha-model", "{second}");
    assert_eq!(second["options"]["service_tier"], "standard", "{second}");
    wait_turn_ended(&w, &resumed_worker).await;
}

/// Retry after a failed turn re-resolves the target bot's current record; the failed item's
/// copied legacy fields are dropped and the explicit override (none here) adds nothing.
#[tokio::test]
async fn retrying_a_failed_bot_task_uses_the_current_selection() {
    let w = lighthouse(arc(|turn, _| match turn {
        0 => Turn::Crash,
        _ => Turn::Silent,
    }))
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project, builder("alpha-model"));
    let _ = w
        .core
        .crew_save_bot_selection(
            &project,
            "builder",
            record("alpha-model", &[("service_tier", "priority")]),
        )
        .await
        .unwrap();
    let sent = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(&project, "client-fail", "fail once", DirectBotAction::Send),
        )
        .await
        .unwrap();
    wait_delivered(&w, &sent.message.id).await;
    let worker = w
        .core
        .store
        .direct_bot_message(&sent.message.id)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .expect("worker thread");
    wait_selections(&w, &worker, 1).await;
    assert_eq!(
        engine_selections(&w, &worker)[0]["options"]["service_tier"],
        "priority"
    );
    w.until("the failed task is recorded", |w| {
        w.core
            .crew_bot_drain()
            .failed_task_id(&w.lead, "builder")
            .is_some()
            && w.core
                .crew_thread_bots(&w.lead)
                .unwrap()
                .bots
                .iter()
                .any(|bot| bot.bot_id == "builder" && bot.status_label == "Failed")
    })
    .await;

    let _ = w
        .core
        .crew_save_bot_selection(
            &project,
            "builder",
            record("alpha-model", &[("service_tier", "standard")]),
        )
        .await
        .unwrap();
    w.core
        .crew_retry_failed_bot_task(&w.lead, &project, "builder", None, None)
        .await
        .unwrap();
    wait_selections(&w, &worker, 2).await;
    let second = &engine_selections(&w, &worker)[1];
    assert_eq!(second["model"], "alpha-model", "{second}");
    assert_eq!(second["options"]["service_tier"], "standard", "{second}");
    wait_turn_ended(&w, &worker).await;
}
