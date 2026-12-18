use super::*;

use orbyn_contracts::ActionKind;

#[test]
fn only_a_complete_root_document_counts_as_a_skill_read() {
    assert!(complete_skill(None, "body"));
    assert!(complete_skill(Some("SKILL.md"), "body"));
    assert!(!complete_skill(Some("references/SKILL.md"), "body"));
    assert!(!complete_skill(None, &"é".repeat(MAX_RESULT_BYTES)));
}

#[tokio::test]
async fn a_tool_over_its_budget_answers_rather_than_hanging() {
    let reply = within(Duration::from_millis(5), std::future::pending()).await;
    let reply = reply.unwrap();
    assert_eq!(reply["isError"], true);
}

/// The test build's budgets are its own: a test calls the service directly and shares the machine, so the
/// engine-facing 45 seconds must never be what ends its tool call. Production keeps 45 and 240.
#[test]
fn the_test_build_gives_every_call_its_own_clock() {
    assert!(
        TOOL_BUDGET >= Duration::from_secs(10 * 60),
        "{TOOL_BUDGET:?}"
    );
    assert!(
        GATED_BUDGET >= Duration::from_secs(10 * 60),
        "{GATED_BUDGET:?}"
    );
}

#[test]
fn only_the_permission_prompt_has_no_budget() {
    assert_eq!(budget_for("approve"), None);
    assert_eq!(budget_for("skill_search"), Some(TOOL_BUDGET));
    assert_eq!(budget_for("orbyn_thread_list"), Some(TOOL_BUDGET));
    assert_eq!(budget_for("orbyn_workflow_stop"), Some(TOOL_BUDGET));
    assert_eq!(budget_for("orbyn_project_create"), Some(TOOL_BUDGET));
    assert_eq!(budget_for("orbyn_project_delete"), Some(TOOL_BUDGET));
    assert_eq!(budget_for("orbyn_thread_send"), Some(GATED_BUDGET));
    assert_eq!(budget_for("computer_click"), Some(GATED_BUDGET));
}

#[test]
fn a_long_reply_is_reduced_on_a_character_boundary_with_a_marked_digest() {
    let text = "é".repeat(MAX_RESULT_BYTES);
    let result = text_result(&text, false);
    let shown = result["content"][0]["text"].as_str().unwrap();
    assert!(shown.len() <= MAX_RESULT_BYTES, "{}", shown.len());
    assert!(shown.starts_with(crate::tools::output_reduction::REDUCED_PREFIX));
    assert!(shown.contains("original unavailable (not retained)"));
    assert!(shown.contains(&crate::util::sha256_hex(text.as_bytes())));
    assert!(shown.ends_with("same reduction]\n"));
    assert!(!shown.contains('\u{FFFD}'));
    assert_eq!(text_result("short", false)["content"][0]["text"], "short");
}

#[test]
fn claude_tools_map_to_policy_actions() {
    let bash = classify_tool("Bash", &json!({ "command": "ls -la" }));
    assert_eq!(bash.kind, ActionKind::Command);
    assert_eq!(bash.target, "ls -la");
    let edit = classify_tool("Edit", &json!({ "file_path": "/a/b.rs" }));
    assert_eq!(edit.kind, ActionKind::FileChange);
    assert_eq!(edit.target, "/a/b.rs");
    let fetch = classify_tool("WebFetch", &json!({ "url": "https://x.test" }));
    assert_eq!(fetch.kind, ActionKind::Network);
    assert_eq!(classify_tool("Mystery", &json!({})).kind, ActionKind::Tool);
}

#[test]
fn lowercase_and_opencode_shell_tools_classify_command_targets() {
    let bash = classify_tool("bash", &json!({ "command": "git status" }));
    assert_eq!(bash.kind, ActionKind::Command);
    assert_eq!(bash.target, "git status");

    let metadata = classify_tool("shell", &json!({ "metadata": { "command": "pwd" } }));
    assert_eq!(metadata.kind, ActionKind::Command);
    assert_eq!(metadata.target, "pwd");

    let resource = classify_tool("bash", &json!({ "resource": "ls -la" }));
    assert_eq!(resource.kind, ActionKind::Command);
    assert_eq!(resource.target, "ls -la");

    let single_resources = classify_tool(
        "shell",
        &json!({ "resources": ["pwd && ls -la && git status --short --branch | head -50"] }),
    );
    assert_eq!(single_resources.kind, ActionKind::Command);
    assert_eq!(
        single_resources.target,
        "pwd && ls -la && git status --short --branch | head -50"
    );

    let multi_resources = classify_tool("shell", &json!({ "resources": ["ls", "rm -rf ."] }));
    assert_eq!(multi_resources.kind, ActionKind::Command);
    assert_eq!(multi_resources.target, "ls\nrm -rf .");

    let patterns = classify_tool("bash", &json!({ "patterns": ["pwd", "ls"] }));
    assert_eq!(patterns.kind, ActionKind::Command);
    assert_eq!(patterns.target, "pwd\nls");

    let lowercase_write = classify_tool("write", &json!({ "path": "src/main.rs" }));
    assert_eq!(lowercase_write.kind, ActionKind::FileChange);
    assert_eq!(lowercase_write.target, "src/main.rs");

    let lowercase_read = classify_tool("read", &json!({ "file_path": "README.md" }));
    assert_eq!(lowercase_read.kind, ActionKind::Tool);
    assert_eq!(lowercase_read.target, "read");
}

#[test]
fn approve_is_listed_only_for_the_permission_prompt() {
    let names = |tools: Vec<Value>| -> Vec<String> {
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert!(names(tool_list(true, false)).contains(&"approve".to_owned()));
    assert!(!names(tool_list(false, false)).contains(&"approve".to_owned()));
}

#[test]
fn computer_tools_become_gateway_actions() {
    let action = computer::computer_action(
        "computer_desktop",
        &json!({ "command": "click", "target": "@s1:e2" }),
    )
    .unwrap();
    assert_eq!(action.action, "desktop.click");
    assert_eq!(action.target, "@s1:e2");
    assert!(computer::computer_action("computer_unknown", &json!({})).is_none());
}

#[tokio::test]
async fn mcp_tools_list_hides_legacy_crew_tools_on_channel_bots_and_hides_delegate_at_depth_one() {
    use crate::CoreConfig;
    use crate::crew::channel_runner::ActiveChannelBotRun;
    use crate::store::NewProject;
    use crate::testing::TempDir;
    use orbyn_contracts::{CrewBotRole, DelegationOrigin, PermissionMode};

    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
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

    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child.insert(
            "bot-depth-0".to_owned(),
            ActiveChannelBotRun {
                parent_thread_id: "parent-1".to_owned(),
                project_id: project.id.clone(),
                bot_id: "build".to_owned(),
                bot_name: "Builder".to_owned(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: "task-0".to_owned(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-p".to_owned()),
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
                turn_budget_hit: false,
            },
        );
        reg.active_by_child.insert(
            "bot-depth-1".to_owned(),
            ActiveChannelBotRun {
                parent_thread_id: "parent-1".to_owned(),
                project_id: project.id.clone(),
                bot_id: "research".to_owned(),
                bot_name: "Researcher".to_owned(),
                role: CrewBotRole::Researcher,
                worktree_isolated: false,
                task_id: "task-1".to_owned(),
                depth: 1,
                origin: DelegationOrigin::Bot {
                    bot_id: "build".to_owned(),
                },
                batch_run_id: Some("run-b".to_owned()),
                caller_thread_id: Some("bot-depth-0".to_owned()),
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
                turn_budget_hit: false,
            },
        );
    }

    let list_crew_tools = |thread_id: &str| {
        let core = Arc::clone(&core);
        let project_id = project.id.clone();
        let thread_id = thread_id.to_owned();
        async move {
            let token = core
                .mcp
                .register(McpBinding {
                    scope: RunScope {
                        run_id: "run-1".into(),
                        thread_id,
                        project_id,
                        engine: "claude".into(),
                        family: "claude".into(),
                        write_scope: None,
                        mode: PermissionMode::FullAccess,
                    },
                    permission_prompt: false,
                    skills: Vec::new(),
                })
                .unwrap();
            let resp = core
                .mcp
                .handle(
                    &token,
                    &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
                )
                .await
                .unwrap()
                .unwrap();
            resp["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|t| t["name"].as_str())
                .filter(|name| name.starts_with("crew_"))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        }
    };

    assert_eq!(
        list_crew_tools("bot-depth-0").await,
        vec![
            "crew_delegate",
            "crew_restore_plan",
            "crew_context_candidates",
            "crew_restore_context"
        ]
    );
    // The restore tools are worker commands, so a depth-one helper sees them and no delegate.
    assert_eq!(
        list_crew_tools("bot-depth-1").await,
        vec![
            "crew_restore_plan",
            "crew_context_candidates",
            "crew_restore_context"
        ]
    );

    core.runs.shutdown().await;
}
