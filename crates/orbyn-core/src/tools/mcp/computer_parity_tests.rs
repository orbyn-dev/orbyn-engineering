use orbyn_computer::{
    AxAction, KeyAction, KeyModifier, NativeDisplay, PointerAction, PointerButton, RecordedAction,
    Rect, WindowScreenshot,
};
use orbyn_contracts::{
    AppConsentDecision, ComputerMode, ComputerResult, ComputerUseConfig,
    UpsertAppConsentGrantRequest,
};
use serde_json::json;

use super::super::computer::{computer_action_for_config, computer_tool_specs, format_tool_result};
use super::{
    METHOD_NOT_FOUND, call_tool, list_computer_tools, parse_tool_payload, set_mode, world,
};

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
async fn new_top_level_tools_dispatch_and_enforce_launch_policy_and_wait_bounds() {
    let w = world();
    w.driver.add_display(NativeDisplay {
        id: 1,
        bounds: Rect::new(0.0, 0.0, 1440.0, 900.0),
        is_main: true,
        scale_factor: 2.0,
    });
    w.driver.set_display_screenshot(
        1,
        WindowScreenshot {
            png_bytes: vec![137, 80, 78, 71, 13, 10, 26, 10],
            width: 2880,
            height: 1800,
            scale_factor: 2.0,
        },
    );
    set_mode(&w, ComputerMode::GuideOnly);

    let windows_payload = parse_tool_payload(
        &call_tool(
            &w,
            "computer_list_windows",
            json!({ "app_id": "com.apple.Safari" }),
        )
        .await,
    );
    assert_eq!(windows_payload["data"]["windows"][0]["id"], 42);

    let displays_payload =
        parse_tool_payload(&call_tool(&w, "computer_list_displays", json!({})).await);
    assert_eq!(displays_payload["data"]["displays"][0]["id"], 1);
    assert_eq!(displays_payload["data"]["displays"][0]["is_main"], true);

    let shot_resp = call_tool(&w, "computer_screenshot", json!({})).await;
    let shot_blocks = shot_resp["result"]["content"].as_array().unwrap();
    assert_eq!(shot_blocks.len(), 2);
    assert_eq!(shot_blocks[1]["type"], "image");
    assert_eq!(shot_blocks[1]["mimeType"], "image/png");
    assert!(shot_blocks[1]["data"].as_str().is_some());
    let shot_payload = parse_tool_payload(&shot_resp);
    assert_eq!(shot_payload["data"]["width"], 2880);
    assert!(shot_payload["data"]["png_base64"].is_null());

    let wait_ok = parse_tool_payload(&call_tool(&w, "computer_wait", json!({ "ms": 0 })).await);
    assert_eq!(wait_ok["data"]["ok"], true);
    assert_eq!(wait_ok["data"]["waited_ms"], 0);

    let wait_over = call_tool(&w, "computer_wait", json!({ "ms": 30_001 })).await;
    assert_eq!(wait_over["result"]["isError"], true);

    // Switch to Controlled mode and test launch, key, type, paste.
    set_mode(&w, ComputerMode::Controlled);

    // Layer 3 blocks launching protected password/keychain apps even before consent.
    let blocked_launch = call_tool(
        &w,
        "computer_launch",
        json!({ "app_id": "com.agilebits.onepassword7" }),
    )
    .await;
    assert_eq!(blocked_launch["result"]["isError"], true);

    // Layer 4 blocks launching an unconsented app.
    let unconsented_launch = call_tool(
        &w,
        "computer_launch",
        json!({ "app_id": "com.apple.TextEdit" }),
    )
    .await;
    assert_eq!(unconsented_launch["result"]["isError"], true);

    // Grant per-app consent for TextEdit and Safari, then exercise launch/key/type/paste.
    for (app_id, display_name) in [
        ("com.apple.TextEdit", "TextEdit"),
        ("com.apple.Safari", "Safari"),
    ] {
        w.store
            .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
                app_id: app_id.into(),
                display_name: display_name.into(),
                bundle_or_aumid: app_id.into(),
                icon_data_url: None,
                decision: AppConsentDecision::AlwaysAllow,
            })
            .unwrap();
    }

    let launched = parse_tool_payload(
        &call_tool(
            &w,
            "computer_launch",
            json!({ "app_id": "com.apple.TextEdit" }),
        )
        .await,
    );
    assert_eq!(launched["data"]["ok"], true);
    assert_eq!(launched["data"]["app"]["id"], "com.apple.TextEdit");

    let key_res = parse_tool_payload(
        &call_tool(
            &w,
            "computer_key",
            json!({
                "app_id": "com.apple.Safari",
                "window_id": 42,
                "key": "l",
                "modifiers": ["cmd"]
            }),
        )
        .await,
    );
    assert_eq!(key_res["data"]["ok"], true);

    let type_res = parse_tool_payload(
        &call_tool(
            &w,
            "computer_type",
            json!({
                "app_id": "com.apple.Safari",
                "window_id": 42,
                "text": "secret-typed-input"
            }),
        )
        .await,
    );
    assert_eq!(type_res["data"]["ok"], true);

    let paste_res = parse_tool_payload(
        &call_tool(
            &w,
            "computer_paste",
            json!({
                "app_id": "com.apple.Safari",
                "window_id": 42,
                "text": "secret-pasted-input"
            }),
        )
        .await,
    );
    assert_eq!(paste_res["data"]["status"], "consumed");

    let recorded = w.driver.recorded_actions();
    assert!(matches!(
        &recorded[0],
        RecordedAction::LaunchApp { app_ref } if app_ref == "com.apple.TextEdit"
    ));
    assert!(matches!(
        &recorded[1],
        RecordedAction::Key {
            window_id: 42,
            action: KeyAction::Press { key, modifiers }
        } if key == "l" && modifiers == &[KeyModifier::Meta]
    ));
    assert!(matches!(
        &recorded[2],
        RecordedAction::Key {
            window_id: 42,
            action: KeyAction::TypeText { text }
        } if text == "secret-typed-input"
    ));
    assert!(matches!(
        &recorded[3],
        RecordedAction::Paste { window_id: 42, text, .. } if text == "secret-pasted-input"
    ));

    let audit = w.store.list_audit(Some(&w.thread_id), 50).unwrap();
    let serialized = serde_json::to_string(&audit).unwrap();
    assert!(!serialized.contains("secret-typed-input"));
    assert!(!serialized.contains("secret-pasted-input"));
}

#[test]
fn browser_screenshot_and_jpeg_observe_format_as_real_mcp_image_blocks() {
    let browser_res = format_tool_result(
        "computer_browser_screenshot",
        ComputerResult {
            ok: true,
            target: "https://example.com".into(),
            data: json!({ "format": "png", "data": "iVBORw0KGgo=" }),
        },
    );
    let blocks = browser_res["content"].as_array().unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0]["type"], "text");
    assert!(!blocks[0]["text"].as_str().unwrap().contains("iVBORw0KGgo="));
    assert_eq!(blocks[1]["type"], "image");
    assert_eq!(blocks[1]["mimeType"], "image/png");
    assert_eq!(blocks[1]["data"], "iVBORw0KGgo=");

    let jpeg_res = format_tool_result(
        "computer_observe_window",
        ComputerResult {
            ok: true,
            target: "42".into(),
            data: json!({
                "screenshot": {
                    "png_base64": "/9j/4AAQ",
                    "mime_type": "image/jpeg",
                    "width": 1280,
                    "height": 800,
                    "scale_factor": 0.8
                }
            }),
        },
    );
    let jblocks = jpeg_res["content"].as_array().unwrap();
    assert_eq!(jblocks.len(), 2);
    assert!(!jblocks[0]["text"].as_str().unwrap().contains("/9j/4AAQ"));
    assert_eq!(jblocks[1]["type"], "image");
    assert_eq!(jblocks[1]["mimeType"], "image/jpeg");
    assert_eq!(jblocks[1]["data"], "/9j/4AAQ");
}

#[tokio::test]
async fn computer_find_and_semantic_target_dispatch_for_pointer_and_ax_action() {
    let w = world();
    set_mode(&w, ComputerMode::GuideOnly);

    // Guide-only allows read-only `computer_find`, including active-window fallback when app/window omitted.
    let found = parse_tool_payload(
        &call_tool(
            &w,
            "computer_find",
            json!({ "target": r#"@"Submit button""# }),
        )
        .await,
    );
    assert_eq!(found["data"]["found"], true);
    assert_eq!(found["data"]["window_id"], 42);
    assert_eq!(found["data"]["element_id"], "btn-submit");
    assert_eq!(found["data"]["center_x"], 160.0);
    assert_eq!(found["data"]["center_y"], 220.0);
    assert_eq!(found["data"]["source"], "ax_tree");

    let missing = parse_tool_payload(
        &call_tool(
            &w,
            "computer_find",
            json!({ "app_id": "com.apple.Safari", "window_id": 42, "target": "Nonexistent tab" }),
        )
        .await,
    );
    assert_eq!(missing["data"]["found"], false);
    assert!(missing["data"]["match"].is_null());

    // Switch to Controlled mode + grant Safari consent, then dispatch pointer & ax_action by semantic `target`.
    set_mode(&w, ComputerMode::Controlled);
    w.store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: "com.apple.Safari".into(),
            display_name: "Safari".into(),
            bundle_or_aumid: "com.apple.Safari".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AlwaysAllow,
        })
        .unwrap();

    let ptr = parse_tool_payload(
        &call_tool(
            &w,
            "computer_pointer",
            json!({
                "app_id": "com.apple.Safari",
                "window_id": 42,
                "kind": "click",
                "target": "Submit button"
            }),
        )
        .await,
    );
    assert_eq!(ptr["data"]["ok"], true);
    assert_eq!(ptr["data"]["resolved"]["element_id"], "btn-submit");
    assert_eq!(ptr["data"]["resolved"]["center_x"], 160.0);
    assert_eq!(ptr["data"]["resolved"]["center_y"], 220.0);

    let ax = parse_tool_payload(
        &call_tool(
            &w,
            "computer_ax_action",
            json!({
                "app_id": "com.apple.Safari",
                "window_id": 42,
                "action": "press",
                "target": "Submit button"
            }),
        )
        .await,
    );
    assert_eq!(ax["data"]["ok"], true);
    assert_eq!(ax["data"]["element_id"], "btn-submit");
    assert_eq!(ax["data"]["resolved"]["source"], "ax_tree");

    let recorded = w.driver.recorded_actions();
    assert_eq!(recorded.len(), 2, "{recorded:?}");
    assert!(matches!(
        &recorded[0],
        RecordedAction::Pointer {
            window_id: 42,
            action: PointerAction::Click {
                x,
                y,
                button: PointerButton::Left,
                click_count: 1,
            }
        } if (*x - 160.0).abs() < f64::EPSILON && (*y - 220.0).abs() < f64::EPSILON
    ));
    assert!(matches!(
        &recorded[1],
        RecordedAction::Ax {
            window_id: 42,
            element_id,
            action: AxAction::Press,
            ..
        } if element_id == "btn-submit"
    ));

    // Partial coordinates or invalid pointer kind with `target` are rejected cleanly before grounding.
    let partial_xy = call_tool(
        &w,
        "computer_pointer",
        json!({
            "app_id": "com.apple.Safari",
            "window_id": 42,
            "kind": "click",
            "x": 100.0,
            "target": "Submit button"
        }),
    )
    .await;
    assert_eq!(partial_xy["result"]["isError"], true, "{partial_xy}");

    let bad_kind = call_tool(
        &w,
        "computer_pointer",
        json!({
            "app_id": "com.apple.Safari",
            "window_id": 42,
            "kind": "warp",
            "target": "Submit button"
        }),
    )
    .await;
    assert_eq!(bad_kind["result"]["isError"], true, "{bad_kind}");

    // Windowless `computer_find` is blocked by Layer 3 when foreground app is protected.
    {
        let handle = w.driver.state_handle();
        let mut st = handle.lock().unwrap();
        for app in &mut st.apps {
            app.is_active = false;
        }
        st.apps.push(orbyn_computer::NativeApp {
            id: "com.1password.1password".into(),
            name: "1Password".into(),
            pid: 9999,
            bundle_id: Some("com.1password.1password".into()),
            icon_png: None,
            is_active: true,
        });
        st.windows.push(orbyn_computer::NativeWindow {
            id: 99,
            app_id: "com.1password.1password".into(),
            pid: 9999,
            title: "1Password".into(),
            bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
            is_focused: true,
            is_minimized: false,
        });
    }
    let blocked_find = call_tool(&w, "computer_find", json!({ "target": "Unlock button" })).await;
    assert_eq!(blocked_find["result"]["isError"], true, "{blocked_find}");
}

#[test]
fn read_only_computer_tools_declare_mcp_read_only_hint_annotation() {
    let cfg = ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::Controlled,
        ..Default::default()
    };
    let specs = computer_tool_specs(&cfg);
    let find_spec = |name: &str| {
        specs
            .iter()
            .find(|s| s["name"] == name)
            .unwrap_or_else(|| panic!("missing spec {name}"))
    };
    for ro in [
        "computer_list_apps",
        "computer_list_windows",
        "computer_list_displays",
        "computer_observe_window",
        "computer_screenshot",
        "computer_find",
        "computer_wait",
        "computer_annotate",
        "computer_draw",
        "computer_clear_overlay",
        "computer_stop",
    ] {
        assert_eq!(
            find_spec(ro)["annotations"]["readOnlyHint"],
            json!(true),
            "{ro} must advertise readOnlyHint: true"
        );
    }
    assert_eq!(
        find_spec("computer_stop")["annotations"]["idempotentHint"],
        json!(true)
    );
    assert_eq!(
        find_spec("computer_stop")["annotations"]["destructiveHint"],
        json!(false)
    );
    for mutating in [
        "computer_ax_action",
        "computer_pointer",
        "computer_launch",
        "computer_key",
        "computer_type",
        "computer_paste",
        "computer_desktop",
    ] {
        assert!(
            find_spec(mutating)["annotations"]["readOnlyHint"] != json!(true),
            "{mutating} must not advertise readOnlyHint: true"
        );
    }
}
