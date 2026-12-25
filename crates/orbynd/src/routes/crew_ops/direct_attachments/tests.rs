//! Direct-attachment capability read, attachment metadata on direct messages, and honest pre-enqueue
//! refusals over HTTP.

use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    DirectAttachmentCapabilities, DirectAttachmentKind, DirectBotAction, ProjectCrewProfile,
    ProjectCrewProfileState,
};
use orbyn_core::crew::fixtures::{self, ThreadSeed};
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

fn bot(id: &str, provider: &str, role: CrewBotRole) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: id.into(),
        name: id.into(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".into(),
        provider: provider.into(),
        model: "default".into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    }
}

fn seed(app: &Served) -> (String, String, String) {
    let repo = app.dir().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let project = fixtures::project(
        &app.core,
        &repo.to_string_lossy(),
        "direct-attachments",
        false,
    );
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
    let profile = ProjectCrewProfile {
        project_id: project.id.clone(),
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
            bot("codex-bot", "codex", CrewBotRole::Builder),
            bot("alpha-bot", "alpha", CrewBotRole::Reviewer),
        ],
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    app.core
        .store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    (thread.id, other_thread.id, project.id)
}

#[tokio::test]
async fn capability_read_reports_the_real_target_kinds_and_bounds() {
    let app = serve_with(
        "direct-attachments-capabilities",
        true,
        false,
        fixture::person_access(KEY),
    )
    .await;
    let (thread, _other, _project) = seed(&app);

    // Codex truly sends images natively; the Codex family is image-capable.
    let (status, body) = call(
        &app,
        "GET",
        &format!("/api/crew/threads/{thread}/bots/codex-bot/attachments"),
        None,
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let caps: DirectAttachmentCapabilities = serde_json::from_value(body).unwrap();
    assert!(caps.supported);
    assert_eq!(
        caps.kinds,
        vec![DirectAttachmentKind::File, DirectAttachmentKind::Image]
    );
    assert_eq!(caps.max_count, 10);
    assert_eq!(caps.max_image_bytes, 10 * 1024 * 1024);
    assert_eq!(caps.max_file_bytes, 50 * 1024 * 1024);
    assert_eq!(caps.max_total_bytes, 80 * 1024 * 1024);
    assert!(caps.reason.is_none());

    // The alpha family receives files as readable paths only; images are honestly refused.
    let (status, body) = call(
        &app,
        "GET",
        &format!("/api/crew/threads/{thread}/bots/alpha-bot/attachments"),
        None,
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let caps: DirectAttachmentCapabilities = serde_json::from_value(body).unwrap();
    assert_eq!(caps.kinds, vec![DirectAttachmentKind::File]);
    assert!(caps.reason.unwrap().contains("image"));

    // Unknown bot and unknown thread are ordinary errors; preview off hides the read.
    let (status, _) = call(
        &app,
        "GET",
        &format!("/api/crew/threads/{thread}/bots/missing/attachments"),
        None,
        None,
    )
    .await;
    assert_eq!(status, 400);
    let (status, _) = call(
        &app,
        "GET",
        "/api/crew/threads/missing/bots/codex-bot/attachments",
        None,
        None,
    )
    .await;
    assert_eq!(status, 404);
    let off = serve_with(
        "direct-attachments-off",
        false,
        false,
        fixture::person_access(KEY),
    )
    .await;
    let (status, _) = call(
        &off,
        "GET",
        &format!("/api/crew/threads/{thread}/bots/codex-bot/attachments"),
        None,
        None,
    )
    .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn direct_send_persists_attachment_metadata_and_refuses_bad_attachments_before_enqueue() {
    let app = serve_with(
        "direct-attachments-send",
        true,
        false,
        fixture::person_access(KEY),
    )
    .await;
    let (thread, other_thread, _project) = seed(&app);
    let notes = app
        .core
        .add_attachment(&thread, "notes.txt", "text/plain", b"hello")
        .unwrap();
    let image = app
        .core
        .add_attachment(
            &thread,
            "shot.png",
            "image/png",
            &[0x89, b'P', b'N', b'G', 0],
        )
        .unwrap();
    let other = app
        .core
        .add_attachment(&other_thread, "other.txt", "text/plain", b"other")
        .unwrap();
    let base = format!("/api/crew/threads/{thread}/bots");
    let send = |_bot: &str, client: &str, ids: Vec<String>| {
        json!({
            "project_id": app.core.store.thread(&thread).unwrap().project_id,
            "client_message_id": client,
            "text": "See the attachment.",
            "action": DirectBotAction::Send,
            "attachment_ids": ids,
        })
    };

    // A file rides with the message and the row carries safe metadata, never a path.
    let (status, body) = call(
        &app,
        "POST",
        &format!("{base}/alpha-bot/messages"),
        Some(send("alpha-bot", "client-ok", vec![notes.id.clone()])),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let attachments = body["message"]["attachments"].as_array().unwrap();
    assert_eq!(attachments.len(), 1, "{body}");
    assert_eq!(attachments[0]["id"], notes.id);
    assert_eq!(attachments[0]["name"], "notes.txt");
    assert_eq!(attachments[0]["mime"], "text/plain");
    assert_eq!(attachments[0]["size"], 5);
    assert_eq!(attachments[0]["kind"], "file");
    assert!(attachments[0].get("path").is_none());
    assert!(
        !body.to_string().contains("stored-"),
        "no stored path in the row"
    );

    // An image on an engine that cannot take images is refused before any record exists.
    let (status, body) = call(
        &app,
        "POST",
        &format!("{base}/alpha-bot/messages"),
        Some(send("alpha-bot", "client-image", vec![image.id.clone()])),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(body["code"], "unsupported_attachment_kind");
    assert!(body["message"].as_str().unwrap().contains("image"));
    assert!(
        app.core
            .store
            .direct_bot_messages(&thread, "alpha-bot", 100)
            .unwrap()
            .iter()
            .all(|message| message.client_message_id != "client-image")
    );

    // An attachment from another thread/project is not ready for this parent thread.
    let (status, body) = call(
        &app,
        "POST",
        &format!("{base}/codex-bot/messages"),
        Some(send("codex-bot", "client-other", vec![other.id.clone()])),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["message"], "That attachment is not ready.");

    // The codex bot takes the image and records its kind.
    let (status, body) = call(
        &app,
        "POST",
        &format!("{base}/codex-bot/messages"),
        Some(send(
            "codex-bot",
            "client-codex-image",
            vec![image.id.clone()],
        )),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["message"]["attachments"][0]["kind"], "image");

    // A steer cannot carry attachments: refuse it before enqueue, honestly.
    let mut steer = send("codex-bot", "client-steer", vec![notes.id.clone()]);
    steer["action"] = json!(DirectBotAction::Steer);
    let (status, body) = call(
        &app,
        "POST",
        &format!("{base}/codex-bot/messages"),
        Some(steer),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(body["code"], "attachments_unsupported");
}
