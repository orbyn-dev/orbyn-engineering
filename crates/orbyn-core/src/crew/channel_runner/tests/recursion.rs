use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, DelegationOrigin,
    EngineCapabilities, EngineTier, ErrorCode, PermissionMode, RunState, WorkspaceSetup,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, test_bot, test_profile, wait_until};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::error::Result as CoreResult;
use crate::governance::approvals::RunScope;
use crate::tools::mcp::McpBinding;

#[tokio::test]
async fn depth_one_recursion_blocked_and_helper_outcome_routes_back_to_calling_task_lead() {
    struct QuickReplyDriver {
        replies: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait]
    impl EngineDriver for QuickReplyDriver {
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
            self.replies.lock().unwrap().push(spec.user_prompt.clone());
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
                        delta: "helper findings ready".into(),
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
    let replies = Arc::new(Mutex::new(Vec::new()));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.engines.register(Arc::new(QuickReplyDriver {
        replies: replies.clone(),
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
    let project = core
        .store
        .add_project(NewProject {
            path: project_dir.to_string_lossy().as_ref(),
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();

    let cos_thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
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
    let builder_child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @builder".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(cos_thread.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let helper_child_fake = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @research".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(cos_thread.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();

    let builder_bot = test_bot(BotEffort::Default);
    let research_bot = CrewBotConfig {
        id: "research".into(),
        name: "Researcher".into(),
        role: CrewBotRole::Researcher,
        face_shape: BotFaceShape::Circle,
        face_style: Default::default(),
        face_color: "#A855F7".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let mut profile = test_profile(&project.id, builder_bot.clone());
    profile.roster.push(research_bot);
    core.crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();

    // Mark builder_child as an active depth=0 Task Lead bot and helper_child_fake as depth=1.
    let builder_run_id = "run-builder-0".to_owned();
    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.persistent_child.insert(
            (cos_thread.id.clone(), "builder".to_owned()),
            builder_child.id.clone(),
        );
        reg.active_by_child.insert(
            builder_child.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: cos_thread.id.clone(),
                project_id: project.id.clone(),
                bot_id: "builder".to_owned(),
                bot_name: "Builder".to_owned(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: "task-builder-0".to_owned(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-cos-0".to_owned()),
                caller_thread_id: None,
                worktree: None,
                owned_paths: Vec::new(),
                engine: "claude".to_owned(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 0,
                step_count: 0,
            },
        );
        reg.active_by_child.insert(
            helper_child_fake.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: cos_thread.id.clone(),
                project_id: project.id.clone(),
                bot_id: "helper-depth-1".to_owned(),
                bot_name: "Helper".to_owned(),
                role: CrewBotRole::Researcher,
                worktree_isolated: false,
                task_id: "task-helper-fake".to_owned(),
                depth: 1,
                origin: DelegationOrigin::Bot {
                    bot_id: "builder".to_owned(),
                },
                batch_run_id: Some(builder_run_id.clone()),
                caller_thread_id: Some(builder_child.id.clone()),
                worktree: None,
                owned_paths: Vec::new(),
                engine: "claude".to_owned(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 0,
                step_count: 0,
            },
        );
    }

    // 1. tools/list hides legacy crew_* tools from channel bots and hides crew_delegate at depth=1.
    let scope0 = RunScope {
        run_id: builder_run_id.clone(),
        thread_id: builder_child.id.clone(),
        project_id: project.id.clone(),
        engine: "claude".into(),
        family: "claude".into(),
        write_scope: None,
        mode: PermissionMode::FullAccess,
    };
    let depth0_binding = McpBinding {
        scope: scope0.clone(),
        permission_prompt: false,
        skills: Vec::new(),
    };
    let depth1_binding = McpBinding {
        scope: RunScope {
            run_id: "run-helper-1".into(),
            thread_id: helper_child_fake.id.clone(),
            ..scope0
        },
        permission_prompt: false,
        skills: Vec::new(),
    };
    let depth0_tools: Vec<String> = core
        .crew_tool_specs_for_thread(&builder_child.id, &depth0_binding)
        .into_iter()
        .filter_map(|v| v.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    assert_eq!(
        depth0_tools,
        vec![
            "crew_delegate".to_owned(),
            "crew_restore_plan".to_owned(),
            "crew_context_candidates".to_owned(),
            "crew_restore_context".to_owned()
        ]
    );
    let depth1_tools = core.crew_tool_specs_for_thread(&helper_child_fake.id, &depth1_binding);
    let depth1_names: Vec<String> = depth1_tools
        .into_iter()
        .filter_map(|v| v.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    assert_eq!(
        depth1_names,
        vec![
            "crew_restore_plan".to_owned(),
            "crew_context_candidates".to_owned(),
            "crew_restore_context".to_owned()
        ],
        "depth=1 helper must not see any Crew delegation tools, only its own restore command"
    );

    // 2. Direct calls to legacy crew_start / crew_route / crew_review / crew_queue_merge are refused
    //    on both depth=0 and depth=1 channel bots (Caller::ChannelBot, never Caller::Lead).
    let start_err = core
        .crew_start_tool(&depth1_binding, &json!({ "brief": {}, "answer_key": {} }))
        .await
        .unwrap_err();
    assert_eq!(start_err.code, ErrorCode::DepthExceeded);
    let route_err = core
        .crew_route_tool(&depth1_binding, &json!({ "brief": {} }))
        .await
        .unwrap_err();
    assert_eq!(route_err.code, ErrorCode::NotAuthorized);
    let merge_err = core
        .crew_merge_tool(
            &depth1_binding,
            "crew_queue_merge",
            &json!({ "task": "task-1" }),
        )
        .await
        .unwrap_err();
    assert_eq!(merge_err.code, ErrorCode::NotAuthorized);
    let delegate_err = core
        .crew_delegate_tool(
            &depth1_binding,
            &json!({ "bot": "research", "prompt": "recurse" }),
        )
        .await
        .unwrap_err();
    assert_eq!(delegate_err.code, ErrorCode::DepthExceeded);

    // 3. depth=0 Builder delegates depth=1 Researcher via crew_delegate.
    let builder_binding = McpBinding {
        scope: RunScope {
            run_id: builder_run_id.clone(),
            thread_id: builder_child.id.clone(),
            project_id: project.id.clone(),
            engine: "alpha".into(),
            family: "alpha".into(),
            write_scope: None,
            mode: PermissionMode::FullAccess,
        },
        permission_prompt: false,
        skills: Vec::new(),
    };
    let dispatched = core
        .crew_delegate_tool(
            &builder_binding,
            &json!({ "bot": "research", "prompt": "audit callers" }),
        )
        .await
        .unwrap();
    assert_eq!(dispatched["depth"], json!(1));
    let helper_task_id = dispatched["task_id"].as_str().unwrap().to_owned();

    // Run the depth=1 helper to completion.
    core.drain_project_queues(&project.id).await;
    let delivered_to_builder = wait_until(200, Duration::from_millis(10), || {
        let builder_events = core.store.events_after(&builder_child.id, 0, 100).unwrap();
        builder_events
            .iter()
            .any(|row| {
                matches!(
                    &row.event,
                    AgUiEvent::Custom { name, value }
                        if name == "crew.bot_result"
                            && value["taskId"] == helper_task_id
                            && value["status"] == "Done"
                )
            })
            .then_some(())
    })
    .await
    .is_some();
    assert!(
        delivered_to_builder,
        "depth=1 helper outcome must be delivered onto calling Task Lead thread"
    );

    // Chief of Staff must NOT receive the depth=1 helper's internal outcome.
    let cos_events = core.store.events_after(&cos_thread.id, 0, 100).unwrap();
    assert!(
        !cos_events.iter().any(|row| {
            matches!(
                &row.event,
                AgUiEvent::Custom { name, value }
                    if name == "crew.bot_result" && value["taskId"] == helper_task_id
            )
        }),
        "Chief of Staff must not be spammed with depth=1 helper outcome"
    );

    // Once Builder's depth=0 turn completes, Builder's child thread receives the consolidated
    // `<crew-bot-results>` wake turn via crew_note!
    let transition = {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.wake
            .on_parent_run_ended(&builder_child.id, &builder_run_id, RunState::Completed, 20)
    };
    let wake_prompt = transition
        .ready
        .as_ref()
        .map(|ready| ready.prompt.clone())
        .expect("calling Task Lead must wake once its turn finishes and helper settled");
    assert!(
        wake_prompt.contains("<crew-bot-results")
            && wake_prompt.contains(&helper_task_id)
            && wake_prompt.contains("helper findings ready"),
        "{wake_prompt}"
    );
    core.enqueue_cos_wake_if_ready(&builder_child.id, transition);

    let woke_builder = wait_until(200, Duration::from_millis(10), || {
        replies
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.contains("<crew-bot-results") && p.contains(&helper_task_id))
            .then_some(())
    })
    .await
    .is_some();
    assert!(
        woke_builder,
        "calling Task Lead bot never woke with helper results"
    );

    core.runs.shutdown().await;
}
