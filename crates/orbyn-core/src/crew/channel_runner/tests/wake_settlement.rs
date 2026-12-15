use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, BotSessionState, CrewGlobalSettings, CrewThreadMode,
    DelegationOrigin, EngineCapabilities, EngineTier, PermissionMode, RunState, ThreadPostRequest,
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
async fn cos_delegation_wakes_parent_on_settlement_while_human_mention_does_not() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());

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
    // Leave project untrusted so `drain_project_queues` deterministically fails in `fail_acquiring`
    // without needing a live engine, exercising real settlement + wake queuing end to end.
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

    let bot = test_bot(BotEffort::Medium);
    let profile = core
        .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
        .await
        .unwrap();

    // 1. Register a Chief-of-Staff delegation for parent run `run-cos-1`, let the bot fail
    //    in `fail_acquiring`, then finish the parent run Completed -> wakes parent with `<crew-bot-results>`.
    let (cos_task_id, _, _) = core
        .crew
        .channels
        .dispatch_bot_delegation_with_origin(
            &parent.id,
            &profile,
            &bot,
            "audit",
            Vec::new(),
            0,
            DelegationOrigin::ChiefOfStaff,
            Some("run-cos-1".to_owned()),
        )
        .unwrap();
    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.wake
            .register_delegation(&parent.id, "run-cos-1", &cos_task_id);
    }
    core.drain_project_queues(&project.id).await;
    wait_for_drained_failures(&core, &parent.id, 1).await;

    // Bot finished before parent turn ended: no wake queued yet.
    let parent_before = core.store.thread(&parent.id).unwrap();
    assert!(
        core.store.list_queue(&parent.id).unwrap().is_empty()
            && parent_before.active_run.is_none()
            && parent_before.last_run_state.is_none(),
        "must not wake parent while its delegation turn is still running"
    );

    // Parent turn completes: wake prompt is enqueued via `enqueue_crew_note`.
    let transition = {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.wake
            .on_parent_run_ended(&parent.id, "run-cos-1", RunState::Completed, 20)
    };
    assert!(
        transition.ready.is_some(),
        "must emit wake prompt once parent completes"
    );
    core.enqueue_cos_wake_if_ready(&parent.id, transition);

    // Give drain a moment to admit or queue the crew_note run (StubDriver fails start_run,
    // leaving a recorded run or queued entry with `<crew-bot-results`).
    let saw_wake = wait_until(100, Duration::from_millis(10), || {
        let events = core.store.events_after(&parent.id, 0, 200).unwrap();
        let queued = core.store.list_queue(&parent.id).unwrap();
        let parent_after = core.store.thread(&parent.id).unwrap();
        (queued
            .iter()
            .any(|m| m.prompt.contains("<crew-bot-results") && m.prompt.contains(&cos_task_id))
            || events.iter().any(|row| {
                matches!(
                    &row.event,
                    AgUiEvent::TextMessageContent { delta, .. }
                        if delta.contains("<crew-bot-results") && delta.contains(&cos_task_id)
                )
            })
            || parent_after.active_run.is_some()
            || parent_after.last_run_state.is_some())
        .then_some(())
    })
    .await
    .is_some();
    assert!(
        saw_wake,
        "Chief of Staff auto-wake was never enqueued/admitted"
    );

    // 2. Human @mention on a fresh thread never triggers any wake run.
    let human_thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "human-mention".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let req = ThreadPostRequest {
        project_id: project.id.clone(),
        text: "@Builder fix".into(),
        mode: Some(CrewThreadMode::Team),
        run_solo_once: false,
        estimated_files: None,
        requires_new_test: false,
        reply_to_task_id: None,
        target_bot_id: None,
    };
    core.crew
        .channels
        .post(
            &human_thread.id,
            &req,
            &profile,
            &CrewGlobalSettings::default(),
        )
        .unwrap();
    core.drain_project_queues(&project.id).await;
    wait_for_drained_failures(&core, &human_thread.id, 1).await;
    let human_after = core.store.thread(&human_thread.id).unwrap();
    assert!(core.store.list_queue(&human_thread.id).unwrap().is_empty());
    assert!(
        human_after.active_run.is_none() && human_after.last_run_state.is_none(),
        "human @mention must never auto-wake the parent thread"
    );

    core.runs.shutdown().await;
}

#[tokio::test]
async fn bot_result_and_wake_use_run_scoped_assistant_reply_across_reused_child_turns() {
    struct ScriptedWorkerDriver {
        turn: AtomicUsize,
    }

    #[async_trait]
    impl EngineDriver for ScriptedWorkerDriver {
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
            let is_wake_turn = spec.user_prompt.contains("<crew-bot-results");
            let turn_no = if is_wake_turn {
                0
            } else {
                self.turn.fetch_add(1, Ordering::SeqCst) + 1
            };
            if !is_wake_turn {
                assert!(!spec.context.contains("<chief_of_staff_coordinator>"));
                assert!(spec.context.contains("Check changed contracts and callers"));
                assert_eq!(
                    spec.context.contains("Synthetic Theme model only"),
                    turn_no == 1
                );
                assert!(!spec.user_prompt.contains("Synthetic Theme model only"));
            }
            let task = tokio::spawn(async move {
                if is_wake_turn {
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                            message_id: "cos-wake".into(),
                            role: "assistant".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
                            message_id: "cos-wake".into(),
                            delta: "Synthesized wake.".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                            message_id: "cos-wake".into(),
                        }))
                        .await;
                } else if turn_no == 1 {
                    for ev in [
                        AgUiEvent::TextMessageStart {
                            message_id: "m-t1".into(),
                            role: "assistant".into(),
                        },
                        AgUiEvent::TextMessageContent {
                            message_id: "m-t1".into(),
                            delta: "Task 1 assistant verdict: found bug alpha.".into(),
                        },
                        AgUiEvent::TextMessageEnd {
                            message_id: "m-t1".into(),
                        },
                    ] {
                        let _ = events.send(EngineEvent::Agui(ev)).await;
                    }
                } else {
                    for ev in [
                        AgUiEvent::TextMessageStart {
                            message_id: "m-t2-pre".into(),
                            role: "assistant".into(),
                        },
                        AgUiEvent::TextMessageContent {
                            message_id: "m-t2-pre".into(),
                            delta: "Checking Task 2 files first...".into(),
                        },
                        AgUiEvent::TextMessageEnd {
                            message_id: "m-t2-pre".into(),
                        },
                        AgUiEvent::ToolCallStart {
                            tool_call_id: "tc-2".into(),
                            tool_call_name: "Read".into(),
                        },
                        AgUiEvent::ToolCallEnd {
                            tool_call_id: "tc-2".into(),
                        },
                        AgUiEvent::TextMessageStart {
                            message_id: "m-t2-final".into(),
                            role: "assistant".into(),
                        },
                        AgUiEvent::TextMessageContent {
                            message_id: "m-t2-final".into(),
                            delta: "Task 2 assistant verdict: clean re-review.".into(),
                        },
                        AgUiEvent::TextMessageEnd {
                            message_id: "m-t2-final".into(),
                        },
                    ] {
                        let _ = events.send(EngineEvent::Agui(ev)).await;
                    }
                }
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
    core.engines.register(Arc::new(ScriptedWorkerDriver {
        turn: AtomicUsize::new(0),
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

    let bot = test_bot(BotEffort::Default);
    let profile = core
        .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
        .await
        .unwrap();

    // Turn 1 delegation + wake.
    let (t1_id, _, _) = core
        .crew
        .channels
        .dispatch_bot_delegation_with_origin(
            &parent.id,
            &profile,
            &bot,
            "Review task 1. Change the default theme",
            Vec::new(),
            0,
            DelegationOrigin::ChiefOfStaff,
            Some("run-p1".to_owned()),
        )
        .unwrap();
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.register_delegation(&parent.id, "run-p1", &t1_id);
    }
    core.drain_project_queues(&project.id).await;

    let child_id = wait_until(200, Duration::from_millis(10), || {
        let bots = core.crew_thread_bots(&parent.id).unwrap();
        if let Some(b) = bots.bots.iter().find(|b| b.bot_id == "builder")
            && b.state == BotSessionState::Dormant
            && b.status_label == "Done"
        {
            assert_eq!(
                b.last_summary.as_deref(),
                Some("Task 1 assistant verdict: found bug alpha.")
            );
            Some(b.worker_thread_id.clone())
        } else {
            None
        }
    })
    .await
    .flatten()
    .expect("turn 1 child thread id");

    let t1_wake = {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .on_parent_run_ended(&parent.id, "run-p1", RunState::Completed, 20)
            .ready
            .expect("turn 1 wake")
            .prompt
    };
    assert!(
        t1_wake.contains("Task 1 assistant verdict: found bug alpha."),
        "{t1_wake}"
    );
    assert!(!t1_wake.contains("You are Crew bot"), "{t1_wake}");

    // Turn 2 on the SAME reused persistent child thread.
    let (t2_id, _, _) = core
        .crew
        .channels
        .dispatch_bot_delegation_with_origin(
            &parent.id,
            &profile,
            &bot,
            "Review task 2",
            Vec::new(),
            0,
            DelegationOrigin::ChiefOfStaff,
            Some("run-p2".to_owned()),
        )
        .unwrap();
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.register_delegation(&parent.id, "run-p2", &t2_id);
    }
    core.drain_project_queues(&project.id).await;

    let saw_t2 = wait_until(200, Duration::from_millis(10), || {
        let events = core.store.events_after(&parent.id, 0, 200).unwrap();
        let results: Vec<&serde_json::Value> = events
            .iter()
            .filter_map(|row| match &row.event {
                AgUiEvent::Custom { name, value } if name == "crew.bot_result" => Some(value),
                _ => None,
            })
            .collect();
        if results.len() >= 2 {
            let second = results[1];
            assert_eq!(
                second["workerThreadId"], child_id,
                "must reuse child thread"
            );
            let summary = second["summary"].as_str().unwrap_or("");
            assert_eq!(summary, "Task 2 assistant verdict: clean re-review.");
            assert_eq!(second["reviewRequired"], true);
            assert_eq!(
                second["reviewWarning"],
                "No independent reviewer available. Work remains unverified."
            );
            assert!(second.get("reviewerBotId").is_none());
            assert!(!summary.contains("You are Crew bot"));
            assert!(!summary.contains("Task 1 assistant verdict"));
            assert!(!summary.contains("Checking Task 2 files"));
            Some(())
        } else {
            None
        }
    })
    .await
    .is_some();
    assert!(saw_t2, "turn 2 crew.bot_result never recorded");

    let bots = core.crew_thread_bots(&parent.id).unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "builder").unwrap();
    assert_eq!(
        builder.last_summary.as_deref(),
        Some("Task 2 assistant verdict: clean re-review.")
    );

    let t2_wake = {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .on_parent_run_ended(&parent.id, "run-p2", RunState::Completed, 20)
            .ready
            .expect("turn 2 wake")
            .prompt
    };
    assert!(
        t2_wake.contains("Task 2 assistant verdict: clean re-review."),
        "{t2_wake}"
    );
    assert!(
        t2_wake.contains("Review: No independent reviewer available. Work remains unverified."),
        "{t2_wake}"
    );
    assert!(!t2_wake.contains("Task 1 assistant verdict"), "{t2_wake}");
    assert!(!t2_wake.contains("You are Crew bot"), "{t2_wake}");

    core.runs.shutdown().await;
}
