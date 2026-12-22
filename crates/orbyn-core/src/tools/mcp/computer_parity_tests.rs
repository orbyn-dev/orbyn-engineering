use orbyn_computer::{
    KeyAction, KeyModifier, NativeDisplay, RecordedAction, Rect, WindowScreenshot,
};
use orbyn_contracts::{
    AppConsentDecision, ComputerMode, ComputerUseConfig, UpsertAppConsentGrantRequest,
};
use serde_json::json;

use super::super::computer::{computer_action_for_config, computer_tool_specs};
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
