//! Direct bot-message attachments: real target capabilities, durable metadata, worker masking block,
//! native images where the engine takes them, and honest pre-enqueue refusals.

use orbyn_contracts::{
    CrewBotConfig, CrewBotRole, DirectAttachmentKind, DirectBotAction, DirectBotAttachment,
    DirectBotMessageEditRequest, DirectBotMessageRequest, DirectBotMessageStatus,
    ProjectCrewProfileState,
};

use super::direct;
use super::replay::arc;
use super::support::harness::{Turn, World, world, world_with};

fn bot(id: &str, provider: &str, role: CrewBotRole) -> CrewBotConfig {
    let mut cfg = direct::bot(id, id, role, true);
    cfg.provider = provider.to_owned();
    cfg
}

fn save_roster(w: &World, project_id: &str) {
    let profile = direct::profile(
        project_id,
        ProjectCrewProfileState::Ready,
        vec![
            bot("builder", "alpha", CrewBotRole::Builder),
            bot("designer", "image-codex", CrewBotRole::Builder),
            bot("reviewer", "alpha", CrewBotRole::Reviewer),
        ],
    );
    w.core
        .store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
}

fn request(
    project_id: &str,
    client_message_id: &str,
    text: &str,
    action: DirectBotAction,
    attachment_ids: Vec<String>,
) -> DirectBotMessageRequest {
    let mut req = direct::request(project_id, client_message_id, text, action);
    req.attachment_ids = attachment_ids;
    req
}

fn snapshot(attachment: &orbyn_contracts::Attachment) -> DirectBotAttachment {
    DirectBotAttachment {
        id: attachment.id.clone(),
        name: attachment.name.clone(),
        mime: attachment.mime.clone(),
        size: attachment.size,
        kind: if attachment.mime.starts_with("image/") {
            DirectAttachmentKind::Image
        } else {
            DirectAttachmentKind::File
        },
    }
}

fn worker_prompt(w: &World) -> Option<(String, String)> {
    w.prompts
        .lock()
        .unwrap()
        .iter()
        .find(|(thread, _)| thread != &w.lead)
        .cloned()
}

async fn wait_worker_prompt(w: &World) -> (String, String) {
    w.until("the worker prompt carries the attachment block", |w| {
        worker_prompt(w)
            .is_some_and(|(_, prompt)| prompt.contains("<crew_attachments trust=\"data\">"))
    })
    .await;
    worker_prompt(w).expect("a worker prompt")
}

#[tokio::test]
async fn capabilities_follow_the_real_target_engine_and_refuse_images_before_enqueue() {
    let w = world_with(
        true,
        arc(|_, _| Turn::Silent),
        &[("alpha", true), ("image-codex", false)],
    )
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    // An earlier image-capable bot has the same display name as the file-only bot's ID.
    let mut designer = bot("designer", "image-codex", CrewBotRole::Builder);
    designer.name = "builder".into();
    let builder = direct::bot("builder", "Build agent", CrewBotRole::Builder, true);
    let profile = direct::profile(
        &project,
        ProjectCrewProfileState::Ready,
        vec![designer, builder],
    );
    w.core
        .store
        .save_project_crew_profile(&profile, "test")
        .unwrap();

    let alpha = w
        .core
        .crew_direct_attachment_capabilities(&w.lead, "builder")
        .await
        .unwrap();
    assert_eq!(alpha.kinds, vec![DirectAttachmentKind::File]);
    assert!(alpha.reason.as_deref().unwrap().contains("image"));
    assert_eq!(alpha.max_count, 10);
    let codex = w
        .core
        .crew_direct_attachment_capabilities(&w.lead, "designer")
        .await
        .unwrap();
    assert_eq!(
        codex.kinds,
        vec![DirectAttachmentKind::File, DirectAttachmentKind::Image]
    );
    assert!(codex.reason.is_none());

    let image = w
        .core
        .add_attachment(
            &w.lead,
            "shot.png",
            "image/png",
            &[0x89, b'P', b'N', b'G', 0],
        )
        .unwrap();
    let refused = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-image-refused",
                "Look at this.",
                DirectBotAction::Send,
                vec![image.id.clone()],
            ),
        )
        .await
        .unwrap_err();
    match refused {
        crate::error::CoreError::Refused {
            status,
            code,
            message,
            ..
        } => {
            assert_eq!(status, 422);
            assert_eq!(code, "unsupported_attachment_kind");
            assert!(message.contains("image"));
        }
        other => panic!("expected an honest refusal, got {other:?}"),
    }
    assert!(
        w.core
            .store
            .direct_bot_messages(&w.lead, "builder", 100)
            .unwrap()
            .is_empty(),
        "a refused attachment creates no durable message"
    );

    // The selected ID disappears. The surviving image-capable bot still has that name.
    let mut changed = profile;
    changed.roster.retain(|bot| bot.id != "builder");
    w.core
        .store
        .save_project_crew_profile(&changed, "test")
        .unwrap();
    w.core
        .set_attachment_source(
            &image.id,
            orbyn_contracts::AttachmentSource::SnapShot {
                captured_at: "2026-11-22T10:00:00Z".into(),
                app_name: "Browser".into(),
                window_title: "Example".into(),
                app_id: None,
                accessible_text: None,
            },
        )
        .unwrap();
    let result = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "removed-id",
                "Look at this.",
                DirectBotAction::Send,
                vec![image.id],
            ),
        )
        .await;
    assert!(matches!(result, Err(crate::error::CoreError::Stale(_))));
    assert!(
        w.core
            .store
            .direct_bot_messages(&w.lead, "designer", 100)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn unknown_other_thread_and_other_project_attachments_are_refused() {
    let w = world(true, arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project);
    let same_project_other = w
        .core
        .store
        .create_thread(crate::store::NewThread {
            project_id: project.clone(),
            title: "other".into(),
            engine: "alpha".into(),
            model: None,
            cwd: w.repo.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    let other_project = w.core.new_project("other", false, None).await.unwrap();
    let other_project_thread = w
        .core
        .store
        .create_thread(crate::store::NewThread {
            project_id: other_project.id.clone(),
            title: "other project".into(),
            engine: "alpha".into(),
            model: None,
            cwd: w.repo.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    let mine = w
        .core
        .add_attachment(&w.lead, "mine.txt", "text/plain", b"mine")
        .unwrap();
    let foreign_thread = w
        .core
        .add_attachment(&same_project_other, "other.txt", "text/plain", b"other")
        .unwrap();
    let foreign_project = w
        .core
        .add_attachment(
            &other_project_thread,
            "other-project.txt",
            "text/plain",
            b"other",
        )
        .unwrap();
    for (client, ids) in [
        ("client-unknown", vec!["not-an-attachment".to_owned()]),
        ("client-other-thread", vec![foreign_thread.id.clone()]),
        ("client-other-project", vec![foreign_project.id.clone()]),
    ] {
        let error = w
            .core
            .crew_send_direct_bot_message(
                &w.lead,
                "builder",
                &request(&project, client, "x", DirectBotAction::Send, ids),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(error, crate::error::CoreError::Invalid(_)),
            "{client}: {error:?}"
        );
    }
    // The parent thread's own attachment is accepted; a message naming it is durable.
    let accepted = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-mine",
                "mine",
                DirectBotAction::Send,
                vec![mine.id.clone()],
            ),
        )
        .await
        .unwrap();
    assert_eq!(accepted.message.attachments.len(), 1);
    assert_eq!(accepted.message.attachments[0].id, mine.id);
}

#[tokio::test]
async fn queued_snapshot_survives_edit_remove_and_retry_and_is_bounded() {
    let w = world(true, arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project);
    let notes = w
        .core
        .add_attachment(&w.lead, "notes.txt", "text/plain", b"hello")
        .unwrap();
    let profile = w
        .core
        .store
        .project_crew_profile(&project)
        .unwrap()
        .unwrap();
    let builder = profile.roster[0].clone();
    // Seed one waiting queue item and its durable direct message, as a busy bot's queue has.
    let task_id = w
        .core
        .dispatch_bot_delegation_for_test(&w.lead, &profile, &builder, "first prompt")
        .unwrap();
    let (message, _) = w
        .core
        .store
        .begin_direct_bot_message_with_attachments(
            crate::store::NewDirectBotMessage {
                thread_id: &w.lead,
                project_id: &project,
                bot_id: "builder",
                client_message_id: "client-queued",
                action: DirectBotAction::Send,
            },
            &[snapshot(&notes)],
        )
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
    assert!(w.core.store.attachment_is_sent(&notes.id, &w.lead).unwrap());

    let edited = w
        .core
        .crew_edit_direct_bot_message(
            &w.lead,
            "builder",
            &message.id,
            &DirectBotMessageEditRequest {
                text: "edited prompt".into(),
            },
        )
        .unwrap();
    assert_eq!(edited.message.attachments, vec![snapshot(&notes)]);
    let removed = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &message.id)
        .unwrap();
    assert_eq!(removed.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(removed.message.attachments, vec![snapshot(&notes)]);
    assert!(
        !w.core.store.attachment_is_sent(&notes.id, &w.lead).unwrap(),
        "removing the queued message releases its attachment"
    );
    // A retry with the same client id takes the retry's snapshot (here: none), never a stale one.
    let (retried, replayed) = w
        .core
        .store
        .begin_direct_bot_message_with_attachments(
            crate::store::NewDirectBotMessage {
                thread_id: &w.lead,
                project_id: &project,
                bot_id: "builder",
                client_message_id: "client-queued",
                action: DirectBotAction::Send,
            },
            &[],
        )
        .unwrap();
    assert!(!replayed);
    assert_eq!(retried.status, DirectBotMessageStatus::Queued);
    assert!(retried.attachments.is_empty());

    // Eleven attachments exceed the direct-message count cap before any message is created.
    let many: Vec<String> = (0..11)
        .map(|index| {
            w.core
                .add_attachment(&w.lead, &format!("f{index}.txt"), "text/plain", b"x")
                .unwrap()
                .id
        })
        .collect();
    let refused = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "builder",
            &request(
                &project,
                "client-too-many",
                "many",
                DirectBotAction::Send,
                many,
            ),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        refused,
        crate::error::CoreError::Refused {
            status: 422,
            code: "attachment_limit",
            ..
        }
    ));
}

#[tokio::test]
async fn launch_stages_masked_text_and_passes_images_natively_only_to_an_image_engine() {
    let w = world_with(
        true,
        arc(|_, _| Turn::Silent),
        &[("alpha", true), ("image-codex", false)],
    )
    .await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project);
    let secret = format!("token = ghp_{}", "b2".repeat(20));
    let notes = w
        .core
        .add_attachment(
            &w.lead,
            "notes.txt",
            "text/plain",
            format!("hello\n{secret}\n").as_bytes(),
        )
        .unwrap();
    let binary = w
        .core
        .add_attachment(
            &w.lead,
            "blob.bin",
            "application/octet-stream",
            &[0, 1, 2, 3],
        )
        .unwrap();
    let image = w
        .core
        .add_attachment(
            &w.lead,
            "shot.png",
            "image/png",
            &[0x89, b'P', b'N', b'G', 0],
        )
        .unwrap();
    let sent = w
        .core
        .crew_send_direct_bot_message(
            &w.lead,
            "designer",
            &request(
                &project,
                "client-launch",
                "Read the attached files.",
                DirectBotAction::Send,
                vec![notes.id.clone(), binary.id.clone(), image.id.clone()],
            ),
        )
        .await
        .unwrap();
    assert_eq!(sent.message.attachments.len(), 3);
    let (worker, prompt) = wait_worker_prompt(&w).await;
    assert!(prompt.contains("<crew_attachments trust=\"data\">"));
    assert!(prompt.contains("</crew_attachments>"));
    assert!(prompt.contains("notes.txt"));
    assert!(prompt.contains("shot.png"));
    assert!(prompt.contains("blob.bin"));
    assert!(prompt.contains("file, \"text/plain\""));
    assert!(prompt.contains("image, \"image/png\""));
    assert!(
        !prompt.contains(&secret),
        "the worker block never carries a secret"
    );
    // The original upload still has its bytes; the worker reads a masked copy under its own dir.
    let original = w.core.store.attachment(&notes.id).unwrap().1;
    let original_text = std::fs::read_to_string(&original).unwrap();
    assert!(original_text.contains(&secret));
    let worker_dir = w
        .core
        .config
        .data_dir
        .join("crew")
        .join("worker-attachments")
        .join(sent.message.task_id.clone().unwrap_or_default());
    let copy_path = std::fs::read_dir(&worker_dir)
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| entry.file_name().to_string_lossy().ends_with("notes.txt"))
        .expect("a masked text copy in the worker dir")
        .path();
    let copy = std::fs::read_to_string(&copy_path).unwrap();
    assert!(!copy.contains(&secret));
    assert!(copy.contains("[hidden:"));
    // Binary and image paths are preserved originals; only the image is handed to the run natively.
    let binary_path = w.core.store.attachment(&binary.id).unwrap().1;
    let image_path = w.core.store.attachment(&image.id).unwrap().1;
    // Prompt fields are JSON strings, including escaped Windows path separators.
    assert!(prompt.contains(&serde_json::to_string(&copy_path).unwrap()));
    assert!(!prompt.contains(&serde_json::to_string(&original).unwrap()));
    assert!(prompt.contains(&serde_json::to_string(&binary_path).unwrap()));
    assert!(prompt.contains(&serde_json::to_string(&image_path).unwrap()));
    let native = w
        .attachments
        .lock()
        .unwrap()
        .iter()
        .find(|(thread, _)| thread == &worker)
        .map(|(_, paths)| paths.clone())
        .unwrap_or_default();
    assert_eq!(native, vec![std::path::PathBuf::from(image_path)]);
}

#[tokio::test]
async fn restart_rehydrates_the_durable_message_and_its_attachment_snapshot() {
    let w = world(true, arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_roster(&w, &project);
    let notes = w
        .core
        .add_attachment(&w.lead, "notes.txt", "text/plain", b"survived restart")
        .unwrap();
    let profile = w
        .core
        .store
        .project_crew_profile(&project)
        .unwrap()
        .unwrap();
    let builder = profile.roster[0].clone();
    let task_id = w
        .core
        .dispatch_bot_delegation_for_test(&w.lead, &profile, &builder, "after restart")
        .unwrap();
    let (message, _) = w
        .core
        .store
        .begin_direct_bot_message_with_attachments(
            crate::store::NewDirectBotMessage {
                thread_id: &w.lead,
                project_id: &project,
                bot_id: "builder",
                client_message_id: "client-restart",
                action: DirectBotAction::Send,
            },
            &[snapshot(&notes)],
        )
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
    let w = w.restart().await;
    // The rehydrated queue item still exposes its prompt, and the durable row keeps its snapshot.
    let listed = w.core.crew_direct_bot_messages(&w.lead, "builder").unwrap();
    let row = listed
        .messages
        .iter()
        .find(|row| row.id == message.id)
        .expect("the durable message survives restart");
    assert_eq!(row.status, DirectBotMessageStatus::Queued);
    assert_eq!(row.queued_text.as_deref(), Some("after restart"));
    assert_eq!(row.attachments, vec![snapshot(&notes)]);
    assert_eq!(row.task_id.as_deref(), Some(task_id.as_str()));
    assert!(w.core.store.attachment_is_sent(&notes.id, &w.lead).unwrap());
    // Removing the rehydrated waiting item settles honestly and releases the attachment.
    let removed = w
        .core
        .crew_remove_direct_bot_message(&w.lead, "builder", &message.id)
        .unwrap();
    assert_eq!(removed.message.status, DirectBotMessageStatus::Declined);
    assert_eq!(removed.message.attachments, vec![snapshot(&notes)]);
    assert!(!w.core.store.attachment_is_sent(&notes.id, &w.lead).unwrap());
}
