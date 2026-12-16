use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, BotSessionState, EngineCapabilities, EngineTier,
    ModelSelection, PermissionMode, RunState, WorkspaceSetup,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{
    NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_for_drained_failures,
    wait_until,
};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::error::Result as CoreResult;

#[tokio::test]
async fn reused_child_thread_drops_stale_queue_and_resets_session_after_failure() {
    type RecordedRun = (String, Option<String>);

    struct RecordingRetryDriver {
        calls: Arc<Mutex<Vec<RecordedRun>>>,
    }

    #[async_trait]
    impl EngineDriver for RecordingRetryDriver {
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
            let attempt = {
                let mut calls = self.calls.lock().unwrap();
                calls.push((spec.prompt.clone(), spec.resume.clone()));
                calls.len()
            };
            let task = tokio::spawn(async move {
                if attempt == 1 {
                    let _ = events
                        .send(EngineEvent::Session("sess-failed-1".into()))
                        .await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Failed(
                            "ECONNREFUSED".into(),
                        )))
                        .await;
                } else {
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                            message_id: "m2".into(),
                            role: "assistant".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
                            message_id: "m2".into(),
                            delta: "fresh ok".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                            message_id: "m2".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                }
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
    let calls = Arc::new(Mutex::new(Vec::new()));
    core.engines.register(Arc::new(RecordingRetryDriver {
        calls: calls.clone(),
    }));
    core.runs.ensure_crew_bound(&core);
    core.workspace
        .setup(WorkspaceSetup {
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

    let bot = test_bot(BotEffort::Default);
    let profile = core
        .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
        .await
        .unwrap();

    // 1. First task fails after recording engine_session `sess-failed-1`.
    core.crew
        .channels
        .dispatch_bot_delegation(
            &parent.id,
            &profile,
            &bot,
            "FIRST_TASK_ALPHA",
            Vec::new(),
            0,
        )
        .unwrap();
    core.drain_project_queues(&project.id).await;
    wait_for_drained_failures(&core, &parent.id, 1).await;

    let child_id = core
        .crew_thread_bots(&parent.id)
        .unwrap()
        .bots
        .into_iter()
        .find(|b| b.bot_id == "builder")
        .and_then(|b| b.worker_thread_id)
        .expect("child thread id recorded");
    assert_eq!(
        core.store.engine_session(&child_id).unwrap().as_deref(),
        Some("sess-failed-1")
    );
    assert_eq!(
        core.store.thread(&child_id).unwrap().last_run_state,
        Some(RunState::Failed)
    );

    // Simulate a stale queued prompt left on the child thread before the next delegation.
    core.store
        .enqueue(
            &child_id,
            "STALE_QUEUED_PROMPT",
            &[],
            &ModelSelection::default(),
        )
        .unwrap();
    assert_eq!(core.store.list_queue(&child_id).unwrap().len(), 1);

    // 2. Second task reuses `child_id`: must drop the stale queue entry, clear engine_session,
    // and send only the second task prompt without resuming the failed session.
    core.crew
        .channels
        .dispatch_bot_delegation(
            &parent.id,
            &profile,
            &bot,
            "SECOND_TASK_BETA",
            Vec::new(),
            0,
        )
        .unwrap();
    core.drain_project_queues(&project.id).await;

    let finished = wait_until(200, Duration::from_millis(10), || {
        let bots = core.crew_thread_bots(&parent.id).unwrap();
        bots.bots
            .iter()
            .find(|b| b.bot_id == "builder")
            .is_some_and(|b| {
                b.state == BotSessionState::Dormant
                    && b.queue_depth == 0
                    && b.status_label == "Done"
            })
            .then_some(())
    })
    .await
    .is_some();
    assert!(
        finished,
        "second task on reused child thread did not finish"
    );
    assert!(core.store.list_queue(&child_id).unwrap().is_empty());

    let recorded = calls.lock().unwrap().clone();
    assert_eq!(
        recorded.len(),
        2,
        "expected exactly 2 runs, got {recorded:?}"
    );
    let (second_prompt, second_resume) = &recorded[1];
    assert_eq!(
        second_resume.as_deref(),
        None,
        "failed engine session must be cleared before retrying on reused child"
    );
    assert!(
        second_prompt.contains("SECOND_TASK_BETA"),
        "second run prompt missing new task: {second_prompt}"
    );
    assert!(
        !second_prompt.contains("STALE_QUEUED_PROMPT")
            && !second_prompt.contains("FIRST_TASK_ALPHA"),
        "second run prompt must not concatenate stale/prior prompts: {second_prompt}"
    );

    core.runs.shutdown().await;
}

#[tokio::test]
async fn rehydrates_persistent_child_thread_from_sqlite_across_restart() {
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
    let persisted_child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @builder".into(),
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

    // Simulate restart: in-memory persistent_child map is empty, yet SQLite has `Crew @builder`.
    assert!(core.is_channel_bot_thread(&persisted_child.id));
    let reused = core
        .find_reusable_child_thread(&parent.id, "builder", "alpha", "/project", None)
        .expect("must rehydrate persistent child thread from SQLite");
    assert_eq!(reused.id, persisted_child.id);

    // Now cached in memory too.
    let cached = {
        let reg = core.crew.channel_runs.lock().unwrap();
        reg.persistent_child
            .get(&(parent.id.clone(), "builder".to_owned()))
            .cloned()
    };
    assert_eq!(cached.as_deref(), Some(persisted_child.id.as_str()));
    core.runs.shutdown().await;
}
