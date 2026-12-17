use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AuthState, BotEffort, CrewBotRole, DelegationOrigin, EngineCapabilities, EngineTier,
    PermissionMode, ProjectCrewProfile, ProjectCrewProfileState, RunState, UpdateThread,
};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_until};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::crew::channel_wake::BotWakeOutcome;
use crate::error::Result as CoreResult;
use crate::store::Admission;

#[tokio::test]
async fn channel_run_ended_records_wake_even_when_drain_settle_errors_and_rolls_back_enqueue_err() {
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
    let child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "child-a".into(),
            engine: "alpha".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let child_run = core
        .store
        .admit_run(Admission {
            thread_id: &child.id,
            prompt: "task a",
            actor: "crew",
        })
        .unwrap();
    core.store
        .finish_run(&child_run.id, RunState::Failed, Some("boom"))
        .unwrap();

    // Register a 2-bot batch, parent completed. Bot A is in `active_by_child`, but its
    // `BotDrainScheduler` session is NOT active (so `settle_interrupted_turn` returns Err!).
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.register_delegation(&parent.id, "run-p", "task-a");
        reg.wake.register_delegation(&parent.id, "run-p", "task-b");
        reg.wake
            .on_parent_run_ended(&parent.id, "run-p", RunState::Completed, 20);
        reg.active_by_child.insert(
            child.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: parent.id.clone(),
                project_id: project.id.clone(),
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: "task-a".into(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-p".into()),
                caller_thread_id: None,
                worktree: None,
                owned_paths: Vec::new(),
                engine: "claude".into(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 0,
                step_count: 0,
                turn_budget_hit: false,
            },
        );
    }

    // Must NOT early-return before recording task-a's wake outcome!
    core.crew_channel_run_ended(&child.id, &child_run.id).await;

    // Settling sibling task-b must now flush the 2-bot batch.
    let wake = {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .on_bot_settled(
                &parent.id,
                BotWakeOutcome {
                    review_notice: None,
                    bot_id: "review".into(),
                    bot_name: "Reviewer".into(),
                    task_id: "task-b".into(),
                    status: "Done".into(),
                    summary: Some("Sibling done.".into()),
                    error: None,
                },
                20,
            )
            .ready
            .expect("multi-bot batch must not be wedged by settle_interrupted_turn Err")
            .prompt
    };
    assert!(wake.contains("count=\"2\""), "{wake}");
    assert!(wake.contains("task-a") && wake.contains("task-b"), "{wake}");

    // Enqueue failure on an archived thread rolls back consecutive_wakes rather than burning budget.
    let archived = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "archived".into(),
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
    core.store
        .update_thread(
            &archived.id,
            &UpdateThread {
                archived: Some(true),
                ..Default::default()
            },
            "test",
        )
        .unwrap();
    let transition = {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&archived.id, "run-arch", "task-arch");
        reg.wake
            .on_parent_run_ended(&archived.id, "run-arch", RunState::Completed, 2);
        reg.wake.on_bot_settled(
            &archived.id,
            BotWakeOutcome {
                review_notice: None,
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                task_id: "task-arch".into(),
                status: "Done".into(),
                summary: Some("done".into()),
                error: None,
            },
            2,
        )
    };
    assert!(transition.ready.is_some());
    core.enqueue_cos_wake_if_ready(&archived.id, transition);
    assert_eq!(
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .consecutive_wakes_for(&archived.id),
        0,
        "failed enqueue_crew_note must not burn consecutive_wakes"
    );

    core.runs.shutdown().await;
}

#[tokio::test]
async fn team_channel_parent_crew_note_is_judged_by_work_while_human_turn_still_needs_reply() {
    struct SilentDriver;

    #[async_trait]
    impl EngineDriver for SilentDriver {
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
            _: RunSpec,
            events: mpsc::Sender<EngineEvent>,
        ) -> CoreResult<RunHandle> {
            let task = tokio::spawn(async move {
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
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.engines.register(Arc::new(SilentDriver));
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
            title: "team-parent".into(),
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
    core.crew_save_project_profile(
        &project.id,
        test_profile(&project.id, test_bot(BotEffort::Default)),
    )
    .await
    .unwrap();
    // Verify this Team-mode parent has NO legacy `crew_runs` row.
    assert!(!core.store.is_crew_thread(&parent.id).unwrap());

    // 1. Internal `crew_note` auto-wake run completes even with silent output (`judged_by_work = true`).
    core.runs
        .enqueue_crew_note(
            &parent.id,
            "<crew-bot-results batch_run_id=\"r1\" count=\"1\" trust=\"data\">\n- Builder Done\n</crew-bot-results>",
            &[],
        )
        .unwrap();
    wait_until(200, Duration::from_millis(10), || {
        let t = core.store.thread(&parent.id).unwrap();
        (t.active_run.is_none() && t.last_run_state.is_some()).then_some(())
    })
    .await;
    assert_eq!(
        core.store.thread(&parent.id).unwrap().last_run_state,
        Some(RunState::Completed),
        "Team-mode channel parent crew_note run must be judged_by_work"
    );

    // 2. Human turn on the same Team-mode parent still fails with "No reply" when silent.
    let human_run = core
        .runs
        .admit(&parent.id, "what happened?", "user")
        .unwrap();
    wait_until(200, Duration::from_millis(10), || {
        core.store
            .run(&human_run.id)
            .unwrap()
            .state
            .is_terminal()
            .then_some(())
    })
    .await;
    let ended = core.store.run(&human_run.id).unwrap();
    assert_eq!(ended.state, RunState::Failed, "{ended:?}");
    assert!(
        ended
            .error
            .as_deref()
            .is_some_and(|m| m.starts_with("No reply")),
        "{ended:?}"
    );

    core.runs.shutdown().await;
}

fn project_for(core: &Arc<Core>) -> String {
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
    project.id
}

async fn save_wake_profile(
    core: &Arc<Core>,
    project_id: &str,
    turn_budget: u32,
    chief_wake_ceiling: Option<u32>,
) -> ProjectCrewProfile {
    let mut profile = test_profile(project_id, test_bot(BotEffort::Default));
    profile.turn_budget = turn_budget;
    profile.chief_wake_ceiling = chief_wake_ceiling;
    core.crew_save_project_profile(project_id, profile)
        .await
        .unwrap()
}

#[tokio::test]
async fn project_wake_cap_reads_chief_ceiling_independently_of_turn_budget() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project_id = project_for(&core);

    // A ceiling below the turn window caps wakes.
    let low_ceiling = save_wake_profile(&core, &project_id, 20, Some(1)).await;
    assert_eq!(low_ceiling.turn_budget, 20);
    assert_eq!(low_ceiling.chief_wake_ceiling, Some(1));
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 1);

    // A turn window below the ceiling never lowers the wake cap.
    let low_window = save_wake_profile(&core, &project_id, 1, Some(20)).await;
    assert_eq!(low_window.turn_budget, 1);
    assert_eq!(low_window.chief_wake_ceiling, Some(20));
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 20);

    // Changing the bot turn window with the field omitted leaves the cap unchanged.
    let edited = save_wake_profile(&core, &project_id, 50, None).await;
    assert_eq!(edited.turn_budget, 50);
    assert_eq!(edited.chief_wake_ceiling, Some(20));
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 20);

    // Zero is rejected and does not disturb the pinned ceiling.
    let mut zero = test_profile(&project_id, test_bot(BotEffort::Default));
    zero.chief_wake_ceiling = Some(0);
    let error = core
        .crew_save_project_profile(&project_id, zero)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("chief_wake_ceiling must be at least 1"),
        "{error}"
    );
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 20);

    core.runs.shutdown().await;
}

#[tokio::test]
async fn legacy_profile_get_and_wake_cap_use_migrated_ceiling_and_save_pins_it() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project_id = project_for(&core);
    let legacy: ProjectCrewProfile = serde_json::from_value(json!({
        "project_id": project_id.clone(),
        "state": "ready",
        "roster": [{
            "id": "builder",
            "name": "Builder",
            "role": "builder",
            "face_shape": "squircle",
            "face_color": "#4F8EF7",
            "provider": "alpha",
            "model": "default",
            "effort": "medium",
            "enabled": true
        }],
        "max_parallel_bots": 4,
        "turn_budget": 40,
        "cleanup_worktrees": true,
        "max_depth": 1
    }))
    .unwrap();
    assert_eq!(legacy.chief_wake_ceiling, None);
    core.store
        .save_project_crew_profile(&legacy, "test")
        .unwrap();

    let profile = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(profile.state, ProjectCrewProfileState::Ready);
    assert_eq!(profile.turn_budget, 40);
    assert_eq!(profile.chief_wake_ceiling, Some(40));
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 40);

    // Saving a changed bot window with the field omitted keeps the pinned ceiling of 40.
    let saved = save_wake_profile(&core, &project_id, 10, None).await;
    assert_eq!(saved.turn_budget, 10);
    assert_eq!(saved.chief_wake_ceiling, Some(40));
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 40);

    core.runs.shutdown().await;
}

#[tokio::test]
async fn new_profile_saved_without_ceiling_pins_independent_default_twenty() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project_id = project_for(&core);

    let saved = save_wake_profile(&core, &project_id, 10, None).await;
    assert_eq!(saved.turn_budget, 10);
    assert_eq!(saved.chief_wake_ceiling, Some(20));
    let profile = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(profile.chief_wake_ceiling, Some(20));
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 20);

    core.runs.shutdown().await;
}
