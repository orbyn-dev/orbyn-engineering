use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

use orbyn_computer::{
    AxElement, CapturedFrame, FakeDesktopDriver, NativeApp, NativeDisplay, NativeWindow,
    NormalizedRect, Rect, StreamConfig,
};
use orbyn_contracts::{
    ActionKind, AppConsentDecision, ComputerAction, ComputerMode, ComputerUseConfig,
    CreatePolicyRule, PolicyEffect, UpsertAppConsentGrantRequest,
};
use serde_json::{Value, json};

use crate::governance::approvals::ApprovalGate;
use crate::governance::computer::{Caller, ComputerConfig, ComputerGateway, LocalBackend};
use crate::host::shell::ShellBridge;
use crate::store::{NewProject, NewThread, Store};
use crate::testing::TempDir;
use crate::tools::mcp::computer::{computer_action_for_config, computer_tool_specs};

struct Harness {
    store: Arc<Store>,
    driver: Arc<FakeDesktopDriver>,
    gateway: ComputerGateway,
    thread_id: String,
    shell_messages: Arc<Mutex<Vec<Value>>>,
    shell_notify: Arc<Notify>,
    _dir: TempDir,
}

impl Harness {
    fn new(mode: ComputerMode) -> Self {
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
        let thread = store
            .create_thread(NewThread {
                project_id: project.id,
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
        store
            .add_rule(
                &CreatePolicyRule {
                    effect: PolicyEffect::Allow,
                    kind: ActionKind::Computer,
                    pattern: "*".into(),
                    engine: None,
                    note: None,
                },
                "t",
            )
            .unwrap();
        store
            .save_computer_use_config(&ComputerUseConfig {
                enabled: mode != ComputerMode::Off,
                mode,
                pointer_pause: true,
                double_esc_abort: true,
            })
            .unwrap();

        let driver = Arc::new(FakeDesktopDriver::new());
        driver.add_display(NativeDisplay {
            id: 1,
            bounds: Rect::new(0.0, 0.0, 1440.0, 900.0),
            is_main: true,
            scale_factor: 2.0,
        });
        driver.add_display(NativeDisplay {
            id: 2,
            bounds: Rect::new(1440.0, 0.0, 2560.0, 1440.0),
            is_main: false,
            scale_factor: 2.0,
        });
        driver.add_app(NativeApp {
            id: "com.apple.Safari".into(),
            name: "Safari".into(),
            pid: 4201,
            bundle_id: Some("com.apple.Safari".into()),
            icon_png: None,
            is_active: true,
        });
        // Window placed on secondary monitor (origin x = 1440) to test multi-monitor coordinates.
        driver.add_window(NativeWindow {
            id: 42,
            app_id: "com.apple.Safari".into(),
            pid: 4201,
            title: "Orbyn Docs".into(),
            bounds: Rect::new(1500.0, 100.0, 1000.0, 800.0),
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
                    bounds: Some(NormalizedRect::new(200.0, 300.0, 100.0, 50.0)),
                    enabled: true,
                    focused: false,
                    is_secure: false,
                    actions: vec!["AXPress".into()],
                    depth: 1,
                    children: Vec::new(),
                },
                AxElement {
                    element_id: "btn-cancel".into(),
                    role: "AXButton".into(),
                    subrole: None,
                    title: Some("Cancel".into()),
                    label: None,
                    value: None,
                    bounds: Some(NormalizedRect::new(50.0, 300.0, 100.0, 50.0)),
                    enabled: true,
                    focused: false,
                    is_secure: false,
                    actions: vec!["AXPress".into()],
                    depth: 1,
                    children: Vec::new(),
                },
            ],
        );

        let shell = Arc::new(ShellBridge::default());
        let shell_messages = Arc::new(Mutex::new(Vec::new()));
        let shell_notify = Arc::new(Notify::new());
        let (lines, mut rx) = tokio::sync::mpsc::unbounded_channel();
        shell.attach(lines);
        let responder = Arc::clone(&shell);
        let captured = Arc::clone(&shell_messages);
        let notify = Arc::clone(&shell_notify);
        tokio::spawn(async move {
            while let Some(line) = rx.recv().await {
                captured.lock().unwrap().push(line.clone());
                if let Some(id) = line.get("request_id").and_then(Value::as_str) {
                    responder.on_line(
                        &json!({"type":"computer_overlay_answer","request_id":id,"ok":true})
                            .to_string(),
                    );
                }
                notify.notify_waiters();
            }
        });

        let backend = Arc::new(
            LocalBackend::with_driver(ComputerConfig::default(), driver.clone()).with_shell(shell),
        );
        let gate = Arc::new(ApprovalGate::new(
            Arc::clone(&store),
            Duration::from_secs(5),
        ));
        let gateway = ComputerGateway::new(Arc::clone(&store), gate, backend);
        Self {
            store,
            driver,
            gateway,
            thread_id: thread.id,
            shell_messages,
            shell_notify,
            _dir: dir,
        }
    }

    fn grant_safari(&self) {
        self.store
            .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
                app_id: "com.apple.Safari".into(),
                display_name: "Safari".into(),
                bundle_or_aumid: "com.apple.Safari".into(),
                icon_data_url: None,
                decision: AppConsentDecision::AlwaysAllow,
            })
            .unwrap();
    }

    fn caller(&self) -> Caller<'_> {
        Caller::Direct {
            thread_id: &self.thread_id,
            actor: "t",
        }
    }

    async fn drain_commands(&self, expected: usize) -> Vec<Value> {
        loop {
            let notified = self.shell_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut guard = self.shell_messages.lock().unwrap();
                if guard.len() >= expected {
                    return guard
                        .drain(..)
                        .filter_map(|msg| msg.get("command").cloned())
                        .collect();
                }
            }
            if expected == 0 {
                tokio::task::yield_now().await;
                return self
                    .shell_messages
                    .lock()
                    .unwrap()
                    .drain(..)
                    .filter_map(|msg| msg.get("command").cloned())
                    .collect();
            }
            notified.await;
        }
    }
}

#[tokio::test]
async fn pointer_and_ax_press_automatically_emit_pre_click_ripple_and_target_highlight() {
    let h = Harness::new(ComputerMode::Controlled);
    h.grant_safari();

    // 1. Semantic click on secondary-monitor window (origin 1500, 100; size 1000x800).
    // Submit button normalized bounds: (200, 300, 100, 50) -> center (250, 325)
    // Screen rect: (1700, 340, 100, 40), screen center: (1750, 360).
    h.gateway
        .act(
            h.caller(),
            ComputerAction {
                action: "desktop.pointer".into(),
                target: "42".into(),
                args: json!({
                    "app_id": "com.apple.Safari",
                    "window_id": 42,
                    "kind": "click",
                    "target": "Submit button"
                }),
            },
        )
        .await
        .expect("semantic click");

    let cmds = h.drain_commands(2).await;
    assert_eq!(cmds.len(), 2, "expected Mark + PreClickRipple: {cmds:?}");
    assert_eq!(cmds[0]["kind"], "mark");
    assert_eq!(cmds[0]["rect"]["x"], 1700.0);
    assert_eq!(cmds[0]["rect"]["y"], 340.0);
    assert_eq!(cmds[1]["kind"], "pre_click_ripple");
    assert_eq!(cmds[1]["x"], 1750.0);
    assert_eq!(cmds[1]["y"], 360.0);

    // 2. Drag emits Arrow + PreClickRipple.
    h.gateway
        .act(
            h.caller(),
            ComputerAction {
                action: "desktop.pointer".into(),
                target: "42".into(),
                args: json!({
                    "app_id": "com.apple.Safari",
                    "window_id": 42,
                    "kind": "drag",
                    "from_x": 100.0,
                    "from_y": 200.0,
                    "to_x": 600.0,
                    "to_y": 500.0
                }),
            },
        )
        .await
        .expect("drag");
    let cmds = h.drain_commands(2).await;
    assert_eq!(cmds.len(), 2, "{cmds:?}");
    assert_eq!(cmds[0]["kind"], "arrow");
    assert_eq!(cmds[1]["kind"], "pre_click_ripple");
    assert_eq!(cmds[1]["x"], 1600.0);
    assert_eq!(cmds[1]["y"], 260.0);

    // 3. AX confirm (maps to AxAction::Press) emits Mark + PreClickRipple.
    h.gateway
        .act(
            h.caller(),
            ComputerAction {
                action: "desktop.ax-action".into(),
                target: "42".into(),
                args: json!({
                    "app_id": "com.apple.Safari",
                    "window_id": 42,
                    "action": "confirm",
                    "target": "Submit button"
                }),
            },
        )
        .await
        .expect("ax confirm");
    let cmds = h.drain_commands(2).await;
    assert_eq!(cmds.len(), 2, "{cmds:?}");
    assert_eq!(cmds[0]["kind"], "mark");
    assert_eq!(cmds[1]["kind"], "pre_click_ripple");
    assert_eq!(cmds[1]["x"], 1750.0);
    assert_eq!(cmds[1]["y"], 360.0);

    // 4. Non-click hover does NOT emit PreClickRipple.
    h.gateway
        .act(
            h.caller(),
            ComputerAction {
                action: "desktop.pointer".into(),
                target: "42".into(),
                args: json!({
                    "app_id": "com.apple.Safari",
                    "window_id": 42,
                    "kind": "hover",
                    "x": 500.0,
                    "y": 500.0
                }),
            },
        )
        .await
        .expect("hover");
    assert!(h.drain_commands(0).await.is_empty());
}

#[tokio::test]
async fn computer_draw_supports_all_guide_only_shapes_and_semantic_targets() {
    let h = Harness::new(ComputerMode::GuideOnly);
    let cfg = h.gateway.config();
    assert!(
        computer_tool_specs(&cfg)
            .iter()
            .any(|spec| spec["name"] == "computer_draw")
    );

    let cases = [
        (
            json!({ "kind": "circle", "target": r#"@"Submit button""#, "label": "Click Submit" }),
            "circle",
        ),
        (
            json!({ "kind": "arrow", "from_target": "Cancel button", "to_target": "Submit button", "label": "Then press" }),
            "arrow",
        ),
        (
            json!({ "kind": "step", "step_number": 1, "target": "Submit button", "label": "Step one" }),
            "landmarks",
        ),
        (
            json!({ "kind": "label", "target": "Submit button", "label": "Primary CTA" }),
            "mark",
        ),
        (
            json!({ "kind": "answer", "target": "Submit button", "title": "Summary", "body": "Press Submit to finish." }),
            "answer_card",
        ),
        (json!({ "kind": "clear" }), "clear"),
    ];

    for (args, expected_kind) in cases {
        let action = computer_action_for_config(&cfg, "computer_draw", &args)
            .expect("allowed in guide_only")
            .expect("action");
        let res = h.gateway.act(h.caller(), action).await.expect("draw ok");
        assert_eq!(res.data["command"]["kind"], expected_kind, "{res:?}");
    }

    // Layer 3 blocks computer_draw when grounded against a protected app (1Password).
    {
        let handle = h.driver.state_handle();
        let mut st = handle.lock().unwrap();
        for app in &mut st.apps {
            app.is_active = false;
        }
        st.apps.push(NativeApp {
            id: "com.agilebits.onepassword7".into(),
            name: "1Password".into(),
            pid: 9999,
            bundle_id: Some("com.agilebits.onepassword7".into()),
            icon_png: None,
            is_active: true,
        });
        st.windows.push(NativeWindow {
            id: 99,
            app_id: "com.agilebits.onepassword7".into(),
            pid: 9999,
            title: "1Password".into(),
            bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
            is_focused: true,
            is_minimized: false,
        });
    }
    let blocked = computer_action_for_config(
        &cfg,
        "computer_draw",
        &json!({ "kind": "circle", "target": "Unlock button" }),
    )
    .unwrap()
    .unwrap();
    assert!(
        h.gateway.act(h.caller(), blocked).await.is_err(),
        "protected foreground app must block semantic computer_draw"
    );

    // Layer 3 blocks protected keywords in `from_target`, `to_target`, and `steps[*].target`.
    for blocked_args in [
        json!({ "kind": "arrow", "app_id": "com.apple.Safari", "from_target": "Password field", "to_target": "Submit button" }),
        json!({ "kind": "arrow", "app_id": "com.apple.Safari", "from_target": "Cancel button", "to_target": "Keychain access" }),
        json!({
            "kind": "step",
            "app_id": "com.apple.Safari",
            "steps": [
                { "step_number": 1, "target": "Submit button", "label": "Ok" },
                { "step_number": 2, "target": "1Password autofill", "label": "Blocked" }
            ]
        }),
    ] {
        let action = computer_action_for_config(&cfg, "computer_draw", &blocked_args)
            .unwrap()
            .unwrap();
        assert!(
            h.gateway.act(h.caller(), action).await.is_err(),
            "protected target in draw args must be blocked: {blocked_args}"
        );
    }

    // `app_id`-only draw resolves and pins the concrete window before Layer 3, so a
    // protected window title on a non-protected app is blocked without TOCTOU.
    {
        let handle = h.driver.state_handle();
        let mut st = handle.lock().unwrap();
        if let Some(win) = st.windows.iter_mut().find(|w| w.id == 42) {
            win.title = "Safari — Saved Passwords".into();
        }
    }
    let app_only_protected_title = computer_action_for_config(
        &cfg,
        "computer_draw",
        &json!({ "kind": "circle", "app_id": "com.apple.Safari", "target": "Submit button" }),
    )
    .unwrap()
    .unwrap();
    assert!(
        h.gateway
            .act(h.caller(), app_only_protected_title)
            .await
            .is_err(),
        "app_id-only draw must pin window and fail Layer 3 on protected window title"
    );
}

#[tokio::test]
async fn stream_auto_stops_on_pause_abort_computer_stop_and_shutdown() {
    let h = Harness::new(ComputerMode::GuideOnly);

    let display_id = h
        .gateway
        .start_stream(None, StreamConfig::default())
        .await
        .expect("start stream");
    assert_eq!(display_id, 1);
    assert!(h.driver.is_stream_active());

    let pushed = h.driver.push_stream_frame(CapturedFrame {
        seq: 0,
        captured_at_ms: 100,
        display_id,
        width: 1280,
        height: 800,
        scale_factor: 1.0,
        jpeg_bytes: vec![0xFF, 0xD8, 0xFF],
        thumb_luma: vec![50; 32 * 18],
    });
    assert!(pushed.is_some());
    assert_eq!(
        h.gateway
            .latest_stream_frame(None)
            .await
            .unwrap()
            .unwrap()
            .seq,
        1
    );

    // Pause stops the stream automatically.
    h.gateway.pause().await;
    assert!(!h.driver.is_stream_active());

    // Restart and verify `abort()` stops the stream.
    h.gateway
        .start_stream(Some(2), StreamConfig::default())
        .await
        .unwrap();
    assert!(h.driver.is_stream_active());
    h.gateway.abort().await;
    assert!(!h.driver.is_stream_active());

    // Restart and verify `computer_stop` (`overlay.clear` with `stopped: true`) stops the stream.
    h.gateway
        .start_stream(None, StreamConfig::default())
        .await
        .unwrap();
    assert!(h.driver.is_stream_active());
    let stop_action = computer_action_for_config(&h.gateway.config(), "computer_stop", &json!({}))
        .unwrap()
        .unwrap();
    h.gateway.act(h.caller(), stop_action).await.unwrap();
    assert!(!h.driver.is_stream_active());

    // Restart and verify `shutdown()` stops the stream.
    h.gateway
        .start_stream(None, StreamConfig::default())
        .await
        .unwrap();
    assert!(h.driver.is_stream_active());
    h.gateway.shutdown().await;
    assert!(!h.driver.is_stream_active());

    // Turning Computer Use Off rejects starting a new stream.
    h.store
        .save_computer_use_config(&ComputerUseConfig::default())
        .unwrap();
    assert!(
        h.gateway
            .start_stream(None, StreamConfig::default())
            .await
            .is_err()
    );
}
