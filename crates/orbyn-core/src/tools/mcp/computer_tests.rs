use std::sync::Arc;
use std::time::Duration;

use orbyn_computer::{
    AxAction, AxElement, FakeDesktopDriver, NativeApp, NativeWindow, NormalizedRect, OcrTextBox,
    PasteResult, PointerAction, PointerButton, RecordedAction, Rect, WindowScreenshot,
};
use orbyn_contracts::{
    ActionKind, AppConsentDecision, ComputerMode, ComputerUseConfig, CreatePolicyRule,
    PermissionMode, PolicyEffect, UpsertAppConsentGrantRequest,
};
use serde_json::{Value, json};

use super::computer::{computer_action_for_config, computer_tool_specs};
use super::{INVALID_PARAMS, METHOD_NOT_FOUND, McpBinding, McpService};
use crate::conversation::questions::QuestionDesk;
use crate::governance::approvals::{ApprovalGate, RunScope};
use crate::governance::computer::{ComputerConfig, ComputerGateway, LocalBackend};
use crate::host::shell::ShellBridge;
use crate::project::workspace::Workspace;
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;
use crate::tools::skills::SkillService;

struct World {
    store: Arc<Store>,
    driver: Arc<FakeDesktopDriver>,
    mcp: McpService,
    token: String,
    thread_id: String,
    _dir: TempDir,
}

fn sample_driver() -> Arc<FakeDesktopDriver> {
    let driver = Arc::new(FakeDesktopDriver::new());
    driver.add_app(NativeApp {
        id: "com.apple.Safari".into(),
        name: "Safari".into(),
        pid: 4201,
        bundle_id: Some("com.apple.Safari".into()),
        icon_png: Some(vec![137, 80, 78, 71, 13, 10, 26, 10]),
        is_active: true,
    });
    driver.add_window(NativeWindow {
        id: 42,
        app_id: "com.apple.Safari".into(),
        pid: 4201,
        title: "Orbyn Docs".into(),
        bounds: Rect::new(0.0, 0.0, 1200.0, 800.0),
        is_focused: true,
        is_minimized: false,
    });
    driver.set_window_elements(
        42,
        vec![
            AxElement {
                element_id: "btn-submit".into(),
                role: "AXButton".into(),
                subrole: None,
                title: Some("Submit".into()),
                label: None,
                value: None,
                bounds: Some(NormalizedRect::new(100.0, 200.0, 120.0, 40.0)),
                enabled: true,
                focused: false,
                is_secure: false,
                actions: vec!["AXPress".into()],
                depth: 1,
                children: Vec::new(),
            },
            AxElement {
                element_id: "pw-field".into(),
                role: "AXSecureTextField".into(),
                subrole: None,
                title: Some("Password".into()),
                label: None,
                value: Some("super-secret-value".into()),
                bounds: Some(NormalizedRect::new(100.0, 120.0, 250.0, 36.0)),
                enabled: true,
                focused: true,
                is_secure: false,
                actions: vec!["AXSetValue".into()],
                depth: 1,
                children: Vec::new(),
            },
        ],
    );
    driver.set_ocr_boxes(
        42,
        vec![OcrTextBox {
            text: "Submit".into(),
            bounds: NormalizedRect::new(100.0, 200.0, 120.0, 40.0),
            confidence: 0.99,
        }],
    );
    driver.set_screenshot(
        42,
        WindowScreenshot {
            png_bytes: vec![137, 80, 78, 71, 13, 10, 26, 10],
            width: 1200,
            height: 800,
            scale_factor: 2.0,
        },
    );
    driver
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

    let driver = sample_driver();
    let shell = Arc::new(ShellBridge::default());
    let (lines, mut sent) = tokio::sync::mpsc::unbounded_channel();
    shell.attach(lines);
    let responder = shell.clone();
    tokio::spawn(async move {
        while let Some(line) = sent.recv().await {
            if let Some(id) = line.get("request_id").and_then(Value::as_str) {
                responder.on_line(
                    &json!({"type":"computer_overlay_answer","request_id":id,"ok":true})
                        .to_string(),
                );
            }
        }
    });
    let backend = Arc::new(
        LocalBackend::with_driver(ComputerConfig::default(), driver.clone()).with_shell(shell),
    );
    let gate = Arc::new(ApprovalGate::new(store.clone(), Duration::from_secs(5)));
    let gateway = Arc::new(ComputerGateway::new(store.clone(), gate.clone(), backend));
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
                thread_id: thread.id.clone(),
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
        driver,
        mcp,
        token,
        thread_id: thread.id,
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

fn parse_tool_payload(resp: &Value) -> Value {
    assert!(resp["error"].is_null(), "{resp}");
    assert_ne!(resp["result"]["isError"], true, "{resp}");
    let text = resp["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

fn set_mode(w: &World, mode: ComputerMode) {
    w.store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: mode != ComputerMode::Off,
            mode,
            pointer_pause: true,
            double_esc_abort: true,
        })
        .unwrap();
}

fn grant(w: &World, app_id: &str, decision: AppConsentDecision) {
    w.store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: app_id.into(),
            bundle_or_aumid: app_id.into(),
            display_name: app_id.into(),
            icon_data_url: None,
            decision,
        })
        .unwrap();
}

#[tokio::test]
async fn off_exposes_zero_computer_tools_and_rejects_calls() {
    let w = world();
    assert!(list_computer_tools(&w).await.is_empty());

    let resp = call_tool(&w, "computer_list_apps", json!({})).await;
    assert_eq!(resp["error"]["code"], METHOD_NOT_FOUND);
    assert!(w.driver.recorded_actions().is_empty());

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

#[test]
fn desktop_schema_documents_the_clipboard_restore_tradeoff() {
    let cfg = ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::Controlled,
        ..Default::default()
    };
    let specs = computer_tool_specs(&cfg);
    let desktop = specs
        .iter()
        .find(|spec| spec["name"] == "computer_desktop")
        .expect("computer_desktop spec");
    let description = desktop["description"].as_str().unwrap_or_default();
    assert!(description.contains("restore_clipboard"));
    assert!(description.to_lowercase().contains("rich"));
    let restore = &desktop["inputSchema"]["properties"]["restore_clipboard"];
    assert_eq!(restore["type"], "boolean");
    let help = restore["description"].as_str().unwrap_or_default();
    assert!(help.contains("Defaults to true"));
    assert!(help.contains("false"));
    assert!(help.to_lowercase().contains("html"));
}

#[tokio::test]
async fn guide_only_allows_observe_annotate_stop_and_blocks_mutating_tools() {
    let w = world();
    set_mode(&w, ComputerMode::GuideOnly);

    assert_eq!(
        list_computer_tools(&w).await,
        vec![
            "computer_list_apps",
            "computer_observe_window",
            "computer_annotate",
            "computer_clear_overlay",
            "computer_stop",
            "computer_browser_text",
            "computer_browser_screenshot",
        ]
    );

    for (tool, args) in [
        (
            "computer_ax_action",
            json!({ "app_id": "com.apple.Safari", "window_id": 42, "snapshot_id": "s1", "element_id": "e1", "action": "press" }),
        ),
        (
            "computer_pointer",
            json!({ "app_id": "com.apple.Safari", "window_id": 42, "kind": "click", "x": 100.0, "y": 100.0 }),
        ),
        (
            "computer_desktop",
            json!({ "command": "paste", "app_id": "com.apple.Safari", "window_id": 42, "text": "hi" }),
        ),
        (
            "computer_browser_navigate",
            json!({ "url": "https://example.com" }),
        ),
        ("computer_browser_click", json!({ "selector": "#ok" })),
    ] {
        let resp = call_tool(&w, tool, args).await;
        assert_eq!(resp["error"]["code"], INVALID_PARAMS, "{tool}: {resp}");
    }
    assert!(w.driver.recorded_actions().is_empty());

    let apps_payload = parse_tool_payload(&call_tool(&w, "computer_list_apps", json!({})).await);
    let app0 = &apps_payload["data"]["apps"][0];
    assert!(app0["id"] == "com.apple.Safari" && app0.get("icon_data_url").is_none());

    let obs_args = json!({ "app_id": "com.apple.Safari", "window_id": 42, "include_screenshot": true, "include_ocr": true });
    let obs_resp = call_tool(&w, "computer_observe_window", obs_args).await;
    let obs_payload = parse_tool_payload(&obs_resp);
    let elements = obs_payload["data"]["snapshot"]["elements"]
        .as_array()
        .unwrap();
    let secure = elements
        .iter()
        .find(|el| el["role"] == "AXSecureTextField")
        .unwrap();
    assert!(secure["is_secure"] == true && secure["value"].is_null());
    assert!(
        !obs_payload["data"]["snapshot"]["landmarks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(obs_payload["data"]["ocr"][0]["text"], "Submit");
    let shot = &obs_payload["data"]["screenshot"];
    assert!(shot.get("png_base64").is_none() && shot["width"] == 1200 && shot["height"] == 800);
    let blocks = obs_resp["result"]["content"].as_array().unwrap();
    assert!(blocks.len() == 2 && blocks[0]["type"] == "text" && blocks[1]["type"] == "image");
    assert!(
        blocks[1]["mimeType"] == "image/png"
            && blocks[1]["data"].as_str().is_some_and(|s| !s.is_empty())
    );

    for cmd in [
        json!({ "kind": "mark", "rect": { "x": 10.0, "y": 20.0, "width": 100.0, "height": 40.0 }, "label": "Click" }),
        json!({ "kind": "arrow", "from": { "x": 5.0, "y": 5.0 }, "to": { "x": 50.0, "y": 50.0 } }),
        json!({ "kind": "landmarks", "items": [{ "id": 1, "rect": { "x": 10.0, "y": 20.0, "width": 100.0, "height": 40.0 }, "label": "Submit" }] }),
    ] {
        let res = parse_tool_payload(
            &call_tool(&w, "computer_annotate", json!({ "command": cmd })).await,
        );
        assert_eq!(res["data"]["overlay"], true);
    }

    let clear = parse_tool_payload(&call_tool(&w, "computer_clear_overlay", json!({})).await);
    assert_eq!(clear["data"]["overlay"], true);
    assert_eq!(clear["data"]["command"]["kind"], "clear");

    let stop = parse_tool_payload(&call_tool(&w, "computer_stop", json!({})).await);
    assert_eq!(stop["data"]["stopped"], true);
    assert_eq!(stop["data"]["command"]["kind"], "clear");

    assert!(
        w.store.pending_for_thread(&w.thread_id).unwrap().is_empty(),
        "overlay tools in Guide-only mode need no approval"
    );
}

#[tokio::test]
async fn controlled_enforces_consent_blocks_protected_and_executes_native_actions() {
    let w = world();
    set_mode(&w, ComputerMode::Controlled);

    assert_eq!(
        list_computer_tools(&w).await,
        vec![
            "computer_list_apps",
            "computer_observe_window",
            "computer_annotate",
            "computer_clear_overlay",
            "computer_stop",
            "computer_browser_text",
            "computer_browser_screenshot",
            "computer_ax_action",
            "computer_pointer",
            "computer_browser_navigate",
            "computer_browser_click",
            "computer_desktop",
        ]
    );

    let obs = parse_tool_payload(
        &call_tool(
            &w,
            "computer_observe_window",
            json!({ "app_id": "com.apple.Safari" }),
        )
        .await,
    );
    let snap_id = obs["data"]["snapshot"]["snapshot_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let btn_id = obs["data"]["snapshot"]["elements"][0]["element_id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Missing consent blocks ax_action.
    let unconsented = call_tool(
        &w,
        "computer_ax_action",
        json!({ "app_id": "com.apple.Safari", "window_id": 42, "snapshot_id": snap_id, "element_id": btn_id, "action": "press" }),
    )
    .await;
    assert_eq!(unconsented["result"]["isError"], true, "{unconsented}");

    // Protected password manager is hard-blocked at both grant storage and gateway execution.
    assert!(
        w.store
            .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
                app_id: "com.1password.1password".into(),
                bundle_or_aumid: "com.1password.1password".into(),
                display_name: "1Password".into(),
                icon_data_url: None,
                decision: AppConsentDecision::AlwaysAllow,
            })
            .is_err()
    );
    let protected = call_tool(
        &w,
        "computer_pointer",
        json!({ "app_id": "com.1password.1password", "window_id": 42, "kind": "click", "x": 100.0, "y": 100.0 }),
    )
    .await;
    assert_eq!(protected["result"]["isError"], true, "{protected}");

    // Deny grant blocks action.
    grant(&w, "com.apple.Safari", AppConsentDecision::Deny);
    let denied = call_tool(
        &w,
        "computer_pointer",
        json!({ "app_id": "com.apple.Safari", "window_id": 42, "kind": "click", "x": 100.0, "y": 100.0 }),
    )
    .await;
    assert_eq!(denied["result"]["isError"], true, "{denied}");
    assert!(w.driver.recorded_actions().is_empty());

    // AllowOnce permits exactly one action, then rejects the next.
    grant(&w, "com.apple.Safari", AppConsentDecision::AllowOnce);
    let first = parse_tool_payload(
        &call_tool(
            &w,
            "computer_ax_action",
            json!({ "app_id": "com.apple.Safari", "window_id": 42, "snapshot_id": snap_id, "element_id": btn_id, "action": "press" }),
        )
        .await,
    );
    assert_eq!(first["data"]["ok"], true);
    let second = call_tool(
        &w,
        "computer_pointer",
        json!({ "app_id": "com.apple.Safari", "window_id": 42, "kind": "click", "x": 150.0, "y": 210.0 }),
    )
    .await;
    assert_eq!(second["result"]["isError"], true, "{second}");

    // AlwaysAllow permits pointer + paste (including PasteNotConsumed without retry).
    grant(&w, "com.apple.Safari", AppConsentDecision::AlwaysAllow);
    let ptr = parse_tool_payload(
        &call_tool(
            &w,
            "computer_pointer",
            json!({ "app_id": "com.apple.Safari", "window_id": 42, "kind": "click", "x": 150.0, "y": 210.0 }),
        )
        .await,
    );
    assert_eq!(ptr["data"]["ok"], true);

    w.driver.set_paste_outcome(PasteResult::PasteNotConsumed {
        restored: true,
        reason: "clipboard not read before timeout".into(),
    });
    let paste = parse_tool_payload(
        &call_tool(
            &w,
            "computer_desktop",
            json!({ "command": "paste", "app_id": "com.apple.Safari", "window_id": 42, "text": "top-secret-paste" }),
        )
        .await,
    );
    assert_eq!(paste["data"]["status"], "paste_not_consumed");
    assert_eq!(paste["data"]["restored"], true);

    let recorded = w.driver.recorded_actions();
    assert_eq!(
        recorded.len(),
        3,
        "paste must not blind-retry: {recorded:?}"
    );
    assert!(matches!(
        &recorded[0],
        RecordedAction::Ax {
            window_id: 42,
            action: AxAction::Press,
            ..
        }
    ));
    assert!(matches!(
        &recorded[1],
        RecordedAction::Pointer {
            window_id: 42,
            action: PointerAction::Click {
                button: PointerButton::Left,
                click_count: 1,
                ..
            }
        }
    ));
    assert!(matches!(
        &recorded[2],
        RecordedAction::Paste { window_id: 42, text, .. } if text == "top-secret-paste"
    ));

    // Audit log must record the actions and redact the pasted text.
    let audit = w.store.list_audit(Some(&w.thread_id), 50).unwrap();
    let serialized = serde_json::to_string(&audit).unwrap();
    assert!(audit.iter().any(|row| row.action == "computer.act"));
    assert!(
        !serialized.contains("top-secret-paste"),
        "pasted text leaked into audit log"
    );

    let unknown = call_tool(&w, "computer_unknown", json!({})).await;
    assert_eq!(unknown["error"]["code"], METHOD_NOT_FOUND);
}
