use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile};
use crate::crew::channel_router::DirectCaller;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::governance::approvals::RunScope;
use crate::store::Admission;
use crate::tools::mcp::McpBinding;
use orbyn_contracts::{BotEffort, CrewBotConfig, CrewBotRole, DelegationOrigin, PermissionMode};

#[tokio::test]
async fn channel_handoff_requires_the_current_bound_task_lead_and_one_recipient() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let root = dir.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: root.to_str().unwrap(),
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let create = |parent: Option<String>| {
        core.store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: if parent.is_some() {
                    "Crew @builder"
                } else {
                    "chief"
                }
                .into(),
                engine: "alpha".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                relation: parent.as_ref().map(|_| "subagent".into()),
                parent_thread_id: parent,
                scratch: false,
            })
            .unwrap()
    };
    let channel = create(None);
    let worker = create(Some(channel.id.clone()));
    let bot = test_bot(BotEffort::Medium);
    let mut profile = test_profile(&project.id, bot.clone());
    profile.roster.push(CrewBotConfig {
        id: "review".into(),
        name: "Reviewer".into(),
        role: CrewBotRole::Reviewer,
        ..bot
    });
    core.crew_save_project_profile(&project.id, profile.clone())
        .await
        .unwrap();
    let (builder_task, _, _) = core
        .crew
        .channels
        .dispatch_bot_delegation(&channel.id, &profile, &profile.roster[0], "work", vec![], 0)
        .unwrap();
    core.crew
        .bot_drain
        .try_acquire(&channel.id, "builder", 4)
        .unwrap();
    let executing = core
        .crew
        .bot_drain
        .grant_execution(&channel.id, "builder")
        .unwrap();
    core.crew.channels.sync_bot_executing(
        &channel.id,
        "builder",
        &executing,
        &worker.id,
        None,
        vec![],
        None,
    );
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &worker.id,
            prompt: "work",
            actor: "crew",
        })
        .unwrap();
    core.store.mark_starting(&run.id).unwrap();
    core.store.mark_running(&run.id).unwrap();
    let mut binding = McpBinding {
        scope: RunScope {
            thread_id: worker.id.clone(),
            project_id: project.id.clone(),
            run_id: run.id.clone(),
            engine: "alpha".into(),
            family: "alpha".into(),
            mode: PermissionMode::Supervised,
            write_scope: None,
        },
        skills: Vec::new(),
        permission_prompt: false,
    };
    assert!(
        DirectCaller::authenticated(&core, &binding, &channel.id, &profile, "review").is_none()
    );
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .active_by_child
        .insert(
            worker.id,
            ActiveChannelBotRun {
                parent_thread_id: channel.id.clone(),
                project_id: project.id.clone(),
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: builder_task,
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: None,
                caller_thread_id: None,
                worktree: None,
                owned_paths: vec![],
                engine: "alpha".into(),
                reports_subagents: false,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 0,
                step_count: 0,
                turn_budget_hit: false,
            },
        );
    assert!(
        DirectCaller::authenticated(&core, &binding, &channel.id, &profile, "review").is_some()
    );
    assert!(DirectCaller::authenticated(&core, &binding, "other", &profile, "review").is_none());
    binding.scope.run_id = "old".into();
    assert!(
        DirectCaller::authenticated(&core, &binding, &channel.id, &profile, "review").is_none()
    );
    binding.scope.run_id = run.id;
    // The current-thread runtime does not poll the spawned drain until this
    // test yields. Inspect the committed queue, wake registration and update
    // together without starting an engine or assuming the helper accepted.
    let mut updates = core.crew_subscribe_thread_channel().unwrap();
    let (answer, failed) = core
        .crew_tool_text(
            &binding,
            "crew_delegate",
            &serde_json::json!({"bot":"review", "prompt":"Review the change"}),
        )
        .await;
    assert!(!failed, "{answer}");
    let reply: serde_json::Value = serde_json::from_str(&answer).unwrap();
    let task = reply["task_id"].as_str().unwrap();
    assert_eq!(reply["depth"], 1);
    assert_eq!(reply["auto_wake"], true);
    let update = updates.try_recv().unwrap();
    assert_eq!(update.thread_id, channel.id);
    let receipt = update.handoff.unwrap();
    assert_eq!(receipt.task_id, task);
    assert_eq!(receipt.sender_bot_id, "builder");
    assert_eq!(receipt.recipient_bot_id, "review");
    let queued = core.crew.bot_drain.queued_items(&channel.id, "review");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].task_id, task);
    assert_eq!(queued[0].batch_run_id.as_ref(), Some(&binding.scope.run_id));
    assert_eq!(
        queued[0].origin,
        DelegationOrigin::Bot {
            bot_id: "builder".into()
        }
    );
    {
        let registry = core.crew.channel_runs.lock().unwrap();
        assert_eq!(
            registry.helper_caller_by_task.get(task),
            Some(&binding.scope.thread_id)
        );
        assert!(
            registry
                .wake
                .snapshot()
                .batches
                .iter()
                .any(|batch| batch.parent_thread_id == binding.scope.thread_id
                    && batch.batch_run_id == binding.scope.run_id
                    && batch.pending_tasks.iter().any(|id| id == task))
        );
    }
    assert!(
        core.crew_thread_channel_snapshot(&channel.id)
            .unwrap()
            .handoff
            .is_none()
    );
    profile.roster[0].name = "review".into();
    assert!(
        DirectCaller::authenticated(&core, &binding, &channel.id, &profile, "review").is_none()
    );
}
