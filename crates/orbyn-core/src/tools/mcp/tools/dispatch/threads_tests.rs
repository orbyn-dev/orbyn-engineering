use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, ContextHandoff, ContextHandoffStrategy, HandoffStatus, PermissionMode, RunState,
};
use serde_json::{Value, json};

use crate::app::Core;
use crate::governance::approvals::RunScope;
use crate::store::{NewProject, NewThread};
use crate::testing::{TempDir, run_git};
use crate::tools::mcp::McpBinding;
use crate::tools::mcp::tools::tests::McpTestWorld;

struct ThreadReadWorld {
    core: Arc<Core>,
    token: String,
    project: String,
    thread: String,
    _dir: TempDir,
}

impl ThreadReadWorld {
    fn new() -> Self {
        let dir = TempDir::new();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        run_git(&repo, &["init", "-q", "-b", "main"]);
        let mut config =
            crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = dir.path().join("no-claude").to_string_lossy().into_owned();
        config.engines.codex_program = dir.path().join("no-codex").to_string_lossy().into_owned();
        config.engines.known_engine_ids = Some(Vec::new());
        let core = Arc::new(Core::open(config).unwrap());
        core.mcp.bind_host(&core);

        let path = repo.to_str().unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path,
                name: "project",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "lead".into(),
                engine: "alpha".into(),
                model: None,
                cwd: path.to_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let run = core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &thread.id,
                prompt: "read tools",
                actor: "test",
            })
            .unwrap();
        core.store.mark_starting(&run.id).unwrap();
        core.store.mark_running(&run.id).unwrap();
        let binding = McpBinding {
            scope: RunScope {
                run_id: run.id.clone(),
                thread_id: thread.id.clone(),
                project_id: project.id.clone(),
                engine: "alpha".into(),
                family: "alpha".into(),
                write_scope: None,
                mode: PermissionMode::FullAccess,
            },
            permission_prompt: false,
            skills: Vec::new(),
        };
        let token = core.mcp.register(binding).unwrap();
        Self {
            core,
            token,
            project: project.id,
            thread: thread.id,
            _dir: dir,
        }
    }

    fn record_completed_turn(&self, events: &[AgUiEvent]) -> String {
        let target = self
            .core
            .store
            .create_thread(NewThread {
                project_id: self.project.clone(),
                title: "worker".into(),
                engine: "alpha".into(),
                model: None,
                cwd: self._dir.path().join("repo").to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(self.thread.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
        let run = self
            .core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &target.id,
                prompt: "worker turn",
                actor: "test",
            })
            .unwrap();
        self.core.store.mark_starting(&run.id).unwrap();
        self.core.store.mark_running(&run.id).unwrap();
        for ev in events {
            self.core.store.append_run_event(&run.id, ev).unwrap();
        }
        self.core
            .store
            .finish_run(&run.id, RunState::Completed, None)
            .unwrap();
        target.id
    }
}

#[tokio::test]
async fn thread_read_schema_exposes_view_and_pagination_arguments() {
    let w = ThreadReadWorld::new();
    let list = w.rpc("tools/list", json!({})).await;
    let tools = list["result"]["tools"].as_array().unwrap();
    let spec = tools
        .iter()
        .find(|t| t["name"] == "orbyn_thread_read")
        .expect("orbyn_thread_read tool spec");
    assert_eq!(spec["inputSchema"]["required"], json!(["thread_id"]));
    let props = spec["inputSchema"]["properties"].as_object().unwrap();
    assert_eq!(props["thread_id"]["type"], "string");
    assert_eq!(props["view"]["type"], "string");
    assert_eq!(props["item_id"]["type"], "string");
    assert_eq!(props["max_chars_per_item"]["type"], "integer");
    assert_eq!(props["text_offset"]["type"], "integer");
}

#[tokio::test]
async fn thread_read_summary_is_backwards_compatible_and_reports_omitted_items() {
    let w = ThreadReadWorld::new();
    let long_first = "A".repeat(12_000);
    let long_second = "B".repeat(10_000);
    let target = w.record_completed_turn(&[
        AgUiEvent::TextMessageStart {
            message_id: "m-1".into(),
            role: "user".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: "m-1".into(),
            delta: long_first,
        },
        AgUiEvent::TextMessageEnd {
            message_id: "m-1".into(),
        },
        AgUiEvent::TextMessageStart {
            message_id: "m-2".into(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: "m-2".into(),
            delta: long_second,
        },
        AgUiEvent::TextMessageEnd {
            message_id: "m-2".into(),
        },
    ]);

    let (default_res, is_err) = w
        .call_json("orbyn_thread_read", json!({ "thread_id": target }))
        .await;
    assert!(!is_err, "{default_res}");
    assert_eq!(default_res["thread"]["id"], target);
    assert_eq!(
        default_res["text"],
        w.core.store.recovery_handoff(&target).unwrap()
    );
    let omitted: Vec<String> = default_res["omitted_item_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert!(omitted.iter().any(|id| id == "m-1"), "{omitted:?}");
    assert_eq!(default_res["omitted_count"], json!(omitted.len()));
    let fallback_hint = default_res["recovery_hint"].as_str().unwrap();
    assert!(
        fallback_hint.contains("orbyn_thread_read(") && fallback_hint.contains(&target),
        "{fallback_hint}"
    );

    let (explicit_res, is_err) = w
        .call_json(
            "orbyn_thread_read",
            json!({ "thread_id": target, "view": "summary" }),
        )
        .await;
    assert!(!is_err, "{explicit_res}");
    assert_eq!(explicit_res, default_res);

    // Persisted Ready ContextHandoff takes precedence for omitted_item_ids / omitted_count.
    w.core
        .store
        .create_context_handoff(&ContextHandoff {
            id: "h-ready".into(),
            thread_id: target.clone(),
            source_engine: Some("claude".into()),
            target_engine: Some("codex".into()),
            strategy: ContextHandoffStrategy::OverflowRotation,
            status: HandoffStatus::Ready,
            through_seq: 6,
            summary_text: "handoff".into(),
            included_items: vec![],
            omitted_item_ids: vec!["m-1".into(), "evt:99".into()],
            omitted_count: 2,
            estimated_tokens: 100,
            token_budget: 4000,
            created_at: "2026-12-21T00:00:00Z".into(),
            consumed_at: None,
            consumed_by_run_id: None,
        })
        .unwrap();

    let (handoff_res, is_err) = w
        .call_json("orbyn_thread_read", json!({ "thread_id": target }))
        .await;
    assert!(!is_err);
    assert_eq!(handoff_res["omitted_item_ids"], json!(["m-1", "evt:99"]));
    assert_eq!(handoff_res["omitted_count"], json!(2));
    let handoff_hint = handoff_res["recovery_hint"].as_str().unwrap();
    assert!(
        handoff_hint.contains(r#"view: "item", item_id: "m-1", max_chars_per_item: 4000"#),
        "{handoff_hint}"
    );
}

#[tokio::test]
async fn thread_read_activity_lists_typed_items_with_ids_kinds_and_statuses() {
    let w = ThreadReadWorld::new();
    let target = w.record_completed_turn(&[
        AgUiEvent::TextMessageStart {
            message_id: "m-user".into(),
            role: "user".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: "m-user".into(),
            delta: "Inspect workspace\nand list files".into(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: "m-user".into(),
        },
        AgUiEvent::ToolCallStart {
            tool_call_id: "tc-1".into(),
            tool_call_name: "command".into(),
        },
        AgUiEvent::ToolCallArgs {
            tool_call_id: "tc-1".into(),
            delta: r#"{"command":"pwd"}"#.into(),
        },
        AgUiEvent::Custom {
            name: "tool.finished".into(),
            value: json!({ "toolCallId": "tc-1", "exitCode": 0 }),
        },
        AgUiEvent::ToolCallResult {
            message_id: "tr-1".into(),
            tool_call_id: "tc-1".into(),
            content: "/repo".into(),
            role: Some("tool".into()),
        },
        AgUiEvent::RunError {
            message: "minor warning".into(),
            code: None,
        },
    ]);

    let (res, is_err) = w
        .call_json(
            "orbyn_thread_read",
            json!({ "thread_id": target, "view": "activity" }),
        )
        .await;
    assert!(!is_err, "{res}");
    assert_eq!(res["thread"]["id"], target);
    assert_eq!(res["view"], "activity");

    let items = res["items"].as_array().unwrap();
    // Initial prompt message from `admit_run` + the 3 appended items above.
    assert_eq!(items.len(), 4);
    assert_eq!(items[1]["id"], "m-user");
    assert_eq!(items[1]["kind"], "user_message");
    assert_eq!(items[1]["role"], "user");
    assert_eq!(items[1]["status"], "completed");
    assert_eq!(items[1]["preview"], "Inspect workspace and list files");
    assert!(items[1]["seq"].as_i64().is_some());
    assert!(items[1]["ts"].as_str().is_some());
    assert_eq!(items[1]["total_chars"], 32);

    assert!(items[2]["id"].as_str().unwrap().starts_with("evt:"));
    assert_eq!(items[2]["kind"], "command_execution");
    assert_eq!(items[2]["status"], "success");

    assert!(items[3]["id"].as_str().unwrap().starts_with("evt:"));
    assert_eq!(items[3]["kind"], "error");
    assert_eq!(items[3]["status"], "failed");
}

#[tokio::test]
async fn thread_read_item_paginates_multibyte_utf8_chunks_and_default_page_size() {
    let w = ThreadReadWorld::new();
    let utf8_body = "前段-你好🚀世界-中段-🦀🎉漢字-後段";
    let large_body = "Z".repeat(9_000);
    let target = w.record_completed_turn(&[
        AgUiEvent::TextMessageStart {
            message_id: "m-utf8".into(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: "m-utf8".into(),
            delta: utf8_body.to_owned(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: "m-utf8".into(),
        },
        AgUiEvent::TextMessageStart {
            message_id: "m-large".into(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: "m-large".into(),
            delta: large_body.clone(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: "m-large".into(),
        },
    ]);

    // Walk UTF-8 string across pages of 6 chars.
    let mut offset = 0usize;
    let mut collected = String::new();
    let mut pages = 0usize;
    loop {
        let (page, is_err) = w
            .call_json(
                "orbyn_thread_read",
                json!({
                    "thread_id": target,
                    "view": "item",
                    "item_id": "m-utf8",
                    "max_chars_per_item": 6,
                    "text_offset": offset,
                }),
            )
            .await;
        assert!(!is_err, "{page}");
        assert_eq!(page["view"], "item");
        assert_eq!(page["item"]["id"], "m-utf8");
        assert_eq!(page["text_offset"], offset);
        assert_eq!(page["total_chars"], utf8_body.chars().count());
        let chunk = page["text"].as_str().unwrap();
        assert_eq!(page["item"]["text"], chunk);
        collected.push_str(chunk);
        pages += 1;
        match page["next_text_offset"].as_u64() {
            Some(next) => offset = usize::try_from(next).unwrap(),
            None => break,
        }
    }
    assert_eq!(collected, utf8_body);
    assert!(pages > 1);

    // Default `max_chars_per_item` (4_000) paginates 9,000-char item as 0 -> 4000 -> 8000 -> null.
    let (p1, is_err) = w
        .call_json(
            "orbyn_thread_read",
            json!({
                "thread_id": target,
                "view": "item",
                "item_id": "m-large",
            }),
        )
        .await;
    assert!(!is_err);
    assert_eq!(p1["text_offset"], 0);
    assert_eq!(p1["total_chars"], 9_000);
    assert_eq!(p1["text"].as_str().unwrap().chars().count(), 4_000);
    assert_eq!(p1["next_text_offset"], 4_000);
    assert_eq!(p1["item"]["truncated"], true);

    let (p2, _) = w
        .call_json(
            "orbyn_thread_read",
            json!({
                "thread_id": target,
                "view": "item",
                "item_id": "m-large",
                "text_offset": 4_000,
            }),
        )
        .await;
    assert_eq!(p2["text"].as_str().unwrap().chars().count(), 4_000);
    assert_eq!(p2["next_text_offset"], 8_000);

    let (p3, _) = w
        .call_json(
            "orbyn_thread_read",
            json!({
                "thread_id": target,
                "view": "item",
                "item_id": "m-large",
                "text_offset": 8_000,
            }),
        )
        .await;
    assert_eq!(p3["text"].as_str().unwrap().chars().count(), 1_000);
    assert_eq!(p3["next_text_offset"], Value::Null);
}

impl McpTestWorld for ThreadReadWorld {
    fn core(&self) -> &Core {
        &self.core
    }

    fn token(&self) -> &str {
        &self.token
    }
}

#[tokio::test]
async fn thread_read_item_rejects_missing_unknown_item_id_and_invalid_parameters() {
    let w = ThreadReadWorld::new();

    let (missing, is_err) = w
        .call_text(
            "orbyn_thread_read",
            json!({ "thread_id": w.thread, "view": "item" }),
        )
        .await;
    assert!(is_err);
    assert!(missing.contains("item_id"), "{missing}");

    let (blank, is_err) = w
        .call_text(
            "orbyn_thread_read",
            json!({ "thread_id": w.thread, "view": "item", "item_id": "   " }),
        )
        .await;
    assert!(is_err);
    assert!(blank.contains("item_id"), "{blank}");

    let (unknown, is_err) = w
        .call_text(
            "orbyn_thread_read",
            json!({ "thread_id": w.thread, "view": "item", "item_id": "missing-id" }),
        )
        .await;
    assert!(is_err);
    assert!(unknown.to_lowercase().contains("not found"), "{unknown}");

    for (args, expected) in [
        (
            json!({ "thread_id": w.thread, "view": "raw" }),
            "view must be summary, activity, or item.",
        ),
        (
            json!({
                "thread_id": w.thread,
                "view": "item",
                "item_id": "x",
                "text_offset": -1
            }),
            "text_offset must be a non-negative integer.",
        ),
        (
            json!({
                "thread_id": w.thread,
                "view": "item",
                "item_id": "x",
                "max_chars_per_item": 1.5
            }),
            "max_chars_per_item must be a non-negative integer.",
        ),
    ] {
        let (msg, is_err) = w.call_text("orbyn_thread_read", args).await;
        assert!(is_err, "{msg}");
        assert_eq!(msg, expected);
    }

    // Foreign-project thread remains isolated.
    let foreign_dir = w._dir.path().join("foreign");
    std::fs::create_dir_all(&foreign_dir).unwrap();
    let foreign_proj = w
        .core
        .store
        .add_project(NewProject {
            path: foreign_dir.to_str().unwrap(),
            name: "foreign",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let foreign_thread = w
        .core
        .store
        .create_thread(NewThread {
            project_id: foreign_proj.id,
            title: "foreign".into(),
            engine: "alpha".into(),
            model: None,
            cwd: foreign_dir.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    for args in [
        json!({ "thread_id": foreign_thread.id }),
        json!({ "thread_id": foreign_thread.id, "view": "summary" }),
        json!({ "thread_id": foreign_thread.id, "view": "activity" }),
        json!({ "thread_id": foreign_thread.id, "view": "item", "item_id": "any" }),
    ] {
        let (msg, is_err) = w.call_text("orbyn_thread_read", args.clone()).await;
        assert!(is_err, "{args}");
        assert!(msg.to_lowercase().contains("not found"), "{args}: {msg}");
    }
}

#[tokio::test]
async fn thread_interrupt_propagates_cancel_errors_instead_of_stopped_false() {
    let w = ThreadReadWorld::new();
    let own = w.core.store.thread(&w.thread).unwrap();
    let peer = w
        .core
        .store
        .create_thread(NewThread {
            project_id: w.project.clone(),
            title: "peer".into(),
            engine: "alpha".into(),
            model: None,
            cwd: own.cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = w
        .core
        .store
        .admit_run(crate::store::Admission {
            thread_id: &peer.id,
            prompt: "hello",
            actor: "test",
        })
        .unwrap();
    // Flip the run's owner epoch so runs.cancel() returns Err(CoreError::StaleOwner).
    w.core
        .store
        .writer_for_test()
        .execute(
            "UPDATE runs SET owner_epoch = 'stale-epoch' WHERE id = ?1",
            [&run.id],
        )
        .unwrap();
    let (_msg, is_err) = w
        .call_text("orbyn_thread_interrupt", json!({ "thread_id": peer.id }))
        .await;
    assert!(
        is_err,
        "orbyn_thread_interrupt must propagate cancel errors instead of returning stopped: false"
    );
}
