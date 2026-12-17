use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, BotSessionState, CrewThreadMode, EngineCapabilities,
    EngineTier, ModelInfo, ModelOption, ModelOptionValue, PermissionMode, ProjectCrewProfileState,
    ThreadPostRequest,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_until};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::profile::ProjectCrewStore;
use crate::error::Result as CoreResult;

#[tokio::test]
async fn should_hide_legacy_crew_route_tracks_ready_team_mode_and_enabled_roster() {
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

    // Unconfigured -> false.
    assert!(!core.should_hide_legacy_crew_route(&thread.id));

    // Ready + Team + enabled bot -> true.
    let profile = core
        .crew_save_project_profile(
            &project.id,
            test_profile(&project.id, test_bot(BotEffort::Medium)),
        )
        .await
        .unwrap();
    assert!(core.should_hide_legacy_crew_route(&thread.id));

    // Per-thread Solo -> false.
    let global = ProjectCrewStore::new(core.store.clone())
        .global_settings()
        .unwrap();
    core.crew
        .channels
        .post(
            &thread.id,
            &ThreadPostRequest {
                project_id: project.id.clone(),
                text: "quick question".into(),
                mode: Some(CrewThreadMode::Solo),
                reply_to_task_id: None,
                run_solo_once: false,
                estimated_files: None,
                requires_new_test: false,
                target_bot_id: None,
            },
            &profile,
            &global,
        )
        .unwrap();
    assert!(!core.should_hide_legacy_crew_route(&thread.id));

    // Per-thread back to Team -> true.
    core.crew
        .channels
        .post(
            &thread.id,
            &ThreadPostRequest {
                project_id: project.id.clone(),
                text: "back to team".into(),
                mode: Some(CrewThreadMode::Team),
                reply_to_task_id: None,
                run_solo_once: false,
                estimated_files: None,
                requires_new_test: false,
                target_bot_id: None,
            },
            &profile,
            &global,
        )
        .unwrap();
    assert!(core.should_hide_legacy_crew_route(&thread.id));

    // Profile default Solo on a fresh thread -> false.
    let fresh_thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "fresh".into(),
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
    let mut solo_profile = test_profile(&project.id, test_bot(BotEffort::Medium));
    solo_profile.default_thread_mode = Some(CrewThreadMode::Solo);
    core.crew_save_project_profile(&project.id, solo_profile)
        .await
        .unwrap();
    assert!(!core.should_hide_legacy_crew_route(&fresh_thread.id));

    // Stale profile -> false.
    let mut stale_profile = test_profile(&project.id, test_bot(BotEffort::Medium));
    stale_profile.state = ProjectCrewProfileState::Stale;
    core.store
        .save_project_crew_profile(&stale_profile, "test")
        .unwrap();
    assert!(!core.should_hide_legacy_crew_route(&thread.id));

    // Ready + Team with 0 enabled bots -> false.
    let mut disabled_bot = test_bot(BotEffort::Medium);
    disabled_bot.enabled = false;
    let zero_enabled = test_profile(&project.id, disabled_bot);
    core.store
        .save_project_crew_profile(&zero_enabled, "test")
        .unwrap();
    assert!(!core.should_hide_legacy_crew_route(&thread.id));

    core.runs.shutdown().await;
}

#[tokio::test]
async fn reusing_worker_thread_with_bot_effort_default_clears_stale_persisted_effort() {
    struct CapturingDriver {
        models: Vec<ModelInfo>,
        recorded_efforts: Arc<Mutex<Vec<Option<String>>>>,
    }

    #[async_trait]
    impl EngineDriver for CapturingDriver {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: "alpha".into(),
                name: "Alpha".into(),
                tier: EngineTier::Acp,
                capabilities: EngineCapabilities {
                    streaming: true,
                    approvals: true,
                    resume: true,
                    mcp: true,
                    sandbox: true,
                    managed: true,
                    skill_delivery: Vec::new(),
                    permission_modes: PermissionMode::ALL.to_vec(),
                    ..Default::default()
                },
            }
        }

        async fn probe(&self) -> EngineProbe {
            EngineProbe {
                path: std::env::current_exe().ok(),
                version: Some("1.0.0".into()),
                auth: Some(AuthState::NotApplicable),
                ..EngineProbe::default()
            }
        }

        async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
            Ok(Some(ModelCatalog::engine(self.models.clone())))
        }

        async fn start_run(
            &self,
            spec: RunSpec,
            events: mpsc::Sender<EngineEvent>,
        ) -> CoreResult<RunHandle> {
            self.recorded_efforts
                .lock()
                .unwrap()
                .push(spec.effort.clone());
            let task = tokio::spawn(async move {
                let _ = events
                    .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                        message_id: "m1".into(),
                        role: "assistant".into(),
                    }))
                    .await;
                let _ = events
                    .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
                        message_id: "m1".into(),
                        delta: "ok".into(),
                    }))
                    .await;
                let _ = events
                    .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                        message_id: "m1".into(),
                    }))
                    .await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            });
            Ok(RunHandle {
                cancel: CancellationToken::new(),
                task,
                input: None,
                control: None,
            })
        }
    }

    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let recorded_efforts = Arc::new(Mutex::new(Vec::new()));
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

    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.engines.register(Arc::new(CapturingDriver {
        models: vec![model],
        recorded_efforts: recorded_efforts.clone(),
    }));
    core.runs.ensure_crew_bound(&core);
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();

    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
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
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    core.engines.models("alpha", false).await.unwrap();

    // 1. First run with BotEffort::ExtraHigh persists "xhigh" onto the child thread.
    let mut bot_xhigh = test_bot(BotEffort::ExtraHigh);
    // The resolver matches legacy effort labels against the exact model's advertised options.
    bot_xhigh.model = "alpha-big".into();
    let profile_xhigh = core
        .crew_save_project_profile(&project.id, test_profile(&project.id, bot_xhigh.clone()))
        .await
        .unwrap();
    core.crew
        .channels
        .dispatch_bot_delegation(&thread.id, &profile_xhigh, &bot_xhigh, "t-1", Vec::new(), 0)
        .unwrap();
    core.drain_project_queues(&project.id).await;

    let child_id = wait_until(200, Duration::from_millis(10), || {
        let bots = core.crew_thread_bots(&thread.id).unwrap();
        if let Some(bot) = bots.bots.iter().find(|b| b.bot_id == "builder")
            && bot.state == BotSessionState::Dormant
            && bot.queue_depth == 0
        {
            assert_eq!(
                bot.status_label, "Done",
                "first worker run failed: {:?}",
                bot.last_error
            );
            Some(bot.worker_thread_id.clone())
        } else {
            None
        }
    })
    .await
    .flatten()
    .unwrap_or_else(|| {
        panic!(
            "first worker run did not finish: bots={:?} events={:?}",
            core.crew_thread_bots(&thread.id),
            core.store.events_after(&thread.id, 0, 100)
        )
    });
    assert_eq!(
        core.store.thread(&child_id).unwrap().effort.as_deref(),
        Some("xhigh")
    );

    // 2. Switch bot to BotEffort::Default and dispatch on the same reused worker thread.
    let mut bot_default = test_bot(BotEffort::Default);
    bot_default.model = "alpha-big".into();
    let profile_default = core
        .crew_save_project_profile(&project.id, test_profile(&project.id, bot_default.clone()))
        .await
        .unwrap();
    core.crew
        .channels
        .dispatch_bot_delegation(
            &thread.id,
            &profile_default,
            &bot_default,
            "t-2",
            Vec::new(),
            0,
        )
        .unwrap();
    core.drain_project_queues(&project.id).await;

    wait_until(200, Duration::from_millis(10), || {
        let events = core.store.events_after(&thread.id, 0, 100).unwrap();
        let done_count = events
            .iter()
            .filter(|row| {
                matches!(
                    &row.event,
                    AgUiEvent::Custom { name, value }
                        if name == "crew.bot_result" && value["status"] == "Done"
                )
            })
            .count();
        (done_count >= 2).then_some(())
    })
    .await;

    let reused_child = core.store.thread(&child_id).unwrap();
    assert_eq!(
        reused_child.effort, None,
        "stale persisted effort must be cleared when switching back to BotEffort::Default"
    );
    let captured = recorded_efforts.lock().unwrap().clone();
    assert_eq!(captured, vec![Some("xhigh".to_owned()), None]);

    core.runs.shutdown().await;
}
