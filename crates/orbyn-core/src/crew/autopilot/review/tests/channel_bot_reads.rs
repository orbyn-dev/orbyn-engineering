use orbyn_contracts::{ActionKind, CrewBotRole, DelegationOrigin, PermissionMode};
use serde_json::json;

use super::super::ModeScope;
use super::super::chief_of_staff::is_exempt_mcp_or_crew_tool;
use super::super::read_tool::{is_safe_read_only_tool, read_only_tool_paths};
use super::{command_ask, scope, test_core};
use crate::crew::autopilot::Mode;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::governance::approvals::{ActionAsk, Review};
use crate::store::NewProject;
use crate::testing::TempDir;
use crate::tools::mcp::classify_tool;

#[tokio::test]
async fn channel_bot_auto_approves_safe_read_only_commands_and_passes_unsafe() {
    let dir = TempDir::new();
    let core = test_core(&dir);
    let worktree = dir.path().join("repo");
    std::fs::create_dir_all(&worktree).unwrap();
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
    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.persistent_child.insert(
            ("parent-1".to_owned(), "builder".to_owned()),
            "bot-child-1".to_owned(),
        );
    }

    let bot_supervised = scope(
        "bot-child-1",
        &project.id,
        PermissionMode::Supervised,
        &worktree,
    );
    let safe_cmd = "pwd && ls -la && git status --short --branch | head -50";
    assert_eq!(
        core.crew_review_action(&bot_supervised, &command_ask(safe_cmd))
            .await,
        Review::Approved
    );
    let opencode_safe = classify_tool("shell", &json!({ "resources": [safe_cmd] }));
    assert_eq!(
        core.crew_review_action(&bot_supervised, &opencode_safe)
            .await,
        Review::Approved
    );

    let unsafe_cmds = [
        "pwd && rm -rf tmp",
        "git status > out.txt",
        "cat /etc/passwd",
        "cat ../outside",
        "curl https://example.com",
        "echo $(rm -rf .)",
    ];
    for cmd in unsafe_cmds {
        assert_eq!(
            core.crew_review_action(&bot_supervised, &command_ask(cmd))
                .await,
            Review::Pass,
            "expected Pass for unsafe command: {cmd}"
        );
    }

    let multi_resource = classify_tool("shell", &json!({ "resources": ["ls", "rm -rf ."] }));
    assert_eq!(
        core.crew_review_action(&bot_supervised, &multi_resource)
            .await,
        Review::Pass
    );

    let file_change = ActionAsk {
        kind: ActionKind::FileChange,
        target: "README.md".into(),
        summary: "Edit README.md".into(),
        detail: json!({}),
        paths: vec!["README.md".into()],
    };
    assert_eq!(
        core.crew_review_action(&bot_supervised, &file_change).await,
        Review::Pass
    );

    let regular_thread = scope(
        "regular-1",
        &project.id,
        PermissionMode::Supervised,
        &worktree,
    );
    assert_eq!(
        core.crew_review_action(&regular_thread, &command_ask("pwd && ls -la"))
            .await,
        Review::Pass
    );

    let bot_full_access = scope(
        "bot-child-1",
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );
    assert_eq!(
        core.crew_review_action(&bot_full_access, &command_ask("pwd && ls -la"))
            .await,
        Review::Pass
    );

    core.set_crew_autopilot_mode(&ModeScope::Repo(project.id.clone()), Mode::Off)
        .unwrap();
    assert_eq!(
        core.crew_review_action(&bot_supervised, &command_ask(safe_cmd))
            .await,
        Review::Pass
    );
    core.runs.shutdown().await;
}

#[tokio::test]
async fn autopilot_approves_sem_read_tools_inside_worktree_and_rejects_escaped_file() {
    let dir = TempDir::new();
    let core = test_core(&dir);
    let worktree = dir.path().join("repo");
    std::fs::create_dir_all(worktree.join("src")).unwrap();
    std::fs::write(worktree.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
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
    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child.insert(
            "bot-sem-1".to_owned(),
            ActiveChannelBotRun {
                parent_thread_id: "parent-1".to_owned(),
                project_id: project.id.clone(),
                bot_id: "research".to_owned(),
                bot_name: "Researcher".to_owned(),
                role: CrewBotRole::Researcher,
                worktree_isolated: false,
                task_id: "task-sem-1".to_owned(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-sem".to_owned()),
                caller_thread_id: None,
                worktree: Some(worktree.to_string_lossy().into_owned()),
                owned_paths: Vec::new(),
                engine: "claude".to_owned(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 1,
                step_count: 0,
            },
        );
    }

    let bot_sup = scope(
        "bot-sem-1",
        &project.id,
        PermissionMode::Supervised,
        &worktree,
    );
    let bot_full = scope(
        "bot-sem-1",
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );

    // OpenCode's host correlates the read ID and arguments before replacing a path title.
    let path = worktree.join("src/lib.rs").to_string_lossy().into_owned();
    let read = |title: &str, file: &str| {
        crate::agents::driver::acp::permission_action(&json!({
            "toolCall": { "toolCallId": "a", "kind": "read", "title": title, "rawInput": { "path": file } }
        }))
    };
    let mut researcher = scope(
        "bot-sem-1",
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );
    researcher.engine = "opencode".into();
    researcher.family = "acp".into();
    let valid = read("read", &path);
    assert_eq!(valid.summary, format!("Read {path}"));
    assert_eq!(
        core.crew_review_action(&researcher, &valid).await,
        Review::Pass
    );
    let location_read = |title: &str, file: &str| {
        crate::agents::driver::acp::permission_action(&json!({
            "toolCall": { "kind": "read", "title": title, "locations": [{ "path": file }] }
        }))
    };
    let located = location_read("Read", &path);
    assert_eq!(
        core.crew_review_action(&researcher, &located).await,
        Review::Pass
    );
    for denied in [
        read(&path, &path),
        read("read", "../outside.rs"),
        read("Read", "../outside.rs"),
        location_read("read", "../outside.rs"),
        location_read("rEaD", "../outside.rs"),
        location_read("rEaD", ""),
    ] {
        assert!(matches!(
            core.crew_review_action(&researcher, &denied).await,
            Review::Deny(_)
        ));
    }
    researcher.write_scope = None;
    for denied in [
        valid,
        located,
        read("Read", &path),
        location_read("read", &path),
    ] {
        assert!(matches!(
            core.crew_review_action(&researcher, &denied).await,
            Review::Deny(_)
        ));
    }

    let safe_asks = [
        classify_tool(
            "sem_find",
            &json!({ "query": "alpha", "file": "src/lib.rs" }),
        ),
        classify_tool(
            "sem_impact",
            &json!({ "target": "alpha", "file": "src/lib.rs" }),
        ),
        classify_tool("mcp__orbyn_engineering__sem_certify", &json!({})),
        ActionAsk {
            kind: ActionKind::Tool,
            target: "sem_find".into(),
            summary: "Use sem_find".into(),
            detail: json!({ "file": "src/lib.rs" }),
            paths: Vec::new(),
        },
        ActionAsk {
            kind: ActionKind::Tool,
            target: "mcp__orbyn_engineering__sem_certify".into(),
            summary: "Use sem_certify".into(),
            detail: json!({}),
            paths: Vec::new(),
        },
    ];

    for ask in &safe_asks {
        assert_eq!(
            core.crew_review_action(&bot_sup, ask).await,
            Review::Approved,
            "expected Supervised auto-approval for {}",
            ask.target
        );
        assert_eq!(
            core.crew_review_action(&bot_full, ask).await,
            Review::Pass,
            "expected FullAccess pass (no subagent denial) for {}",
            ask.target
        );
        assert!(
            core.gate.request(&bot_full, ask.clone()).await.is_allowed(),
            "expected FullAccess gate allow for {}",
            ask.target
        );
        assert!(is_exempt_mcp_or_crew_tool(&ask.target));
    }

    let escaped_asks = [
        classify_tool(
            "sem_find",
            &json!({ "query": "alpha", "file": "../outside.rs" }),
        ),
        classify_tool(
            "sem_impact",
            &json!({ "target": "alpha", "file": "../outside.rs" }),
        ),
        ActionAsk {
            kind: ActionKind::Tool,
            target: "sem_find".into(),
            summary: "Use sem_find".into(),
            detail: json!({ "file": "../outside.rs" }),
            paths: Vec::new(),
        },
        ActionAsk {
            kind: ActionKind::Tool,
            target: "mcp__orbyn_engineering__sem_certify".into(),
            summary: "Use sem_certify".into(),
            detail: json!({
                "toolCall": {
                    "kind": "read",
                    "rawInput": { "file": "../outside.rs" }
                }
            }),
            paths: Vec::new(),
        },
    ];

    for ask in &escaped_asks {
        let parsed = read_only_tool_paths(ask);
        assert!(
            !is_safe_read_only_tool(parsed.as_ref(), &worktree, &worktree),
            "escaped file must fail safe read-only check for {}",
            ask.target
        );
        assert_ne!(
            core.crew_review_action(&bot_sup, ask).await,
            Review::Approved,
            "escaped file must NOT auto-approve for {}",
            ask.target
        );
    }

    core.runs.shutdown().await;
}
