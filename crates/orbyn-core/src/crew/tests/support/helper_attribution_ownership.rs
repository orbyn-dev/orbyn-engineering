//! Phase 1 helper attribution, scoping, and idempotency tests.

use orbyn_contracts::{
    AgUiEvent, CrewBotRole, DelegateTask, FlowSubagentScope, FlowSubagentSource, FlowSubagents,
    RunState,
};
use serde_json::json;

use super::helper_attribution_support::{
    append_custom_thread_event, append_run_event, bot_cfg, open_core, save_team_profile,
    setup_crew_worker, start_active_run,
};
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::crew::flow::helpers::NativeSubagentTracker;
use crate::store::{NewProject, NewThread};
use crate::testing::TempDir;

#[tokio::test]
async fn confirmed_child_appears_once_under_right_owner_after_reload() {
    let dir = TempDir::new();
    let project_dir = dir.path().join("repo");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();

    let (task_id, cos_id) = {
        let core = open_core(dir.path());
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        save_team_profile(
            &core,
            &project.id,
            vec![
                bot_cfg("build", "Builder", CrewBotRole::Builder, "codex"),
                bot_cfg("review", "Reviewer", CrewBotRole::Reviewer, "claude"),
            ],
        );

        let lead = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "lead".into(),
                engine: "claude".into(),
                model: None,
                cwd: project_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        // 1. Flow Map worker with linked child + native event sharing its agentThreadId + Crew helper.
        let (task_id, worker_id) =
            setup_crew_worker(&core, &project.id, &lead.id, "c1", "codex", "s3cr3t");
        let run_id = start_active_run(&core, &worker_id, "work");
        let linked_child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Linked helper".into(),
                engine: "codex".into(),
                model: None,
                cwd: project_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(worker_id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
        core.store
            .set_thread_parent_run(&linked_child.id, &run_id)
            .unwrap();
        // Native subagent.activity sharing `agentThreadId == linked_child.id` must deduplicate to 1 row.
        append_run_event(
            &core,
            &run_id,
            AgUiEvent::Custom {
                name: "subagent.activity".into(),
                value: json!({
                    "id": "item-dedup",
                    "agentThreadId": linked_child.id,
                    "agentPath": "/root/relay/writer",
                    "status": "completed"
                }),
            },
        );
        core.store
            .finish_run(&run_id, RunState::Completed, None)
            .unwrap();
        append_custom_thread_event(
            &core,
            &worker_id,
            "crew.bot_result",
            json!({
                "botId": "research",
                "botName": "Researcher",
                "taskId": "task-crew-1",
                "callerRunId": run_id,
                "status": "Done",
            }),
        );

        // 2. Channel bots under CoS thread: Builder has helpers, Reviewer has none.
        let cos = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "CoS".into(),
                engine: "claude".into(),
                model: None,
                cwd: project_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let build_child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @build".into(),
                engine: "codex".into(),
                model: None,
                cwd: project_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(cos.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
        let build_run = start_active_run(&core, &build_child.id, "build");
        append_run_event(
            &core,
            &build_run,
            AgUiEvent::Custom {
                name: "subagent.activity".into(),
                value: json!({
                    "id": "sub-1",
                    "agentThreadId": "agent-build-1",
                    "agentPath": "/root/inspector",
                    "status": "completed"
                }),
            },
        );
        core.store
            .finish_run(&build_run, RunState::Completed, None)
            .unwrap();
        append_custom_thread_event(
            &core,
            &build_child.id,
            "crew.bot_result",
            json!({
                "botId": "research",
                "botName": "Researcher",
                "taskId": "task-chan-helper-1",
                "callerRunId": build_run,
                "status": "Done",
            }),
        );

        let review_child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @review".into(),
                engine: "claude".into(),
                model: None,
                cwd: project_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(cos.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
        let review_run = start_active_run(&core, &review_child.id, "review");
        core.store
            .finish_run(&review_run, RunState::Completed, None)
            .unwrap();

        (task_id, cos.id)
    };

    // Reload fresh Core over the same SQLite database.
    let reloaded = open_core(dir.path());
    let map = reloaded.crew_flow_map("crew-01").await.unwrap();
    let worker_node = map
        .nodes
        .iter()
        .find(|n| n.task.as_deref() == Some(task_id.as_str()))
        .unwrap();
    assert_eq!(worker_node.subagent_rows.len(), 2);
    assert_eq!(worker_node.subagent_rows[0].title, "relay/writer");
    assert_eq!(
        worker_node.subagent_rows[0].source,
        Some(FlowSubagentSource::Native)
    );
    assert_eq!(
        worker_node.subagent_rows[0].scope,
        Some(FlowSubagentScope::Attempt)
    );
    assert_eq!(worker_node.subagent_rows[1].title, "Researcher");
    assert_eq!(
        worker_node.subagent_rows[1].source,
        Some(FlowSubagentSource::Crew)
    );
    assert_eq!(
        worker_node.subagent_rows[1].scope,
        Some(FlowSubagentScope::Attempt)
    );

    let bots = reloaded.crew_thread_bots(&cos_id).unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "build").unwrap();
    assert_eq!(builder.subagents, Some(FlowSubagents::Reported));
    assert_eq!(builder.helpers.len(), 2);
    assert_eq!(builder.helpers[0].title, "inspector");
    assert_eq!(builder.helpers[0].source, Some(FlowSubagentSource::Native));
    assert_eq!(builder.helpers[0].scope, Some(FlowSubagentScope::Attempt));
    assert_eq!(builder.helpers[1].title, "Researcher");
    assert_eq!(builder.helpers[1].source, Some(FlowSubagentSource::Crew));
    assert_eq!(builder.helpers[1].scope, Some(FlowSubagentScope::Attempt));

    let reviewer = bots.bots.iter().find(|b| b.bot_id == "review").unwrap();
    assert_eq!(reviewer.subagents, Some(FlowSubagents::Reported));
    assert!(
        reviewer.helpers.is_empty(),
        "sibling bot must not inherit builder helpers"
    );
}
#[tokio::test]
async fn reused_worker_thread_across_attempts_never_leaks_earlier_helpers() {
    let dir = TempDir::new();
    let project_dir = dir.path().join("repo");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let core = open_core(dir.path());
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    save_team_profile(
        &core,
        &project.id,
        vec![bot_cfg("build", "Builder", CrewBotRole::Builder, "claude")],
    );

    let cos = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "CoS".into(),
            engine: "claude".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let worker = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @build".into(),
            engine: "claude".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(cos.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();

    // Legacy linked child without parent_run_id remains Session-scoped.
    let _legacy_linked = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Legacy Child".into(),
            engine: "claude".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(worker.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();

    // Attempt 1
    let run_1 = start_active_run(&core, &worker.id, "attempt 1");
    append_run_event(
        &core,
        &run_1,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "call-old",
                "parentToolCallId": "call-old",
                "tool": "OldNative",
                "status": "completed"
            }),
        },
    );
    append_custom_thread_event(
        &core,
        &worker.id,
        "crew.bot_result",
        json!({
            "botId": "research",
            "botName": "OldCrew",
            "taskId": "task-old",
            "callerRunId": run_1,
            "status": "Done",
        }),
    );
    // Delegate while run_1 is active -> delegation.rs records parent_run_id = run_1.
    let old_delegated = core
        .delegate(
            &worker.id,
            &DelegateTask {
                prompt: "old sub".into(),
                title: Some("OldDelegated".into()),
                engine: Some("claude".into()),
                model: None,
                effort: None,
                ..Default::default()
            },
            "crew",
        )
        .unwrap();
    core.store
        .finish_run(&run_1, RunState::Completed, None)
        .unwrap();

    // Attempt 2 on the SAME reused worker thread
    let run_2 = start_active_run(&core, &worker.id, "attempt 2");
    append_run_event(
        &core,
        &run_2,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "call-new",
                "parentToolCallId": "call-new",
                "tool": "NewNative",
                "status": "running"
            }),
        },
    );
    append_custom_thread_event(
        &core,
        &worker.id,
        "crew.bot_result",
        json!({
            "botId": "qa",
            "botName": "NewCrew",
            "taskId": "task-new",
            "callerRunId": run_2,
            "status": "Done",
        }),
    );
    let new_delegated = core
        .delegate(
            &worker.id,
            &DelegateTask {
                prompt: "new sub".into(),
                title: Some("NewDelegated".into()),
                engine: Some("claude".into()),
                model: None,
                effort: None,
                ..Default::default()
            },
            "crew",
        )
        .unwrap();
    let sub_rows = core
        .store
        .thread_subagents(std::slice::from_ref(&worker.id))
        .unwrap();
    let by_worker = &sub_rows[&worker.id];
    assert_eq!(
        by_worker
            .iter()
            .find(|r| r.thread_id == old_delegated.id)
            .unwrap()
            .parent_run_id
            .as_deref(),
        Some(run_1.as_str())
    );
    assert_eq!(
        by_worker
            .iter()
            .find(|r| r.thread_id == new_delegated.id)
            .unwrap()
            .parent_run_id
            .as_deref(),
        Some(run_2.as_str())
    );

    let bots = core.crew_thread_bots(&cos.id).unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "build").unwrap();
    let titles: Vec<&str> = builder.helpers.iter().map(|h| h.title.as_str()).collect();
    assert!(!titles.contains(&"OldNative"), "{titles:?}");
    assert!(!titles.contains(&"OldCrew"), "{titles:?}");
    assert!(!titles.contains(&"OldDelegated"), "{titles:?}");
    assert!(titles.contains(&"NewNative"), "{titles:?}");
    assert!(titles.contains(&"NewCrew"), "{titles:?}");
    assert!(titles.contains(&"NewDelegated"), "{titles:?}");
    assert!(titles.contains(&"Legacy Child"), "{titles:?}");

    let legacy_row = builder
        .helpers
        .iter()
        .find(|h| h.title == "Legacy Child")
        .unwrap();
    assert_eq!(legacy_row.scope, Some(FlowSubagentScope::Session));
    assert_eq!(legacy_row.source, Some(FlowSubagentSource::Linked));

    let new_del_row = builder
        .helpers
        .iter()
        .find(|h| h.title == "NewDelegated")
        .unwrap();
    assert_eq!(new_del_row.scope, Some(FlowSubagentScope::Attempt));

    // Flow Map: reused worker thread across two attempts never leaks Attempt 1 helpers into Attempt 2.
    let (fm_task, fm_worker) =
        setup_crew_worker(&core, &project.id, &cos.id, "reuse", "claude", "s3cr3t");
    let fm_run_1 = start_active_run(&core, &fm_worker, "fm 1");
    append_run_event(
        &core,
        &fm_run_1,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "fm-call-1",
                "parentToolCallId": "fm-call-1",
                "tool": "AttemptOneNative",
                "status": "completed",
            }),
        },
    );
    let fm_child_1 = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "AttemptOneLinked".into(),
            engine: "claude".into(),
            model: None,
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(fm_worker.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    core.store
        .set_thread_parent_run(&fm_child_1.id, &fm_run_1)
        .unwrap();
    core.store
        .finish_run(&fm_run_1, RunState::Completed, None)
        .unwrap();

    let fm_run_2 = start_active_run(&core, &fm_worker, "fm 2");
    core.store
        .finish_run(&fm_run_2, RunState::Completed, None)
        .unwrap();
    let fm_map = core.crew_flow_map("crew-01").await.unwrap();
    let fm_node = fm_map
        .nodes
        .iter()
        .find(|n| n.task.as_deref() == Some(fm_task.as_str()))
        .unwrap();
    assert!(
        fm_node.subagent_rows.is_empty(),
        "Attempt 2 with no helpers must stay empty: {:?}",
        fm_node.subagent_rows
    );

    core.runs.shutdown().await;
}

#[tokio::test]
async fn duplicate_and_late_events_are_idempotent_and_unlinked_events_are_ignored() {
    let dir = TempDir::new();
    let project_dir = dir.path().join("repo");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let core = open_core(dir.path());
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    save_team_profile(
        &core,
        &project.id,
        vec![
            bot_cfg("build", "Builder", CrewBotRole::Builder, "codex"),
            bot_cfg("research", "Researcher", CrewBotRole::Researcher, "claude"),
        ],
    );

    let cos = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "CoS".into(),
            engine: "claude".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let build_child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @build".into(),
            engine: "codex".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(cos.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let run_id = start_active_run(&core, &build_child.id, "work");

    // Unlinked subagent.activity (no agentThreadId, parentToolCallId, or id) -> ignored.
    append_run_event(
        &core,
        &run_id,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({ "tool": "Ghost", "status": "running" }),
        },
    );
    // Codex multiple item IDs sharing `agentThreadId` + late `started` after `completed`.
    for (id, status, path) in [
        ("subagent-started-1", "started", Some("/root/relay/writer")),
        ("subagent-interacted-1", "interacted", None),
        ("subagent-completed-1", "completed", None),
        ("subagent-late-1", "started", None),
    ] {
        append_run_event(
            &core,
            &run_id,
            AgUiEvent::Custom {
                name: "subagent.activity".into(),
                value: json!({
                    "id": id,
                    "agentThreadId": "codex-agent-1",
                    "agentPath": path,
                    "status": status,
                }),
            },
        );
    }
    // Claude-style activity settled via TOOL_CALL_RESULT.
    append_run_event(
        &core,
        &run_id,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "call-c1",
                "parentToolCallId": "call-c1",
                "tool": "Read",
                "status": "running",
            }),
        },
    );
    append_run_event(
        &core,
        &run_id,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "call-c1",
                "parentToolCallId": "call-c1",
                "tool": "Read",
                "status": "running",
            }),
        },
    );
    append_run_event(
        &core,
        &run_id,
        AgUiEvent::ToolCallResult {
            message_id: "m1".into(),
            tool_call_id: "call-c1".into(),
            content: "ok".into(),
            role: Some("tool".into()),
        },
    );
    // Settled to failed via tool.outcome; late running update must not revert failed.
    append_run_event(
        &core,
        &run_id,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "call-c2",
                "parentToolCallId": "call-c2",
                "tool": "Grep",
                "status": "running",
            }),
        },
    );
    append_run_event(
        &core,
        &run_id,
        AgUiEvent::Custom {
            name: "tool.outcome".into(),
            value: json!({ "toolCallId": "call-c2", "outcome": "failure" }),
        },
    );
    append_run_event(
        &core,
        &run_id,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "call-c2",
                "parentToolCallId": "call-c2",
                "tool": "Grep",
                "status": "running",
            }),
        },
    );
    core.store
        .finish_run(&run_id, RunState::Completed, None)
        .unwrap();

    // Duplicate crew.bot_result + missing taskId ignored + settled overrides active running.
    append_custom_thread_event(
        &core,
        &build_child.id,
        "crew.bot_result",
        json!({ "botName": "MissingTask", "status": "Done" }),
    );
    for status in ["Done", "Done"] {
        append_custom_thread_event(
            &core,
            &build_child.id,
            "crew.bot_result",
            json!({
                "botId": "research",
                "botName": "Researcher",
                "taskId": "task-dup-1",
                "callerRunId": run_id,
                "status": status,
            }),
        );
    }
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.active_by_child.insert(
            "active-helper-thread".into(),
            ActiveChannelBotRun {
                parent_thread_id: cos.id.clone(),
                project_id: project.id.clone(),
                bot_id: "research".into(),
                bot_name: "Researcher".into(),
                role: CrewBotRole::Researcher,
                worktree_isolated: false,
                task_id: "task-dup-1".into(),
                depth: 1,
                origin: orbyn_contracts::DelegationOrigin::Bot {
                    bot_id: "build".into(),
                },
                batch_run_id: Some(run_id.clone()),
                caller_thread_id: Some(build_child.id.clone()),
                worktree: None,
                owned_paths: Vec::new(),
                engine: "claude".into(),
                reports_subagents: true,
                native_subagents: NativeSubagentTracker::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 0,
                step_count: 0,
                turn_budget_hit: false,
            },
        );
    }

    let bots = core.crew_thread_bots(&cos.id).unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "build").unwrap();
    assert_eq!(builder.helpers.len(), 4, "{:?}", builder.helpers);
    assert_eq!(builder.helpers[0].title, "relay/writer");
    assert_eq!(builder.helpers[0].state.as_deref(), Some("completed"));
    assert_eq!(builder.helpers[1].title, "Read");
    assert_eq!(builder.helpers[1].state.as_deref(), Some("completed"));
    assert_eq!(builder.helpers[2].title, "Grep");
    assert_eq!(builder.helpers[2].state.as_deref(), Some("failed"));
    assert_eq!(builder.helpers[3].title, "Researcher");
    assert_eq!(builder.helpers[3].state.as_deref(), Some("completed"));
}
