use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    ActionKind, ComputerAction, ComputerMode, ComputerStatus, ComputerUseConfig, CreatePolicyRule,
    PermissionMode, PolicyEffect,
};
use serde_json::{Value, json};

use super::computer::{computer_action_for_config, computer_tool_specs};
use super::{INVALID_PARAMS, METHOD_NOT_FOUND, McpBinding, McpService};
use crate::conversation::questions::QuestionDesk;
use crate::error::Result;
use crate::governance::approvals::{ApprovalGate, RunScope};
use crate::governance::computer::{
    ComputerBackend, ComputerCommand, ComputerGateway, ResolvedAction,
};
use crate::project::workspace::Workspace;
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;
use crate::tools::skills::SkillService;

struct StubBackend {
    calls: AtomicUsize,
}

#[async_trait]
impl ComputerBackend for StubBackend {
    async fn resolve(&self, action: &ComputerAction) -> Result<ResolvedAction> {
        let kind = if action.action.starts_with("browser.") {
            ActionKind::Browser
        } else {
            ActionKind::Computer
        };
        let suffix = action
            .action
            .strip_prefix("desktop.")
            .unwrap_or(&action.action);
        let target = format!("{suffix} {}", action.target).trim().to_owned();
        Ok(ResolvedAction {
            kind,
            target: target.clone(),
            summary: format!("Stub: {target}"),
            command: if action.action.starts_with("overlay.") {
                ComputerCommand::DesktopOverlay {
                    command: action.action.clone(),
                    payload: action.args.clone(),
                }
            } else if kind == ActionKind::Browser {
                ComputerCommand::BrowserText
            } else {
                ComputerCommand::Desktop {
                    command: suffix.to_owned(),
                    args: Vec::new(),
                }
            },
        })
    }

    async fn perform(&self, action: &ResolvedAction) -> Result<Value> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match &action.command {
            ComputerCommand::DesktopOverlay { command, payload } => {
                Ok(json!({ "overlay": true, "command": command, "payload": payload }))
            }
            _ => Ok(json!({ "target": action.target })),
        }
    }

    fn status(&self) -> ComputerStatus {
        ComputerStatus {
            desktop_control: true,
            desktop_path: None,
            desktop_version: None,
            browser_control: true,
            browser_path: None,
            problem: None,
        }
    }
}

struct World {
    store: Arc<Store>,
    backend: Arc<StubBackend>,
    mcp: McpService,
    token: String,
    _dir: TempDir,
}

fn world() -> World {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("db"), "e").unwrap());
    let project = store
        .add_project(NewProject {
            path: "/r",
            name: "r",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "t").unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "t".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/r".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "p",
            actor: "t",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();

    for kind in [ActionKind::Computer, ActionKind::Browser] {
        store
            .add_rule(
                &CreatePolicyRule {
                    effect: PolicyEffect::Allow,
                    kind,
                    pattern: "*".into(),
                    engine: None,
                    note: None,
                },
                "t",
            )
            .unwrap();
    }

    let backend = Arc::new(StubBackend {
        calls: AtomicUsize::new(0),
    });
    let gate = Arc::new(ApprovalGate::new(store.clone(), Duration::from_secs(5)));
    let gateway = Arc::new(ComputerGateway::new(
        store.clone(),
        gate.clone(),
        backend.clone(),
    ));
    let questions = Arc::new(QuestionDesk::new(store.clone(), Duration::from_secs(5)));
    let workspace = Arc::new(
        Workspace::new(store.clone(), dir.path().to_path_buf(), String::new(), None).unwrap(),
    );
    let skills = Arc::new(SkillService::new(
        store.clone(),
        workspace,
        dir.path().to_path_buf(),
    ));
    let mcp = McpService::new(gate, questions, skills, gateway);
    let token = mcp
        .register(McpBinding {
            scope: RunScope {
                run_id: run.id,
                thread_id: thread.id,
                project_id: project.id,
                engine: "fake".into(),
                family: "fake".into(),
                write_scope: None,
                mode: PermissionMode::Supervised,
            },
            permission_prompt: false,
            skills: Vec::new(),
        })
        .unwrap();
    World {
        _dir: dir,
        store,
        backend,
        mcp,
        token,
    }
}

async fn list_computer_tools(w: &World) -> Vec<String> {
    let resp = w
        .mcp
        .handle(
            &w.token,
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
        .filter(|name| name.starts_with("computer_"))
        .map(str::to_owned)
        .collect()
}

async fn call_tool(w: &World, name: &str, arguments: Value) -> Value {
    w.mcp
        .handle(
            &w.token,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": name, "arguments": arguments },
            }),
        )
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn off_exposes_zero_computer_tools_and_rejects_calls() {
    let w = world();
    assert!(list_computer_tools(&w).await.is_empty());

    let resp = call_tool(&w, "computer_list_apps", json!({})).await;
    assert_eq!(resp["error"]["code"], METHOD_NOT_FOUND);
    assert_eq!(w.backend.calls.load(Ordering::SeqCst), 0);

    let cfg = ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::Off,
        ..Default::default()
    };
    assert!(computer_tool_specs(&cfg).is_empty());
    assert_eq!(
        computer_action_for_config(&cfg, "computer_desktop", &json!({}))
            .unwrap_err()
            .0,
        METHOD_NOT_FOUND
    );
}

#[tokio::test]
async fn guide_only_exposes_exact_six_tools_and_rejects_controlled_calls() {
    let w = world();
    w.store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::GuideOnly,
            pointer_pause: true,
            double_esc_abort: true,
        })
        .unwrap();

    let listed = list_computer_tools(&w).await;
    assert_eq!(
        listed,
        vec![
            "computer_list_apps",
            "computer_observe_window",
            "computer_annotate",
            "computer_clear_overlay",
            "computer_browser_text",
            "computer_browser_screenshot",
        ]
    );

    for disabled in [
        (
            "computer_desktop",
            json!({ "command": "click", "target": "@s1:e1" }),
        ),
        (
            "computer_browser_navigate",
            json!({ "url": "https://example.com" }),
        ),
        ("computer_browser_click", json!({ "selector": "#ok" })),
    ] {
        let resp = call_tool(&w, disabled.0, disabled.1).await;
        assert_eq!(resp["error"]["code"], INVALID_PARAMS, "{resp}");
    }
    assert_eq!(w.backend.calls.load(Ordering::SeqCst), 0);

    let annotate = call_tool(
        &w,
        "computer_annotate",
        json!({ "command": { "kind": "mark", "rect": { "x": 1.0, "y": 2.0, "width": 10.0, "height": 10.0 } } }),
    )
    .await;
    assert!(annotate["error"].is_null(), "{annotate}");
    assert_eq!(annotate["result"]["isError"], Value::Null);

    let clear = call_tool(&w, "computer_clear_overlay", json!({})).await;
    assert!(clear["error"].is_null(), "{clear}");

    let observe = call_tool(
        &w,
        "computer_observe_window",
        json!({ "app_id": "com.apple.Safari" }),
    )
    .await;
    assert!(observe["error"].is_null(), "{observe}");
    let observe_win = call_tool(
        &w,
        "computer_observe_window",
        json!({ "app_id": "com.apple.Safari", "window_id": "win-42" }),
    )
    .await;
    assert!(observe_win["error"].is_null(), "{observe_win}");
    assert_eq!(
        observe_win["result"]["isError"],
        Value::Null,
        "{observe_win}"
    );
    assert_eq!(w.backend.calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn controlled_exposes_all_nine_tools_and_executes_desktop_calls() {
    let w = world();
    w.store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            pointer_pause: true,
            double_esc_abort: true,
        })
        .unwrap();

    let listed = list_computer_tools(&w).await;
    assert_eq!(
        listed,
        vec![
            "computer_list_apps",
            "computer_observe_window",
            "computer_annotate",
            "computer_clear_overlay",
            "computer_browser_text",
            "computer_browser_screenshot",
            "computer_browser_navigate",
            "computer_browser_click",
            "computer_desktop",
        ]
    );
    let specs = computer_tool_specs(&w.store.computer_use_config().unwrap());
    let desktop_spec = specs
        .iter()
        .find(|t| t["name"] == "computer_desktop")
        .unwrap();
    assert!(desktop_spec["inputSchema"]["properties"]["app_id"].is_object());

    let missing_app = call_tool(
        &w,
        "computer_desktop",
        json!({ "command": "click", "target": "@s1:e2" }),
    )
    .await;
    assert_eq!(missing_app["result"]["isError"], true, "{missing_app}");
    let unconsented = call_tool(
        &w,
        "computer_desktop",
        json!({ "command": "click", "target": "@s1:e2", "app_id": "com.apple.Safari" }),
    )
    .await;
    assert_eq!(unconsented["result"]["isError"], true, "{unconsented}");
    assert_eq!(w.backend.calls.load(Ordering::SeqCst), 0);

    w.store
        .upsert_computer_app_grant(&orbyn_contracts::UpsertAppConsentGrantRequest {
            app_id: "com.apple.Safari".into(),
            bundle_or_aumid: "com.apple.Safari".into(),
            display_name: "Safari".into(),
            icon_data_url: None,
            decision: orbyn_contracts::AppConsentDecision::AlwaysAllow,
        })
        .unwrap();

    let desktop = call_tool(
        &w,
        "computer_desktop",
        json!({ "command": "click", "target": "@s1:e2", "app_id": "com.apple.Safari" }),
    )
    .await;
    assert!(desktop["error"].is_null(), "{desktop}");
    assert_ne!(desktop["result"]["isError"], true, "{desktop}");
    assert_eq!(w.backend.calls.load(Ordering::SeqCst), 1);

    let unknown = call_tool(&w, "computer_unknown", json!({})).await;
    assert_eq!(unknown["error"]["code"], METHOD_NOT_FOUND);
}
