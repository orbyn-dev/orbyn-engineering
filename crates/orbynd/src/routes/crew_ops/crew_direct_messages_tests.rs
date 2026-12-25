//! Direct-message queue editing and removal over HTTP: Person/local-only writes that edit or
//! remove only a message whose item still waits in the bot queue, refuse a started item with 409,
//! expose the current queue prompt as `queued_text`, and keep a removal idempotent and never
//! delivered.

use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    DirectBotAction, DirectBotMessageStatus, ProjectCrewProfile, ProjectCrewProfileState,
};
use orbyn_core::crew::fixtures::{self, ThreadSeed};
use orbyn_core::store::NewDirectBotMessage;
use serde_json::{Value, json};

use super::crew_tasks_tests::{Served, serve_with};
use super::fixture;

const KEY: &str = "person-key";

async fn call(
    app: &Served,
    method: &str,
    path: &str,
    body: Option<Value>,
    person: Option<&str>,
) -> (u16, Value) {
    app.call_as(method, path, body, Some("token"), person).await
}

fn bot(id: &str, name: &str, role: CrewBotRole) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: id.into(),
        name: name.into(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".into(),
        provider: "codex".into(),
        model: "default".into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    }
}

fn profile(project_id: &str) -> ProjectCrewProfile {
    ProjectCrewProfile {
        project_id: project_id.into(),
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
        roster: vec![
            bot("builder", "Builder", CrewBotRole::Builder),
            bot("reviewer", "Reviewer", CrewBotRole::Reviewer),
        ],
        updated_at: None,
        bot_sunglasses: Default::default(),
    }
}

struct Seeded {
    thread: String,
    other_thread: String,
    task_id: String,
    message_id: String,
}

/// Seeds one parent thread (plus another), a Ready profile and one direct message whose queue
/// item waits without a drain kick, as a paused/blocked bot's queued message does.
fn seed(app: &Served) -> Seeded {
    let repo = app.dir().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let project = fixtures::project(&app.core, &repo.to_string_lossy(), "deliverables", false);
    app.core.store.trust_project(&project.id, "test").unwrap();
    let cwd = repo.to_string_lossy().into_owned();
    let thread = fixtures::thread(
        &app.core,
        ThreadSeed::new(&project.id, "Team", "codex", &cwd),
    );
    let other_thread = fixtures::thread(
        &app.core,
        ThreadSeed::new(&project.id, "Other", "codex", &cwd),
    );
    let profile = profile(&project.id);
    app.core
        .store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    let builder = profile.roster[0].clone();
    let task_id = app
        .core
        .dispatch_bot_delegation_for_test(&thread.id, &profile, &builder, "original prompt")
        .unwrap();
    let (message, _) = app
        .core
        .store
        .begin_direct_bot_message(NewDirectBotMessage {
            thread_id: &thread.id,
            project_id: &project.id,
            bot_id: "builder",
            client_message_id: "client-1",
            action: DirectBotAction::Send,
        })
        .unwrap();
    app.core
        .store
        .set_direct_bot_message(
            &message.id,
            DirectBotMessageStatus::Queued,
            Some(&task_id),
            None,
            None,
        )
        .unwrap();
    Seeded {
        thread: thread.id,
        other_thread: other_thread.id,
        task_id,
        message_id: message.id,
    }
}

#[tokio::test]
async fn queued_direct_message_is_edited_then_removed_and_a_started_item_is_refused() {
    let app = serve_with("direct-queue", true, false, fixture::person_access(KEY)).await;
    let s = seed(&app);
    let base = format!("/api/crew/threads/{}/bots/builder/messages", s.thread);
    let message_url = format!("{base}/{}", s.message_id);

    // The queued row exposes its current queue prompt; the text never enters the message table.
    let (status, listed) = call(&app, "GET", &base, None, None).await;
    assert_eq!(status, 200, "{listed}");
    let rows = listed["messages"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{listed}");
    assert_eq!(rows[0]["status"], "queued");
    assert_eq!(rows[0]["queued_text"], "original prompt");
    assert_eq!(rows[0]["task_id"], s.task_id);
    // Editing is a Person/local-only write.
    let edit = json!({ "text": "edited prompt" });
    for person in [None, Some("wrong")] {
        let (status, denied) = call(&app, "PATCH", &message_url, Some(edit.clone()), person).await;
        assert_eq!(
            (status, denied["code"].as_str()),
            (403, Some("person_required"))
        );
    }
    let (status, denied) = call(&app, "DELETE", &message_url, None, None).await;
    assert_eq!(
        (status, denied["code"].as_str()),
        (403, Some("person_required"))
    );

    // Unknown message, another bot's message, another thread's message and an unknown thread are 404s.
    let unknown = format!("{base}/missing-message");
    let (status, body) = call(&app, "PATCH", &unknown, Some(edit.clone()), Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let (status, body) = call(&app, "DELETE", &unknown, None, Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let reviewer_url = format!(
        "/api/crew/threads/{}/bots/reviewer/messages/{}",
        s.thread, s.message_id
    );
    let (status, body) = call(&app, "PATCH", &reviewer_url, Some(edit.clone()), Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let other_thread_url = format!(
        "/api/crew/threads/{}/bots/builder/messages/{}",
        s.other_thread, s.message_id
    );
    let (status, body) = call(
        &app,
        "PATCH",
        &other_thread_url,
        Some(edit.clone()),
        Some(KEY),
    )
    .await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let (status, body) = call(&app, "DELETE", &other_thread_url, None, Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let (status, body) = call(
        &app,
        "PATCH",
        "/api/crew/threads/missing-thread/bots/builder/messages/any",
        Some(edit.clone()),
        Some(KEY),
    )
    .await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));

    // The prompt is validated like a direct send; a refused edit leaves the queue prompt alone.
    for bad in ["", "   "] {
        let (status, body) = call(
            &app,
            "PATCH",
            &message_url,
            Some(json!({ "text": bad })),
            Some(KEY),
        )
        .await;
        assert_eq!(
            (status, body["code"].as_str()),
            (400, Some("invalid_input"))
        );
    }
    let (status, body) = call(
        &app,
        "PATCH",
        &message_url,
        Some(json!({ "text": "edited", "status": "delivered" })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 400, "an edit cannot set another field: {body}");

    // Editing the queued prompt updates the queue, the persisted row and the read shape.
    let (status, edited) = call(&app, "PATCH", &message_url, Some(edit.clone()), Some(KEY)).await;
    assert_eq!(status, 200, "{edited}");
    assert_eq!(edited["message"]["status"], "queued");
    assert_eq!(edited["message"]["queued_text"], "edited prompt");
    assert_eq!(edited["message"]["task_id"], s.task_id);
    assert_eq!(edited["replayed"], false);
    let listed_bot = edited["delegated_bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bot| bot["bot_id"] == "builder")
        .unwrap();
    assert_eq!(listed_bot["queue_depth"], 1, "{listed_bot}");
    assert_eq!(
        app.core
            .crew_bot_drain()
            .peek_queued_item(&s.thread, "builder", &s.task_id)
            .unwrap()
            .prompt,
        "edited prompt"
    );
    let (status, listed) = call(&app, "GET", &base, None, None).await;
    assert_eq!(status, 200);
    assert_eq!(listed["messages"][0]["queued_text"], "edited prompt");

    // Removing is Person-only and marks the message declined with the plain reason, never delivered.
    let (status, removed) = call(&app, "DELETE", &message_url, None, Some(KEY)).await;
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["message"]["status"], "declined");
    assert_eq!(removed["message"]["reason"], "Removed before it started.");
    assert!(removed["message"].get("queued_text").is_none(), "{removed}");
    assert_eq!(removed["message"]["task_id"], s.task_id);
    assert_eq!(removed["replayed"], false);
    let listed_bot = removed["delegated_bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bot| bot["bot_id"] == "builder")
        .unwrap();
    assert_eq!(listed_bot["state"], "dormant", "{listed_bot}");
    assert_eq!(listed_bot["queue_depth"], 0, "{listed_bot}");
    assert_eq!(listed_bot["status_label"], "Idle", "{listed_bot}");
    assert!(
        app.core
            .crew_bot_drain()
            .peek_queued_item(&s.thread, "builder", &s.task_id)
            .is_none()
    );
    let (status, bots) = call(
        &app,
        "GET",
        &format!("/api/crew/threads/{}/bots", s.thread),
        None,
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(bots["state"], "idle", "{bots}");
    let (status, listed) = call(&app, "GET", &base, None, None).await;
    assert_eq!(status, 200);
    assert_eq!(listed["messages"][0]["status"], "declined");
    assert!(listed["messages"][0].get("queued_text").is_none());

    // A repeated removal is idempotent on that removed record: 200 with the same declined row.
    let (status, again) = call(&app, "DELETE", &message_url, None, Some(KEY)).await;
    assert_eq!(status, 200, "{again}");
    assert_eq!(again["message"]["status"], "declined");
    assert_eq!(again["message"]["reason"], "Removed before it started.");
    // Editing a removed message is a plain 409, not a revival.
    let (status, body) = call(&app, "PATCH", &message_url, Some(edit.clone()), Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));

    // A queued row whose item already started is refused for both edit and removal, and stays
    // untouched; the active item is never removed by this route.
    let profile = profile(&app.core.store.thread(&s.thread).unwrap().project_id);
    let builder = profile.roster[0].clone();
    let task2 = app
        .core
        .dispatch_bot_delegation_for_test(&s.thread, &profile, &builder, "active prompt")
        .unwrap();
    let (message2, _) = app
        .core
        .store
        .begin_direct_bot_message(NewDirectBotMessage {
            thread_id: &s.thread,
            project_id: &profile.project_id,
            bot_id: "builder",
            client_message_id: "client-2",
            action: DirectBotAction::Send,
        })
        .unwrap();
    app.core
        .store
        .set_direct_bot_message(
            &message2.id,
            DirectBotMessageStatus::Queued,
            Some(&task2),
            None,
            None,
        )
        .unwrap();
    app.core
        .crew_bot_drain()
        .try_acquire(&s.thread, "builder", 4)
        .unwrap();
    app.core
        .crew_bot_drain()
        .grant_execution(&s.thread, "builder")
        .unwrap();
    let message2_url = format!("{base}/{}", message2.id);
    let (status, body) = call(
        &app,
        "PATCH",
        &message2_url,
        Some(json!({ "text": "too late" })),
        Some(KEY),
    )
    .await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|message| message.contains("already started")),
        "plain refusal message: {body}"
    );
    let (status, body) = call(&app, "DELETE", &message2_url, None, Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));
    assert_eq!(
        app.core
            .crew_bot_drain()
            .peek_active_item(&s.thread, "builder")
            .unwrap()
            .task_id,
        task2,
        "a refused removal never touches the started task"
    );
    assert_eq!(
        app.core
            .store
            .direct_bot_message(&message2.id)
            .unwrap()
            .unwrap()
            .status,
        DirectBotMessageStatus::Queued
    );
    let (status, listed) = call(&app, "GET", &base, None, None).await;
    assert_eq!(status, 200);
    let active_row = listed["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == message2.id)
        .unwrap();
    assert!(
        active_row.get("queued_text").is_none(),
        "an active item is not a queued prompt: {active_row}"
    );

    // An accepted row (no queue item) and a queued row whose item vanished are plain 409s.
    let (accepted, _) = app
        .core
        .store
        .begin_direct_bot_message(NewDirectBotMessage {
            thread_id: &s.thread,
            project_id: &profile.project_id,
            bot_id: "builder",
            client_message_id: "client-3",
            action: DirectBotAction::Send,
        })
        .unwrap();
    app.core
        .store
        .set_direct_bot_message(
            &accepted.id,
            DirectBotMessageStatus::Accepted,
            Some("task-accepted"),
            None,
            None,
        )
        .unwrap();
    let accepted_url = format!("{base}/{}", accepted.id);
    let (status, body) = call(&app, "PATCH", &accepted_url, Some(edit.clone()), Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));
    let (status, body) = call(&app, "DELETE", &accepted_url, None, Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));
    assert_eq!(
        app.core
            .store
            .direct_bot_message(&accepted.id)
            .unwrap()
            .unwrap()
            .status,
        DirectBotMessageStatus::Accepted
    );
    let (orphan, _) = app
        .core
        .store
        .begin_direct_bot_message(NewDirectBotMessage {
            thread_id: &s.thread,
            project_id: &profile.project_id,
            bot_id: "builder",
            client_message_id: "client-4",
            action: DirectBotAction::Send,
        })
        .unwrap();
    app.core
        .store
        .set_direct_bot_message(
            &orphan.id,
            DirectBotMessageStatus::Queued,
            Some("task-vanished"),
            None,
            None,
        )
        .unwrap();
    let orphan_url = format!("{base}/{}", orphan.id);
    // The row says queued but no waiting item or active task exists: edit says no longer waiting
    // (never "already started"), and DELETE settles it as removed so it cannot stay stuck queued.
    let (status, body) = call(&app, "PATCH", &orphan_url, Some(edit.clone()), Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|message| message.contains("no longer waiting in the queue")),
        "a lost item is not reported as started: {body}"
    );
    assert!(
        !body["message"]
            .as_str()
            .is_some_and(|message| message.contains("already started")),
        "{body}"
    );
    let (status, removed) = call(&app, "DELETE", &orphan_url, None, Some(KEY)).await;
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["message"]["status"], "declined");
    assert_eq!(removed["message"]["reason"], "Removed before it started.");
    assert!(removed["message"].get("queued_text").is_none());
    let (status, again) = call(&app, "DELETE", &orphan_url, None, Some(KEY)).await;
    assert_eq!(status, 200, "removal is idempotent: {again}");
    assert_eq!(again["message"]["status"], "declined");

    // A row whose persisted queue row was lost while its in-memory item still waits: edit reports
    // no longer waiting, and remove clears it rather than leaving it stuck.
    let lost_task = app
        .core
        .dispatch_bot_delegation_for_test(&s.thread, &profile, &builder, "lost persisted row")
        .unwrap();
    let (lost, _) = app
        .core
        .store
        .begin_direct_bot_message(NewDirectBotMessage {
            thread_id: &s.thread,
            project_id: &profile.project_id,
            bot_id: "builder",
            client_message_id: "client-lost-row",
            action: DirectBotAction::Send,
        })
        .unwrap();
    app.core
        .store
        .set_direct_bot_message(
            &lost.id,
            DirectBotMessageStatus::Queued,
            Some(&lost_task),
            None,
            None,
        )
        .unwrap();
    app.core
        .store
        .remove_crew_bot_queue_item(&lost_task)
        .unwrap();
    let lost_url = format!("{base}/{}", lost.id);
    let (status, body) = call(&app, "PATCH", &lost_url, Some(edit), Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|message| message.contains("no longer waiting in the queue")),
        "{body}"
    );
    // The in-memory item still waits, so the read shows the old prompt; removal cancels it.
    let (status, cleared) = call(&app, "DELETE", &lost_url, None, Some(KEY)).await;
    assert_eq!(status, 200, "{cleared}");
    assert_eq!(cleared["message"]["status"], "declined");
    assert_eq!(cleared["message"]["reason"], "Removed before it started.");
    assert_eq!(
        app.core
            .store
            .direct_bot_message(&lost.id)
            .unwrap()
            .unwrap()
            .status,
        DirectBotMessageStatus::Declined
    );
}

#[tokio::test]
async fn direct_message_edits_and_removals_are_local_only_and_preview_gated() {
    // Remote viewer: refused before the handler with local_only.
    let remote = serve_with(
        "direct-queue-remote",
        true,
        true,
        fixture::person_access(KEY),
    )
    .await;
    for (method, path, body) in [
        (
            "PATCH",
            "/api/crew/threads/th-remote/bots/builder/messages/message-1",
            Some(json!({ "text": "edited" })),
        ),
        (
            "DELETE",
            "/api/crew/threads/th-remote/bots/builder/messages/message-1",
            None,
        ),
    ] {
        let (status, refused) = call(&remote, method, path, body, Some(KEY)).await;
        assert_eq!(
            (status, refused["code"].as_str()),
            (403, Some("local_only"))
        );
    }

    // Preview off: the routes do not exist.
    let off = fixture::serve_crew_with(
        "orbynd-flow-direct-queue-off",
        false,
        false,
        fixture::person_access(KEY),
    );
    for (method, path, body) in [
        (
            "PATCH",
            "/api/crew/threads/th-off/bots/builder/messages/message-1",
            Some(json!({ "text": "edited" })),
        ),
        (
            "DELETE",
            "/api/crew/threads/th-off/bots/builder/messages/message-1",
            None,
        ),
    ] {
        let (status, _) = call(&off, method, path, body, Some(KEY)).await;
        assert_eq!(status, 404, "{method} {path}");
    }
}
