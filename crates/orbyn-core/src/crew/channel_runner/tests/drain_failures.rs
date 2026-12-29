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
    let bot = test_bot(BotEffort::Default);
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
        context_window: None,
        supports_tools: None,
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

/// A profile whose legacy six-label effort has no unique advertised match is held before launch,
/// and the follow-up queue item drains to the same failure instead of silently defaulting.
#[tokio::test]
async fn ambiguous_legacy_effort_is_held_with_a_clear_reason_and_queue_drains() {
    let dir = TempDir::new();
    // An empty catalog advertises no effort values, so legacy Medium has no unique match.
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
        last_error.as_deref().is_some_and(|msg| {
            msg.contains("saved Effort 'Medium'") && msg.contains("no unique match")
        }),
        "{last_error:?}"
    );
    // The hold happens before any engine run starts: no child run was launched.
    assert!(
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .active_by_child
            .is_empty()
    );
    core.runs.shutdown().await;
}

/// A saved selection record naming a model the provider no longer offers fails acquiring; the run
/// is never silently sent with the engine default or a legacy label.
#[tokio::test]
async fn stale_saved_selection_model_is_refused_not_silently_defaulted() {
    let dir = TempDir::new();
    // An authoritative catalog that no longer offers the configured model: the profile staleness
    // gate and the resolver both refuse rather than defaulting.
    let model = ModelInfo {
        id: "alpha-big".into(),
        label: "Alpha Big".into(),
        description: None,
        is_default: true,
        custom: false,
        options: vec![],
        input_modalities: vec!["text".into()],
        context_window: None,
        supports_tools: None,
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
    // Seed Ready directly so the stale model id reaches drain; the record agrees with the legacy
    // fields and wins, then fails the live catalog check.
    let mut bot = test_bot(BotEffort::Default);
    bot.model = "gone-model".into();
    let profile = test_profile(&project.id, bot.clone());
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    let record = orbyn_contracts::SelectionRecord {
        version: orbyn_contracts::SELECTION_RECORD_VERSION,
        provider: "alpha".into(),
        model: "gone-model".into(),
        effort: None,
        options: Default::default(),
        identity: None,
        legacy_original: None,
    };
    core.save_crew_bot_selection(Some(&project.id), "builder", Some(&record))
        .unwrap();
    core.crew
        .channels
        .dispatch_bot_delegation(&thread.id, &profile, &bot, "t-1", Vec::new(), 0)
        .unwrap();
    core.drain_project_queues(&project.id).await;
    let (failed_count, last_error) = wait_for_drained_failures(&core, &thread.id, 1).await;
    assert_eq!(failed_count, 1);
    assert!(
        last_error
            .as_deref()
            .is_some_and(|msg| { msg.contains("NoSilentModelSwap") && msg.contains("gone-model") }),
        "{last_error:?}"
    );
    core.runs.shutdown().await;
}

/// A queue item's own provider/model/effort override (e.g. an inherited sub-worker configuration)
/// resolves as that override; without a unique advertised match it is held, never silently run
/// with the profile bot's default.
#[tokio::test]
async fn bot_item_override_with_no_valid_selection_fails_instead_of_silently_defaulting() {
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
    // The profile bot is Default; the queued item overrides effort to High with no catalog match.
    let profile_bot = test_bot(BotEffort::Default);
    let profile = core
        .crew_save_project_profile(&project.id, test_profile(&project.id, profile_bot.clone()))
        .await
        .unwrap();
    let override_bot = test_bot(BotEffort::High);
    core.crew
        .channels
        .dispatch_bot_delegation(&thread.id, &profile, &override_bot, "t-1", Vec::new(), 0)
        .unwrap();
    core.drain_project_queues(&project.id).await;
    let (failed_count, last_error) = wait_for_drained_failures(&core, &thread.id, 1).await;
    assert_eq!(failed_count, 1);
    assert!(
        last_error.as_deref().is_some_and(|msg| {
            msg.contains("saved Effort 'High'") && msg.contains("no unique match")
        }),
        "{last_error:?}"
    );
    assert!(
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .active_by_child
            .is_empty(),
        "the override must be held before a run starts"
    );
    core.runs.shutdown().await;
}

#[tokio::test]
async fn drain_skips_pass_without_staling_profile_when_engine_statuses_fail() {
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
    let bot = test_bot(BotEffort::Default);
    let profile = test_profile(&project.id, bot.clone());
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    core.crew
        .channels
        .dispatch_bot_delegation(&thread.id, &profile, &bot, "t-1", Vec::new(), 0)
        .unwrap();

    // Force `self.engines.statuses(false)` to fail via `list_custom_engines()`.
    core.store
        .writer_for_test()
        .execute_batch("DROP TABLE custom_engines;")
        .unwrap();

    core.drain_project_queues(&project.id).await;

    let stored = core
        .store
        .project_crew_profile(&project.id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.state,
        ProjectCrewProfileState::Ready,
        "engine status read error must not durably flip a Ready profile to Stale"
    );
    let snap = core.crew.bot_drain.snapshot(&thread.id, "builder").unwrap();
    assert_eq!(
        snap.state,
        BotSessionState::Queued,
        "queued task must remain Queued when status lookup fails"
    );
    core.runs.shutdown().await;
}

#[tokio::test]
async fn drain_skips_pass_without_failing_global_bot_when_global_settings_damaged() {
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
    let project_bot = test_bot(BotEffort::Default);
    let profile = core
        .crew_save_project_profile(&project.id, test_profile(&project.id, project_bot))
        .await
        .unwrap();
    let mut global_bot = test_bot(BotEffort::Default);
    global_bot.id = "global-helper".into();
    global_bot.name = "Global Helper".into();
    core.crew
        .channels
        .dispatch_bot_delegation(&thread.id, &profile, &global_bot, "t-1", Vec::new(), 0)
        .unwrap();

    // Corrupt `crew_global_settings` JSON so `crew_store.global_settings()` returns Err.
    core.store
        .writer_for_test()
        .execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('crew_global_settings', '{corrupt')",
            [],
        )
        .unwrap();

    core.drain_project_queues(&project.id).await;

    let snap = core
        .crew
        .bot_drain
        .snapshot(&thread.id, "global-helper")
        .unwrap();
    assert_eq!(
        snap.state,
        BotSessionState::Queued,
        "damaged global settings must abort drain pass instead of failing inherited global bots"
    );
    core.runs.shutdown().await;
}
