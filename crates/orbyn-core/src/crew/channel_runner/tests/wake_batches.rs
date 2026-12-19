use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, EngineCapabilities, EngineTier, PermissionMode, RunState,
};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, wait_until};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec, SteerMessage,
};
use crate::app::Core;
use crate::crew::channel_wake::BotWakeOutcome;
use crate::error::Result as CoreResult;
use crate::store::Admission;

#[tokio::test]
async fn human_admit_and_steer_reset_consecutive_wakes_and_stop_all_clears_batches() {
    struct SteerableDriver {
        hold: Arc<Notify>,
        steered: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait]
    impl EngineDriver for SteerableDriver {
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
            Ok(Some(ModelCatalog::engine(Vec::new())))
        }

        async fn start_run(
            &self,
            spec: RunSpec,
            events: mpsc::Sender<EngineEvent>,
        ) -> CoreResult<RunHandle> {
            let (in_tx, mut in_rx) = mpsc::unbounded_channel::<SteerMessage>();
            let hold = self.hold.clone();
            let steered = self.steered.clone();
            let wait_for_steer = spec.user_prompt.contains("hold-turn");
            let task = tokio::spawn(async move {
                if wait_for_steer {
                    if let Some(msg) = in_rx.recv().await {
                        steered.lock().unwrap().push(msg.prompt);
                    }
                    hold.notified().await;
                }
                let _ = events
                    .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                        message_id: "m".into(),
                        role: "assistant".into(),
                    }))
                    .await;
                let _ = events
                    .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
                        message_id: "m".into(),
                        delta: "ok".into(),
                    }))
                    .await;
                let _ = events
                    .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                        message_id: "m".into(),
                    }))
                    .await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            });
            Ok(RunHandle {
                cancel: CancellationToken::new(),
                task,
                input: Some(in_tx),
                control: None,
            })
        }
    }

    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let hold = Arc::new(Notify::new());
    let steered = Arc::new(Mutex::new(Vec::new()));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.engines.register(Arc::new(SteerableDriver {
        hold: hold.clone(),
        steered: steered.clone(),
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
    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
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

    // Exhaust consecutive wakes (count = 1 with cap = 1).
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.register_delegation(&parent.id, "r-w1", "t-w1");
        reg.wake
            .on_parent_run_ended(&parent.id, "r-w1", RunState::Completed, 1);
        assert!(
            reg.wake
                .on_bot_settled(
                    &parent.id,
                    BotWakeOutcome {
                        review_notice: None,
                        bot_id: "builder".into(),
                        bot_name: "Builder".into(),
                        task_id: "t-w1".into(),
                        status: "Done".into(),
                        summary: Some("ok".into()),
                        error: None,
                    },
                    1,
                )
                .ready
                .is_some()
        );
        assert_eq!(reg.wake.consecutive_wakes_for(&parent.id), 1);
    }

    // 1. Normal human turn via `admit` on idle thread resets consecutive_wakes.
    let run1 = core.runs.admit(&parent.id, "hello human", "user").unwrap();
    wait_until(200, Duration::from_millis(10), || {
        core.store
            .run(&run1.id)
            .unwrap()
            .state
            .is_terminal()
            .then_some(())
    })
    .await;
    assert_eq!(
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .consecutive_wakes_for(&parent.id),
        0,
        "admit_asked must reset consecutive_wakes on human turn"
    );

    // 2. Live human `steer` resets consecutive_wakes too.
    let run2 = core.runs.admit(&parent.id, "hold-turn", "user").unwrap();
    wait_until(200, Duration::from_millis(10), || {
        (core.store.run(&run2.id).unwrap().state == RunState::Running).then_some(())
    })
    .await;
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.register_delegation(&parent.id, "r-w2", "t-w2");
        reg.wake
            .on_parent_run_ended(&parent.id, "r-w2", RunState::Completed, 1);
        reg.wake.on_bot_settled(
            &parent.id,
            BotWakeOutcome {
                review_notice: None,
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                task_id: "t-w2".into(),
                status: "Done".into(),
                summary: Some("ok".into()),
                error: None,
            },
            1,
        );
        assert_eq!(reg.wake.consecutive_wakes_for(&parent.id), 1);
    }
    core.runs
        .steer(&parent.id, None, "redirect please")
        .unwrap();
    assert_eq!(
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .consecutive_wakes_for(&parent.id),
        0,
        "steer must reset consecutive_wakes on human steer"
    );
    hold.notify_waiters();
    wait_until(200, Duration::from_millis(10), || {
        core.store
            .run(&run2.id)
            .unwrap()
            .state
            .is_terminal()
            .then_some(())
    })
    .await;

    // 3. `ThreadChannelService::stop_all` clears pending ChannelWakeCoordinator batches.
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.register_delegation(&parent.id, "r-stop", "t-stop");
    }
    core.persist_crew_wake_state();
    assert!(
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .has_pending_batches(&parent.id)
    );
    core.crew.channels.stop_all(&parent.id);
    assert!(
        !core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .has_pending_batches(&parent.id),
        "stop_all must clear ChannelWakeCoordinator batches"
    );
    assert_eq!(core.store.crew_channel_wake_state().unwrap(), None);

    core.runs.shutdown().await;
}

#[tokio::test]
async fn wake_batches_persist_across_core_restart_and_prune_interrupted_parent_runs() {
    let dir = TempDir::new();
    let data_dir = dir.path().join("data");
    let make_config = || {
        let mut config = CoreConfig::new(data_dir.clone(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        config
    };

    let core1 = Arc::new(Core::open(make_config()).unwrap());
    let project = core1
        .store
        .add_project(NewProject {
            path: "/project",
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core1.store.trust_project(&project.id, "test").unwrap();
    let parent = core1
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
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
    let dead_parent = core1
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "dead-chief".into(),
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

    let completed_run = core1
        .store
        .admit_run(Admission {
            thread_id: &parent.id,
            prompt: "delegate two bots",
            actor: "user",
        })
        .unwrap();
    core1
        .store
        .finish_run(&completed_run.id, RunState::Completed, None)
        .unwrap();

    let crashed_run = core1
        .store
        .admit_run(Admission {
            thread_id: &dead_parent.id,
            prompt: "interrupted parent",
            actor: "user",
        })
        .unwrap();
    core1.store.mark_starting(&crashed_run.id).unwrap();
    core1.store.mark_running(&crashed_run.id).unwrap();

    {
        let mut reg = core1.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&parent.id, &completed_run.id, "t-1");
        reg.wake
            .register_delegation(&parent.id, &completed_run.id, "t-2");
        reg.wake.on_bot_settled(
            &parent.id,
            BotWakeOutcome {
                review_notice: None,
                bot_id: "review".into(),
                bot_name: "Reviewer".into(),
                task_id: "t-1".into(),
                status: "Done".into(),
                summary: Some("Before restart.".into()),
                error: None,
            },
            20,
        );
        reg.wake
            .register_delegation(&dead_parent.id, &crashed_run.id, "t-dead");
    }
    core1.persist_crew_wake_state();
    core1.runs.shutdown().await;
    drop(core1);

    // Reopen daemon on the same SQLite database.
    let core2 = Arc::new(Core::open(make_config()).unwrap());
    // Interrupted parent batch must be pruned on startup reconciliation.
    assert!(
        !core2
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .has_pending_batches(&dead_parent.id),
        "interrupted parent batch must be pruned on restart"
    );
    // Completed parent batch must be restored with parent_ended reconciled to true.
    let wake = {
        let mut reg = core2.crew.channel_runs.lock().unwrap();
        reg.wake
            .on_bot_settled(
                &parent.id,
                BotWakeOutcome {
                    review_notice: None,
                    bot_id: "build".into(),
                    bot_name: "Builder".into(),
                    task_id: "t-2".into(),
                    status: "Done".into(),
                    summary: Some("After restart.".into()),
                    error: None,
                },
                20,
            )
            .ready
            .expect("restored batch must wake once remaining bot settles after restart")
            .prompt
    };
    assert!(wake.contains("count=\"2\""), "{wake}");
    assert!(
        wake.contains("Before restart.") && wake.contains("After restart."),
        "{wake}"
    );

    core2.runs.shutdown().await;
}

#[tokio::test]
async fn channel_task_turns_and_launch_snapshots_persist_across_restart() {
    use crate::crew::channel_runner::LastLaunchTurns;
    use orbyn_contracts::CrewExecutionPolicy;

    let dir = TempDir::new();
    let data_dir = dir.path().join("data");
    let make_config = || {
        let mut config = CoreConfig::new(data_dir.clone(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        config
    };
    let core1 = Arc::new(Core::open(make_config()).unwrap());
    let project = core1
        .store
        .add_project(NewProject {
            path: "/project",
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = core1
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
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
    assert_eq!(
        core1
            .crew
            .channels
            .record_task_turn_started(&thread.id, "task-persist"),
        1
    );
    assert_eq!(
        core1
            .crew
            .channels
            .record_task_turn_started(&thread.id, "task-persist"),
        2
    );
    // Concurrent starts across tasks must serialize full-map snapshots and never revert a key.
    let channels = core1.crew.channels.clone();
    let thread_id = thread.id.clone();
    std::thread::scope(|scope| {
        for worker in 0..8 {
            let channels = channels.clone();
            let thread_id = thread_id.clone();
            scope.spawn(move || {
                for n in 0..25 {
                    let task = if (worker + n) % 2 == 0 {
                        "task-persist"
                    } else {
                        "task-other"
                    };
                    channels.record_task_turn_started(&thread_id, task);
                }
            });
        }
    });
    assert_eq!(channels.task_turns_used(&thread.id, "task-persist"), 102);
    assert_eq!(channels.task_turns_used(&thread.id, "task-other"), 100);
    core1
        .crew
        .channel_runs
        .lock()
        .unwrap()
        .retain_last_launch_turns(
            "task-persist",
            LastLaunchTurns {
                execution_policy: CrewExecutionPolicy::default(),
                turn_budget: 20,
                turns_used: 2,
                turn_budget_hit: false,
            },
        );
    drop(channels);
    core1.runs.shutdown().await;
    drop(core1);

    let core2 = Arc::new(Core::open(make_config()).unwrap());
    assert_eq!(
        core2
            .crew
            .channels
            .task_turns_used(&thread.id, "task-persist"),
        102,
        "the task turn window counter survives a restart"
    );
    assert_eq!(
        core2
            .crew
            .channels
            .task_turns_used(&thread.id, "task-other"),
        100,
        "concurrent task snapshots do not revert each other across restart"
    );
    let snapshot = core2
        .crew
        .channel_runs
        .lock()
        .unwrap()
        .last_launch_turns("task-persist")
        .expect("the bounded last-launch snapshot survives a restart");
    assert_eq!(snapshot.turn_budget, 20);
    assert_eq!(snapshot.turns_used, 2);
    assert!(!snapshot.turn_budget_hit);
    core2.runs.shutdown().await;
}
