use orbyn_contracts::{
    BotEffort, BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole, ModelInfo, ModelOption,
    ModelOptionValue, ProjectCrewProfileState,
};

use super::{
    NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_for_drained_failures,
};

#[tokio::test]
async fn fail_acquiring_rekicks_and_drains_follow_up_queue_items() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project = core
        .store
        .add_project(NewProject {
            path: "/project",
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    // Intentionally leave project untrusted so drain_project_queues hits fail_acquiring.
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let bot = test_bot(BotEffort::Medium);
    let profile = core
        .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
        .await
        .unwrap();

    core.crew
        .channels
        .dispatch_bot_delegation(&thread.id, &profile, &bot, "t-1", Vec::new(), 0)
        .unwrap();
    core.crew
        .channels
        .dispatch_bot_delegation(&thread.id, &profile, &bot, "t-2", Vec::new(), 0)
        .unwrap();

    core.drain_project_queues(&project.id).await;
    let (failed_count, last_error) = wait_for_drained_failures(&core, &thread.id, 2).await;
    assert_eq!(failed_count, 2);
    assert!(
        last_error
            .as_deref()
            .is_some_and(|msg| msg.contains("not trusted")),
        "{last_error:?}"
    );
    core.runs.shutdown().await;
}

#[tokio::test]
async fn start_result_error_refuses_unsupported_effort_and_drains_follow_up_queue() {
    let dir = TempDir::new();
    let model = ModelInfo {
        id: "alpha-big".into(),
        label: "Alpha Big".into(),
        description: None,
        is_default: true,
        custom: false,
        options: vec![ModelOption {
            id: "effort".into(),
            label: "Effort".into(),
            values: vec![
                ModelOptionValue {
                    id: "medium".into(),
                    label: "medium".into(),
                    default: true,
                    description: None,
                },
                ModelOptionValue {
                    id: "xhigh".into(),
                    label: "xhigh".into(),
                    default: false,
                    description: None,
                },
            ],
        }],
        input_modalities: vec!["text".into()],
        upgrade: None,
    };
    let core = stub_core(&dir, vec![model]);
    let project = core
        .store
        .add_project(NewProject {
            path: "/project",
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    // Populate known_models so enqueue_with checks effort and errors in start_result.
    let catalog = core.engines.models("alpha", false).await.unwrap();
    assert_eq!(catalog.models.len(), 1);

    let bot = test_bot(BotEffort::High);
    let profile = core
        .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
        .await
        .unwrap();

    core.crew
        .channels
        .dispatch_bot_delegation(&thread.id, &profile, &bot, "t-1", Vec::new(), 0)
        .unwrap();
    core.crew
        .channels
        .dispatch_bot_delegation(&thread.id, &profile, &bot, "t-2", Vec::new(), 0)
        .unwrap();

    core.drain_project_queues(&project.id).await;
    let (failed_count, last_error) = wait_for_drained_failures(&core, &thread.id, 2).await;
    assert_eq!(failed_count, 2);
    assert!(
        last_error
            .as_deref()
            .is_some_and(|msg| msg.contains("Effort")),
        "{last_error:?}"
    );
    core.runs.shutdown().await;
}

#[tokio::test]
async fn drain_project_queues_refuses_stale_profile_without_running_healthy_bot() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project = core
        .store
        .add_project(NewProject {
            path: "/project",
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    // Save a Ready profile directly in store with healthy Builder ("alpha") + missing Reviewer ("removed-cli").
    let builder = test_bot(BotEffort::Medium);
    let reviewer = CrewBotConfig {
        id: "reviewer".into(),
        name: "Reviewer".into(),
        role: CrewBotRole::Reviewer,
        face_shape: BotFaceShape::Hex,
        face_style: Default::default(),
        face_color: "#22C55E".into(),
        provider: "removed-cli".into(),
        model: "default".into(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let mut stale_ready = test_profile(&project.id, builder.clone());
    stale_ready.roster.push(reviewer);
    core.store
        .save_project_crew_profile(&stale_ready, "test")
        .unwrap();

    core.crew
        .channels
        .dispatch_bot_delegation(&parent.id, &stale_ready, &builder, "edit", Vec::new(), 0)
        .unwrap();
    core.drain_project_queues(&project.id).await;

    let after_profile = core.crew_project_profile(&project.id).await.unwrap();
    assert_eq!(after_profile.state, ProjectCrewProfileState::Stale);
    let bots = core.crew_thread_bots(&parent.id).unwrap();
    assert_eq!(bots.bots[0].state, BotSessionState::Dormant);
    assert_eq!(bots.bots[0].status_label, "Failed");
    assert!(bots.bots[0].worker_thread_id.is_none());
    assert!(
        bots.bots[0]
            .last_error
            .as_deref()
            .is_some_and(|e| e.contains("NoSilentModelSwap") && e.contains("removed-cli")),
        "{:?}",
        bots.bots[0]
    );
    // No worker child thread was created on the Stale profile.
    assert_eq!(
        core.store
            .list_threads(Some(&project.id), false)
            .unwrap()
            .len(),
        1
    );
    core.runs.shutdown().await;
}
