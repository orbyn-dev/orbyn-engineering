use std::sync::Arc;

use orbyn_contracts::{
    ActionKind, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    PermissionMode, ProjectCrewProfile, ProjectCrewProfileState,
};
use serde_json::json;

use super::scope;
use crate::CoreConfig;
use crate::app::Core;
use crate::governance::approvals::{ActionAsk, Review};
use crate::store::{NewProject, NewThread};
use crate::testing::TempDir;
use crate::tools::mcp::classify_tool;

#[tokio::test]
async fn team_mode_chief_of_staff_denies_internal_subagent_tools_even_in_full_access() {
    let dir = TempDir::new();
    let worktree = dir.path().join("repo");
    std::fs::create_dir_all(&worktree).unwrap();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    let core = Arc::new(Core::open(config).unwrap());
    let project = core
        .store
        .add_project(NewProject {
            path: worktree.to_string_lossy().as_ref(),
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "opencode".into(),
            cwd: worktree.to_string_lossy().into_owned(),
            worktree: None,
            model: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    let parent_full = scope(
        &parent.id,
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );
    let subagent_ask = classify_tool("subagent", &json!({ "agent": "orbyn-scout" }));

    // 1. Unconfigured profile: internal subagent tool passes.
    assert_eq!(
        core.crew_review_action(&parent_full, &subagent_ask).await,
        Review::Pass
    );

    // 2. Ready Team profile with enabled Crew bots: internal subagents across engines are denied.
    let mut profile = ProjectCrewProfile {
        project_id: project.id.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        max_parallel_bots: 2,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        roster: vec![
            CrewBotConfig {
                id: "chief".into(),
                name: "Chief of Staff".into(),
                role: CrewBotRole::Architect,
                face_shape: BotFaceShape::Diamond,
                face_style: Default::default(),
                face_color: "#F59E0B".into(),
                provider: "opencode".into(),
                model: "default".into(),
                effort: BotEffort::High,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
            CrewBotConfig {
                id: "build".into(),
                name: "Builder".into(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_style: Default::default(),
                face_color: "#4F8EF7".into(),
                provider: "opencode".into(),
                model: "default".into(),
                effort: BotEffort::Medium,
                worktree_isolated: true,
                enabled: true,
                skill_profile: None,
            },
            CrewBotConfig {
                id: "review".into(),
                name: "Reviewer".into(),
                role: CrewBotRole::Reviewer,
                face_shape: BotFaceShape::Squircle,
                face_style: Default::default(),
                face_color: "#22C55E".into(),
                provider: "codex".into(),
                model: "default".into(),
                effort: BotEffort::High,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
        ],
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();

    for tool in [
        "subagent",
        "Sub-agent: general-task-execution",
        "Agent",
        "Task",
        "explore",
        "Explore: find auth routes",
        "define_subagent",
        "defineSubagent",
        "spawn_agent",
        "spawnAgent",
        "delegate_task",
        "runSubagent",
        "invoke_subagent",
        "Task: audit skills",
        "subagent (explore)",
    ] {
        let ask = classify_tool(tool, &json!({ "prompt": "audit" }));
        let review = core.crew_review_action(&parent_full, &ask).await;
        match review {
            Review::Deny(reason) => {
                assert!(
                    reason.contains("crew_delegate")
                        && reason.contains("build")
                        && reason.contains("review")
                        && !reason.contains("chief"),
                    "denial for {tool} must point to crew_delegate and list specialist bots without chief: {reason}"
                );
            }
            other => panic!("expected Deny for {tool} in Team mode, got {other:?}"),
        }
    }

    // ACP permission_action shapes: Tool and Network (`kind: "search"`), plus descriptive titles
    // whose `toolCall` / `rawInput` / `_meta` identify an internal subagent.
    for acp_ask in [
        ActionAsk {
            kind: ActionKind::Tool,
            target: "Task: inspect repository".into(),
            summary: "Use Task: inspect repository".into(),
            detail: json!({ "toolCall": { "title": "Task: inspect repository" } }),
            paths: Vec::new(),
        },
        ActionAsk {
            kind: ActionKind::Network,
            target: "Explore: map sidebar modules".into(),
            summary: "Explore: map sidebar modules".into(),
            detail: json!({
                "toolCall": {
                    "kind": "search",
                    "title": "Explore: map sidebar modules",
                    "rawInput": { "prompt": "map sidebar modules" }
                }
            }),
            paths: Vec::new(),
        },
        ActionAsk {
            kind: ActionKind::Network,
            target: "Inspect sidebar state".into(),
            summary: "Inspect sidebar state".into(),
            detail: json!({
                "toolCall": {
                    "kind": "search",
                    "title": "Inspect sidebar state",
                    "rawInput": { "subagent_type": "explore", "prompt": "check sidebar" }
                }
            }),
            paths: Vec::new(),
        },
        ActionAsk {
            kind: ActionKind::Tool,
            target: "Audit auth redirects".into(),
            summary: "Audit auth redirects".into(),
            detail: json!({
                "toolCall": {
                    "title": "Audit auth redirects",
                    "rawInput": { "agent": "orbyn-scout", "prompt": "audit auth redirects" }
                }
            }),
            paths: Vec::new(),
        },
        ActionAsk {
            kind: ActionKind::Tool,
            target: "Run helper".into(),
            summary: "Run helper".into(),
            detail: json!({
                "toolCall": {
                    "toolCallId": "invoke_subagent_tooluse_123",
                    "title": "Run helper",
                    "_meta": { "kiro": { "kind": "agent-subtask" } }
                }
            }),
            paths: Vec::new(),
        },
    ] {
        assert!(
            matches!(
                core.crew_review_action(&parent_full, &acp_ask).await,
                Review::Deny(ref msg) if msg.contains("crew_delegate")
            ),
            "expected Deny for ACP subagent ask: {:?}",
            acp_ask.target
        );
    }

    // Normal ACP Network search/fetch tools are never mistaken for subagents.
    for allowed_network in [
        ActionAsk {
            kind: ActionKind::Network,
            target: "Search web for rust async".into(),
            summary: "Search web for rust async".into(),
            detail: json!({
                "toolCall": {
                    "kind": "search",
                    "title": "Search web for rust async",
                    "rawInput": { "query": "rust async" }
                }
            }),
            paths: Vec::new(),
        },
        ActionAsk {
            kind: ActionKind::Network,
            target: "Fetch https://example.com".into(),
            summary: "Fetch https://example.com".into(),
            detail: json!({
                "toolCall": {
                    "kind": "fetch",
                    "title": "Fetch https://example.com",
                    "rawInput": { "url": "https://example.com" }
                }
            }),
            paths: Vec::new(),
        },
    ] {
        assert_eq!(
            core.crew_review_action(&parent_full, &allowed_network)
                .await,
            Review::Pass,
            "must not block normal network tool {}",
            allowed_network.target
        );
    }

    // 3. Normal tools, todo tools, and Orbyn/Crew MCP tools are never blocked.
    for allowed in [
        classify_tool(
            "crew_delegate",
            &json!({ "bot": "build", "prompt": "work" }),
        ),
        classify_tool(
            "mcp__orbyn_engineering__crew_delegate",
            &json!({ "bot": "build", "prompt": "work" }),
        ),
        classify_tool("TaskCreate", &json!({ "subject": "note" })),
        classify_tool("TaskUpdate", &json!({ "id": "1" })),
        classify_tool("Read", &json!({ "file_path": "README.md" })),
        classify_tool("Bash", &json!({ "command": "git status" })),
    ] {
        assert_eq!(
            core.crew_review_action(&parent_full, &allowed).await,
            Review::Pass,
            "must not block {}",
            allowed.target
        );
    }

    // 4. Child subagent thread is exempted from the Chief of Staff parent guardrail.
    let child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "child".into(),
            engine: "opencode".into(),
            cwd: worktree.to_string_lossy().into_owned(),
            worktree: None,
            model: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let child_scope = scope(
        &child.id,
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );
    assert_eq!(
        core.crew_review_action(&child_scope, &subagent_ask).await,
        Review::Pass
    );

    // 5. Non-Ready profile passes internal subagent tools.
    let mut stale = profile.clone();
    stale.state = ProjectCrewProfileState::Stale;
    core.store
        .save_project_crew_profile(&stale, "test")
        .unwrap();
    assert_eq!(
        core.crew_review_action(&parent_full, &subagent_ask).await,
        Review::Pass
    );

    // 6. Solo mode passes internal subagent tools.
    profile.default_thread_mode = Some(CrewThreadMode::Solo);
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    assert_eq!(
        core.crew_review_action(&parent_full, &subagent_ask).await,
        Review::Pass
    );

    // 7. Team mode with only `chief` enabled (no specialist bots) passes internal subagent tools.
    profile.default_thread_mode = Some(CrewThreadMode::Team);
    profile.roster.retain(|b| b.id == "chief");
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    assert_eq!(
        core.crew_review_action(&parent_full, &subagent_ask).await,
        Review::Pass
    );

    core.runs.shutdown().await;
}
