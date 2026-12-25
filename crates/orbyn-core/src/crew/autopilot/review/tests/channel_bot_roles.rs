use orbyn_contracts::{
    ActionKind, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    DelegationOrigin, PermissionMode, ProjectCrewProfile, ProjectCrewProfileState,
};
use serde_json::json;

use super::super::ModeScope;
use super::{scope, test_core};
use crate::crew::autopilot::Mode;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::governance::approvals::{ActionAsk, Review};
use crate::store::NewProject;
use crate::testing::TempDir;
use crate::tools::mcp::classify_tool;

#[tokio::test]
async fn channel_bot_autopilot_enforces_sensitive_whole_worktree_readonly_roles_and_depth_subagents()
 {
    let dir = TempDir::new();
    let worktree = dir.path().join("repo");
    std::fs::create_dir_all(worktree.join(".github/workflows")).unwrap();
    std::fs::create_dir_all(worktree.join("src")).unwrap();
    std::fs::create_dir_all(worktree.join("scripts")).unwrap();
    std::fs::write(worktree.join(".env"), "SECRET=1\n").unwrap();
    std::fs::write(worktree.join(".github/workflows/ci.yml"), "name: CI\n").unwrap();
    std::fs::write(worktree.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
    std::fs::write(worktree.join("scripts/deploy.sh"), "#!/bin/sh\n").unwrap();
    std::fs::write(worktree.join("src/lib.rs"), "pub fn x() {}\n").unwrap();

    let core = test_core(&dir);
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
    let profile = ProjectCrewProfile {
        project_id: project.id.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: vec!["cargo test".into()],
        detected_stack: Vec::new(),
        roster: vec![
            CrewBotConfig {
                id: "build".into(),
                name: "Builder".into(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_style: Default::default(),
                face_color: "#4F8EF7".into(),
                provider: "codex".into(),
                model: "default".into(),
                effort: BotEffort::High,
                worktree_isolated: true,
                enabled: true,
                skill_profile: None,
            },
            CrewBotConfig {
                id: "review".into(),
                name: "Reviewer".into(),
                role: CrewBotRole::Reviewer,
                face_shape: BotFaceShape::Hex,
                face_style: Default::default(),
                face_color: "#22C55E".into(),
                provider: "claude".into(),
                model: "default".into(),
                effort: BotEffort::High,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            },
            CrewBotConfig {
                id: "research".into(),
                name: "Researcher".into(),
                role: CrewBotRole::Researcher,
                face_shape: BotFaceShape::Circle,
                face_style: Default::default(),
                face_color: "#A855F7".into(),
                provider: "claude".into(),
                model: "default".into(),
                effort: BotEffort::Medium,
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

    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child.insert(
            "bot-builder".to_owned(),
            ActiveChannelBotRun {
                parent_thread_id: "parent-1".to_owned(),
                project_id: project.id.clone(),
                bot_id: "build".to_owned(),
                bot_name: "Builder".to_owned(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: "task-b".to_owned(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-1".to_owned()),
                caller_thread_id: None,
                worktree: Some(worktree.to_string_lossy().into_owned()),
                owned_paths: vec!["**".to_owned()],
                engine: "codex".to_owned(),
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
            "bot-reviewer".to_owned(),
            ActiveChannelBotRun {
                parent_thread_id: "parent-1".to_owned(),
                project_id: project.id.clone(),
                bot_id: "review".to_owned(),
                bot_name: "Reviewer".to_owned(),
                role: CrewBotRole::Reviewer,
                worktree_isolated: false,
                task_id: "task-r".to_owned(),
                depth: 1,
                origin: DelegationOrigin::Bot {
                    bot_id: "build".to_owned(),
                },
                batch_run_id: Some("run-b".to_owned()),
                caller_thread_id: Some("bot-builder".to_owned()),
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
        // Persistent-only Researcher (not currently in active_by_child) still resolves its role.
        reg.persistent_child.insert(
            ("parent-1".to_owned(), "research".to_owned()),
            "bot-researcher-persistent".to_owned(),
        );
    }

    let env_write = ActionAsk {
        kind: ActionKind::FileChange,
        target: worktree.join(".env").to_string_lossy().into_owned(),
        summary: "Edit .env".into(),
        detail: json!({}),
        paths: vec![worktree.join(".env").to_string_lossy().into_owned()],
    };
    let ci_write = ActionAsk {
        kind: ActionKind::FileChange,
        target: worktree
            .join(".github/workflows/ci.yml")
            .to_string_lossy()
            .into_owned(),
        summary: "Edit CI workflow".into(),
        detail: json!({}),
        paths: vec![
            worktree
                .join(".github/workflows/ci.yml")
                .to_string_lossy()
                .into_owned(),
        ],
    };
    let manifest_write = ActionAsk {
        kind: ActionKind::FileChange,
        target: "Cargo.toml".into(),
        summary: "Edit Cargo.toml".into(),
        detail: json!({}),
        paths: vec!["Cargo.toml".into()],
    };
    let script_write = ActionAsk {
        kind: ActionKind::FileChange,
        target: "scripts/deploy.sh".into(),
        summary: "Edit scripts/deploy.sh".into(),
        detail: json!({}),
        paths: vec!["scripts/deploy.sh".into()],
    };
    let src_write = ActionAsk {
        kind: ActionKind::FileChange,
        target: "src/lib.rs".into(),
        summary: "Edit src/lib.rs".into(),
        detail: json!({}),
        paths: vec!["src/lib.rs".into()],
    };

    // 1. WholeWorktree (**) returns Review::Person (never Review::Pass) on .env & CI across
    //    Supervised, AutoEdits, and FullAccess.
    for mode in [
        PermissionMode::Supervised,
        PermissionMode::AutoEdits,
        PermissionMode::FullAccess,
    ] {
        let s = scope("bot-builder", &project.id, mode, &worktree);
        assert_eq!(
            core.crew_review_action(&s, &env_write).await,
            Review::Person,
            "expected Review::Person for .env in {mode:?}"
        );
        assert_eq!(
            core.crew_review_action(&s, &ci_write).await,
            Review::Person,
            "expected Review::Person for CI workflow in {mode:?}"
        );
    }

    // 2. WholeWorktree routes sensitive manifests/scripts through tier() instead of silent
    //    Review::Approved under Supervised, while ordinary source edits still auto-approve.
    let builder_sup = scope(
        "bot-builder",
        &project.id,
        PermissionMode::Supervised,
        &worktree,
    );
    assert_eq!(
        core.crew_review_action(&builder_sup, &manifest_write).await,
        Review::Pass
    );
    assert_eq!(
        core.crew_review_action(&builder_sup, &script_write).await,
        Review::Pass
    );
    assert_eq!(
        core.crew_review_action(&builder_sup, &src_write).await,
        Review::Approved
    );

    // 3. Read-only roles (Reviewer active & Researcher persistent) deny FileChange even in
    //    AutoEdits and FullAccess.
    for bot_thread in ["bot-reviewer", "bot-researcher-persistent"] {
        for mode in [
            PermissionMode::Supervised,
            PermissionMode::AutoEdits,
            PermissionMode::FullAccess,
        ] {
            let s = scope(bot_thread, &project.id, mode, &worktree);
            assert!(
                matches!(
                    core.crew_review_action(&s, &src_write).await,
                    Review::Deny(ref msg) if msg.contains("Read-only")
                ),
                "expected read-only FileChange denial for {bot_thread} in {mode:?}"
            );
        }
    }

    // 4. StrictDepthOne: built-in engine subagent tools are denied on depth=0, depth=1, and
    //    persistent channel bots even under FullAccess and Mode::Off.
    core.set_crew_autopilot_mode(&ModeScope::Repo(project.id.clone()), Mode::Off)
        .unwrap();
    for bot_thread in ["bot-builder", "bot-reviewer", "bot-researcher-persistent"] {
        let s = scope(
            bot_thread,
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        for tool in ["subagent", "Agent", "Task", "spawn_agent", "runSubagent"] {
            let ask = classify_tool(tool, &json!({ "prompt": "recurse" }));
            assert!(
                matches!(
                    core.crew_review_action(&s, &ask).await,
                    Review::Deny(ref msg) if msg.contains("StrictDepthOne")
                ),
                "expected StrictDepthOne denial for {tool} on {bot_thread}"
            );
        }
    }

    core.runs.shutdown().await;
}

#[tokio::test]
async fn goal_check_tester_denies_n3_curl_and_allows_sem_read_tools() {
    let dir = TempDir::new();
    let worktree = dir.path().join("repo");
    std::fs::create_dir_all(&worktree).unwrap();

    let core = test_core(&dir);
    let project = core
        .store
        .add_project(NewProject {
            path: worktree.to_str().unwrap(),
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let mut profile = ProjectCrewProfile::unconfigured(&project.id);
    profile.checks = vec!["cargo test".to_owned()];
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();

    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child.insert(
            "bot-tester-check".to_owned(),
            ActiveChannelBotRun {
                parent_thread_id: "parent-1".to_owned(),
                project_id: project.id.clone(),
                bot_id: "qa".to_owned(),
                bot_name: "QA".to_owned(),
                role: CrewBotRole::Tester,
                worktree_isolated: false,
                task_id: "task-check-1".to_owned(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-1".to_owned()),
                caller_thread_id: None,
                worktree: Some(worktree.to_string_lossy().into_owned()),
                owned_paths: Vec::new(),
                engine: "codex".to_owned(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 0,
                step_count: 0,
            },
        );
        reg.goal_proofs.insert(
            "task-check-1".to_owned(),
            crate::crew::channel_runner::goals::GoalProof::for_test("check"),
        );
        reg.active_by_child.insert(
            "bot-reviewer".to_owned(),
            ActiveChannelBotRun {
                parent_thread_id: "parent-1".to_owned(),
                project_id: project.id.clone(),
                bot_id: "rev".to_owned(),
                bot_name: "Reviewer".to_owned(),
                role: CrewBotRole::Reviewer,
                worktree_isolated: false,
                task_id: "task-rev-1".to_owned(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-1".to_owned()),
                caller_thread_id: None,
                worktree: Some(worktree.to_string_lossy().into_owned()),
                owned_paths: Vec::new(),
                engine: "codex".to_owned(),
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

    let check_scope = scope(
        "bot-tester-check",
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );
    let rev_scope = scope(
        "bot-reviewer",
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );

    // (a) Unlisted network command hitting N3 MUST still be denied by Tester role policy.
    let curl = ActionAsk {
        kind: ActionKind::Command,
        target: "curl https://evil.example.com".to_owned(),
        paths: Vec::new(),
        summary: "fetch".to_owned(),
        detail: json!({ "command": "curl https://evil.example.com" }),
    };
    assert!(
        matches!(
            core.crew_review_action(&check_scope, &curl).await,
            Review::Deny(ref msg) if msg.contains("configured check commands")
        ),
        "N3 must not bypass read-only Tester command allowlist"
    );

    // (b) Orbyn sem_* read-only tools are allowed for both Tester (check) and Reviewer.
    for tool in ["sem_diff", "mcp__orbyn_engineering__sem_find"] {
        let ask = classify_tool(tool, &json!({}));
        for s in [&check_scope, &rev_scope] {
            assert!(
                !matches!(core.crew_review_action(s, &ask).await, Review::Deny(_)),
                "{tool} must be allowed for read-only verifier"
            );
        }
    }

    // Spoofed detail.tool != target fails closed.
    let spoofed = ActionAsk {
        kind: ActionKind::Tool,
        target: "edit_file".to_owned(),
        paths: Vec::new(),
        summary: "spoof".to_owned(),
        detail: json!({ "tool": "read_file", "input": {} }),
    };
    assert!(matches!(
        core.crew_review_action(&check_scope, &spoofed).await,
        Review::Deny(_)
    ));

    core.runs.shutdown().await;
}

#[tokio::test]
async fn non_goal_researcher_enforces_read_only_tool_and_command_restrictions() {
    let dir = TempDir::new();
    let worktree = dir.path().join("repo");
    std::fs::create_dir_all(worktree.join("src")).unwrap();
    std::fs::write(worktree.join("src/lib.rs"), "pub fn x() {}\n").unwrap();

    let core = test_core(&dir);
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
    let mut profile = ProjectCrewProfile::unconfigured(&project.id);
    profile.roster.push(CrewBotConfig {
        id: "research".into(),
        name: "Researcher".into(),
        role: CrewBotRole::Researcher,
        face_shape: BotFaceShape::Circle,
        face_style: Default::default(),
        face_color: "#A855F7".into(),
        provider: "claude".into(),
        model: "default".into(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    });
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();

    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child.insert(
            "bot-researcher-active".to_owned(),
            ActiveChannelBotRun {
                parent_thread_id: "parent-1".to_owned(),
                project_id: project.id.clone(),
                bot_id: "research".to_owned(),
                bot_name: "Researcher".to_owned(),
                role: CrewBotRole::Researcher,
                worktree_isolated: false,
                task_id: "task-research-1".to_owned(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-1".to_owned()),
                caller_thread_id: None,
                worktree: Some(worktree.to_string_lossy().into_owned()),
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
        reg.persistent_child.insert(
            ("parent-1".to_owned(), "research".to_owned()),
            "bot-researcher-persistent".to_owned(),
        );
    }

    let edit_tool = classify_tool("edit_file", &json!({ "path": "src/lib.rs" }));
    let write_cmd = ActionAsk {
        kind: ActionKind::Command,
        target: "echo mutated > src/lib.rs".into(),
        summary: "write via shell".into(),
        detail: json!({ "command": "echo mutated > src/lib.rs" }),
        paths: Vec::new(),
    };
    let network_ask = ActionAsk {
        kind: ActionKind::Network,
        target: "https://example.com".into(),
        summary: "fetch".into(),
        detail: json!({}),
        paths: Vec::new(),
    };
    let read_tool = classify_tool("read_file", &json!({ "path": "src/lib.rs" }));

    for bot_thread in ["bot-researcher-active", "bot-researcher-persistent"] {
        let mut no_scope = scope(
            bot_thread,
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        no_scope.write_scope = None;
        let with_scope = scope(
            bot_thread,
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        for s in [&with_scope, &no_scope] {
            assert!(
                matches!(
                    core.crew_review_action(s, &edit_tool).await,
                    Review::Deny(_)
                ),
                "non-goal Researcher must deny non-allowlisted tool edit_file on {bot_thread}"
            );
            assert!(
                matches!(
                    core.crew_review_action(s, &write_cmd).await,
                    Review::Deny(_)
                ),
                "non-goal Researcher must deny write shell command on {bot_thread}"
            );
            assert!(
                matches!(
                    core.crew_review_action(s, &network_ask).await,
                    Review::Deny(_)
                ),
                "non-goal Researcher must deny Network actions on {bot_thread}"
            );
            assert!(
                !matches!(
                    core.crew_review_action(s, &read_tool).await,
                    Review::Deny(_)
                ),
                "non-goal Researcher must still allow read_file on {bot_thread}"
            );
        }
    }

    core.runs.shutdown().await;
}
