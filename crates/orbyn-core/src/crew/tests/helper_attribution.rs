//! Phase 1 helper attribution, scoping, idempotency, compatibility, and H1 scrubbing replay tests.

use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewObject,
    CrewThreadMode, CrewWorkMode, DelegateTask, DelegatedBotSummary, EngineCapabilities,
    EngineTier, FlowSubagentRow, FlowSubagentScope, FlowSubagentSource, FlowSubagents,
    PermissionMode, ProjectCrewProfile, ProjectCrewProfileState, RunState,
};
use serde_json::json;
use tokio::sync::mpsc;

use super::fake::{self, stamper};
use super::flow::nonce;
use super::harness::{Turn, world};
use super::review_support::arc;
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::crew::flow::helpers::{NativeSubagentTracker, sanitize_agent_path, strip_private_paths};
use crate::error::{CoreError, Result as CoreResult};
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;

struct NativeAlphaDriver;

#[async_trait::async_trait]
impl EngineDriver for NativeAlphaDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "alpha".into(),
            name: "Alpha Native".into(),
            tier: EngineTier::Native,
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
            auth: Some(AuthState::LoggedIn),
            ..EngineProbe::default()
        }
    }

    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }

    async fn start_run(&self, _: RunSpec, _: mpsc::Sender<EngineEvent>) -> CoreResult<RunHandle> {
        Err(CoreError::Invalid("alpha stub".into()))
    }
}

fn open_core(dir: &std::path::Path) -> Arc<Core> {
    let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    let core = Arc::new(Core::open(config).unwrap());
    core.engines.register(Arc::new(NativeAlphaDriver));
    core
}

fn setup_crew_worker(
    core: &Core,
    project_id: &str,
    lead_id: &str,
    label: &str,
    engine: &str,
    secret: &str,
) -> (String, String) {
    let st = stamper();
    let brief = st
        .brief(&json!({
            "kind": "implement",
            "outcome": format!("Task {label}."),
            "inputs": [],
            "files": [{ "path": format!("src/{label}/**"), "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .unwrap();
    let key = st
        .answer_key(
            &json!({
                "checks": [{ "id": "chk", "kind": "command", "params": { "run": secret }, "proves": "It runs." }],
                "protected_paths": ["tests/**"]
            }),
            &brief.id,
        )
        .unwrap();
    let task = core
        .store
        .create_crew_task(&brief, &key, &format!("run-{label}"))
        .unwrap();
    core.store
        .add_crew_run(&task.id, lead_id, &format!("worker-{label}"))
        .unwrap();
    let decision = crate::crew::route(
        &crate::crew::RouteInput {
            brief: &brief,
            run_id: orbyn_contracts::CrewId::new(format!("run-{label}")).unwrap(),
            created_at: orbyn_contracts::CrewTimestamp::new("2026-11-12T09:00:00Z").unwrap(),
            role: None,
            lane: None,
            lane_keeps_lead: false,
            author_engine: None,
            lead_engine: None,
            default_engine: None,
            classes: None,
        },
        &[fake::engine(engine)],
        &crate::crew::RouterConfig::default(),
        &crate::crew::EvalHistory::default(),
    )
    .unwrap();
    core.store
        .add_crew_object(&task.id, &CrewObject::RouteDecision(decision))
        .unwrap();
    let wt = core
        .store
        .create_thread(NewThread {
            project_id: project_id.to_owned(),
            title: format!("worker-{label}"),
            engine: engine.to_owned(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    core.store
        .set_crew_worker(&task.id, &wt.id, "/repo", None)
        .unwrap();
    (task.id, wt.id)
}

fn append_run_event(core: &Core, run_id: &str, event: AgUiEvent) {
    core.store.append_run_event(run_id, &event).unwrap();
}

fn append_custom_thread_event(core: &Core, thread_id: &str, name: &str, value: serde_json::Value) {
    core.store
        .append_thread_event(
            thread_id,
            &AgUiEvent::Custom {
                name: name.to_owned(),
                value,
            },
        )
        .unwrap();
}

fn start_active_run(core: &Core, thread_id: &str, prompt: &str) -> String {
    let run = core
        .store
        .admit_run(Admission {
            thread_id,
            prompt,
            actor: "crew",
        })
        .unwrap();
    core.store.mark_starting(&run.id).unwrap();
    core.store.mark_running(&run.id).unwrap();
    run.id
}

fn bot_cfg(id: &str, name: &str, role: CrewBotRole, provider: &str) -> CrewBotConfig {
    CrewBotConfig {
        id: id.to_owned(),
        name: name.to_owned(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".to_owned(),
        provider: provider.to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    }
}

fn save_team_profile(core: &Core, project_id: &str, roster: Vec<CrewBotConfig>) {
    core.store
        .save_project_crew_profile(
            &ProjectCrewProfile {
                project_id: project_id.to_owned(),
                state: ProjectCrewProfileState::Ready,
                stale_reasons: Vec::new(),
                default_thread_mode: Some(CrewThreadMode::Team),
                work_mode: CrewWorkMode::Isolated,
                max_parallel_bots: 4,
                turn_budget: 20,
                cleanup_worktrees: true,
                max_depth: 1,
                checks: Vec::new(),
                detected_stack: Vec::new(),
                roster,
                updated_at: None,
            },
            "test",
        )
        .unwrap();
}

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
                options: Default::default(),
                skill_profile: None,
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
                options: Default::default(),
                skill_profile: None,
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
        let mut reg = core.crew_channel_runs.lock().unwrap();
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

#[tokio::test]
async fn unsupported_engine_reports_unavailable_never_false_zero() {
    let w = world(true, arc(|_, _| Turn::Silent)).await;
    w.core.engines.register(Arc::new(NativeAlphaDriver));
    let lead_thread = w.core.store.thread(&w.lead).unwrap();
    let project_id = lead_thread.project_id;

    let (task_acp, w_acp) = setup_crew_worker(
        &w.core,
        &project_id,
        &w.lead,
        "acp",
        "opencode",
        "secret-acp",
    );
    let (task_alpha, w_alpha) = setup_crew_worker(
        &w.core,
        &project_id,
        &w.lead,
        "alpha",
        "alpha",
        "secret-alpha",
    );
    for w_id in [&w_acp, &w_alpha] {
        let run_id = start_active_run(&w.core, w_id, "run");
        append_run_event(
            &w.core,
            &run_id,
            AgUiEvent::Custom {
                name: "subagent.activity".into(),
                value: json!({
                    "id": "raw-1",
                    "tool": "ShouldStayHidden",
                    "status": "completed",
                }),
            },
        );
        w.core
            .store
            .finish_run(&run_id, RunState::Completed, None)
            .unwrap();
        w.core
            .store
            .create_thread(NewThread {
                project_id: project_id.clone(),
                title: "LinkedShouldStayHidden".into(),
                engine: "opencode".into(),
                model: None,
                cwd: "/repo".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(w_id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
    }

    let map = w.core.crew_flow_map("crew-01").await.unwrap();
    for tid in [&task_acp, &task_alpha] {
        let node = map
            .nodes
            .iter()
            .find(|n| n.task.as_deref() == Some(tid.as_str()))
            .unwrap();
        assert_eq!(node.subagents, FlowSubagents::NotReported);
        assert!(node.subagent_rows.is_empty());
    }

    // Channel bots: NotReported hides native/linked rows, while explicit Crew helper still shows.
    let cos = w
        .core
        .store
        .create_thread(NewThread {
            project_id: project_id.clone(),
            title: "CoS".into(),
            engine: "opencode".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let bot_acp = w
        .core
        .store
        .create_thread(NewThread {
            project_id: project_id.clone(),
            title: "Crew @build".into(),
            engine: "opencode".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(cos.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let run_id = start_active_run(&w.core, &bot_acp.id, "run");
    append_run_event(
        &w.core,
        &run_id,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({ "id": "n1", "tool": "HiddenNative", "status": "completed" }),
        },
    );
    w.core
        .store
        .finish_run(&run_id, RunState::Completed, None)
        .unwrap();
    w.core
        .store
        .create_thread(NewThread {
            project_id,
            title: "HiddenLinked".into(),
            engine: "opencode".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(bot_acp.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    append_custom_thread_event(
        &w.core,
        &bot_acp.id,
        "crew.bot_result",
        json!({
            "botId": "research",
            "botName": "ExplicitCrew",
            "taskId": "task-explicit-crew",
            "callerRunId": run_id,
            "status": "Done",
        }),
    );

    let bots = w.core.crew_thread_bots(&cos.id).unwrap();
    let b = bots.bots.iter().find(|b| b.bot_id == "build").unwrap();
    assert_eq!(b.subagents, Some(FlowSubagents::NotReported));
    assert_eq!(b.helpers.len(), 1);
    assert_eq!(b.helpers[0].title, "ExplicitCrew");
    assert_eq!(b.helpers[0].source, Some(FlowSubagentSource::Crew));
}

#[test]
fn older_snapshots_and_pre_migration_db_remain_compatible() {
    // 1. Pre-Phase 1 wire JSON without `source`/`scope` or `subagents`/`helpers` deserializes cleanly.
    let legacy_row: FlowSubagentRow = serde_json::from_value(json!({
        "title": "Explore",
        "engine": "claude",
        "state": "completed",
        "tokens": null
    }))
    .unwrap();
    assert_eq!(legacy_row.source, None);
    assert_eq!(legacy_row.scope, None);

    let legacy_bot: DelegatedBotSummary = serde_json::from_value(json!({
        "thread_id": "t1",
        "bot_id": "build",
        "bot_name": "Builder",
        "role": "builder",
        "face_shape": "squircle",
        "face_color": "#4F8EF7",
        "state": "dormant",
        "status_label": "Done",
        "queue_depth": 0
    }))
    .unwrap();
    assert_eq!(legacy_bot.subagents, None);
    assert!(legacy_bot.helpers.is_empty());

    // 2. Pre-Migration 121 database upgrades cleanly and preserves Session-scoped legacy children.
    let dir = TempDir::new();
    let db_path = dir.path().join("pre121.sqlite3");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in crate::store::MIGRATIONS.iter().filter(|(v, _)| *v <= 120) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO projects (id, path, name, trusted, is_git, created_at) VALUES ('p1', '/repo', 'repo', 1, 0, '2026-01-01T00:00:00Z')",
        [],
    ).unwrap();
    conn.execute(
        "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at) VALUES ('parent', 'p1', 'worker', 'claude', '/repo', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        [],
    ).unwrap();
    conn.execute(
        "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at, parent_thread_id, relation) VALUES ('child', 'p1', 'Legacy sub', 'claude', '/repo', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'parent', 'subagent')",
        [],
    ).unwrap();
    drop(conn);

    let store = Store::open(&db_path, "epoch-1").unwrap();
    let expected_to = crate::store::MIGRATIONS.last().unwrap().0;
    assert_eq!(
        store.upgrade(),
        Some(orbyn_contracts::DatabaseUpgrade {
            from: 120,
            to: expected_to,
        })
    );
    let subs = store.thread_subagents(&["parent".to_owned()]).unwrap();
    let row = &subs["parent"][0];
    assert_eq!(row.thread_id, "child");
    assert_eq!(row.parent_run_id, None);
}

#[tokio::test]
async fn helper_rows_scrub_private_paths_prompts_reasoning_secrets_and_thread_ids() {
    assert_eq!(
        strip_private_paths(
            "Read /Users/alice/repo/a.rs, file:///Users/alice/x and C:\\Users\\bob\\b.txt"
        ),
        "Read [path], file://[path] and [path]"
    );
    assert_eq!(
        sanitize_agent_path("/root/relay/writer").as_deref(),
        Some("relay/writer")
    );
    assert_eq!(sanitize_agent_path("/Users/alice/repo"), None);
    assert_eq!(sanitize_agent_path("/tmp/transcript.jsonl"), None);
    assert_eq!(sanitize_agent_path("state.sqlite3"), None);
    assert_eq!(sanitize_agent_path("root"), None);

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

    let answer_secret = nonce("answerkey");
    let (task_id, worker_id) = setup_crew_worker(
        &core,
        &project.id,
        &lead.id,
        "scrub",
        "claude",
        &answer_secret,
    );
    let run_id = start_active_run(&core, &worker_id, "work");

    let canaries = [
        "CANARY_TEXT_SECRET",
        "CANARY_PROMPT_SECRET",
        "CANARY_REASONING_SECRET",
        "CANARY_TRANSCRIPT_SECRET",
        "CANARY_ARGS_SECRET",
        "CANARY_INPUT_SECRET",
        "CANARY_SUMMARY_SECRET",
        "CANARY_ERROR_SECRET",
        "CANARY_WORKTREE_SECRET",
        &answer_secret,
        "sk-ant-api03-1234567890abcdef1234567890",
    ];

    append_run_event(
        &core,
        &run_id,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "call-adv",
                "agentThreadId": "thread-secret-id",
                "agentPath": "/Users/alice/private/agent",
                "tool": format!("Run /tmp/run.sh {answer_secret} sk-ant-api03-1234567890abcdef1234567890"),
                "status": "completed",
                "text": "CANARY_TEXT_SECRET",
                "prompt": "CANARY_PROMPT_SECRET",
                "reasoning": "CANARY_REASONING_SECRET",
                "transcriptPath": "/Users/alice/.claude/CANARY_TRANSCRIPT_SECRET.jsonl",
                "args": { "cmd": "CANARY_ARGS_SECRET" },
                "input": "CANARY_INPUT_SECRET",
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
            "botName": "Helper C:\\Users\\bob\\repo",
            "taskId": "task-adv",
            "callerRunId": run_id,
            "status": "Done",
            "summary": "CANARY_SUMMARY_SECRET",
            "error": "CANARY_ERROR_SECRET",
            "worktree": "/Users/alice/wt/CANARY_WORKTREE_SECRET",
        }),
    );

    let map = core.crew_flow_map("crew-01").await.unwrap();
    let node = map
        .nodes
        .iter()
        .find(|n| n.task.as_deref() == Some(task_id.as_str()))
        .unwrap();
    assert_eq!(node.subagent_rows.len(), 2);
    let rows_json = serde_json::to_string(&node.subagent_rows).unwrap();
    for forbidden in ["/Users/", "/home/", "/tmp/", "C:\\", "thread"] {
        assert!(
            !rows_json.contains(forbidden),
            "leaked {forbidden} in {rows_json}"
        );
    }
    for canary in canaries {
        assert!(
            !rows_json.contains(canary),
            "leaked {canary} in {rows_json}"
        );
    }

    // Channel bots scrubbing parity
    let cos = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "CoS".into(),
            engine: "claude".into(),
            model: None,
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let bot_child = core
        .store
        .create_thread(NewThread {
            project_id: project.id,
            title: "Crew @build".into(),
            engine: "claude".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(cos.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let bot_run = start_active_run(&core, &bot_child.id, "work");
    append_run_event(
        &core,
        &bot_run,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "call-adv-chan",
                "agentThreadId": "thread-chan-secret-id",
                "agentPath": "/Users/alice/private.jsonl",
                "tool": "Edit /Users/alice/repo/a.rs sk-ant-api03-1234567890abcdef1234567890",
                "status": "completed",
                "text": "CANARY_TEXT_SECRET",
                "prompt": "CANARY_PROMPT_SECRET",
                "reasoning": "CANARY_REASONING_SECRET",
                "transcriptPath": "/Users/alice/CANARY_TRANSCRIPT_SECRET.jsonl",
                "args": "CANARY_ARGS_SECRET",
                "input": "CANARY_INPUT_SECRET",
            }),
        },
    );
    core.store
        .finish_run(&bot_run, RunState::Completed, None)
        .unwrap();
    append_custom_thread_event(
        &core,
        &bot_child.id,
        "crew.bot_result",
        json!({
            "botId": "research",
            "botName": "Helper /home/bob/secret",
            "taskId": "task-adv-chan",
            "callerRunId": bot_run,
            "status": "Done",
            "summary": "CANARY_SUMMARY_SECRET",
            "error": "CANARY_ERROR_SECRET",
            "worktree": "/tmp/CANARY_WORKTREE_SECRET",
        }),
    );

    let bots = core.crew_thread_bots(&cos.id).unwrap();
    let b = bots.bots.iter().find(|b| b.bot_id == "build").unwrap();
    assert_eq!(b.helpers.len(), 2);
    let helpers_json = serde_json::to_string(&b.helpers).unwrap();
    for forbidden in ["/Users/", "/home/", "/tmp/", "C:\\", "thread"] {
        assert!(
            !helpers_json.contains(forbidden),
            "leaked {forbidden} in {helpers_json}"
        );
    }
    for canary in canaries {
        assert!(
            !helpers_json.contains(canary),
            "leaked {canary} in {helpers_json}"
        );
    }
}
