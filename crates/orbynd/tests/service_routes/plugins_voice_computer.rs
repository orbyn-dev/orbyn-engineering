//! End-to-end HTTP contracts for `/api/plugins`, `/api/computer/*`, and `/api/voice/*`.

use crate::support;

use reqwest::Method;
use serde_json::{Value, json};
#[cfg(unix)]
use support::setup;
use support::{Options, Service, TempDir};

async fn send_json(service: &Service, method: Method, path: &str, body: Value) -> (u16, Value) {
    let mut request = service
        .client
        .request(method, format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&body);
    if let Some(key) = &service.person_key {
        request = request.header("x-orbyn-person", key);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

#[tokio::test]
async fn plugins_overview_and_toggle_preserve_voice_decoupling() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());

    let overview = service.json("/api/plugins").await;
    let plugins = overview["plugins"].as_array().unwrap();

    let voice_plugin = plugins
        .iter()
        .find(|p| p["id"] == "streaming_voice")
        .expect("streaming_voice in catalog");
    assert_eq!(voice_plugin["enabled"], false);
    assert_eq!(voice_plugin["group"], "builtin");
    assert_eq!(voice_plugin["beta"], false);

    let cu_plugin = plugins
        .iter()
        .find(|p| p["id"] == "computer_use")
        .expect("computer_use in catalog");
    assert_eq!(cu_plugin["enabled"], false);
    assert_eq!(cu_plugin["group"], "beta");
    assert_eq!(cu_plugin["beta"], true);

    for id in [
        "snap_shot",
        "browser",
        "sem",
        "code_mode",
        "devices",
        "labs",
    ] {
        let plugin = plugins
            .iter()
            .find(|p| p["id"] == id)
            .unwrap_or_else(|| panic!("missing plugin {id}"));
        assert_eq!(plugin["settings_route"], format!("#/plugins/{id}"));
        assert!(plugin.get("kernel_plugin_id").is_none());
        assert!(plugin.get("client_view").is_none());
        assert!(plugin.get("availability").is_none());
    }
    assert_eq!(overview["computer_use"]["enabled"], false);
    assert_eq!(overview["computer_use"]["mode"], "off");
    assert_eq!(overview["voice"]["enabled"], false);

    let initial_voice = service.json("/api/voice/config").await;

    // Toggle computer_use ON -> GuideOnly, leaving streaming_voice & voice config untouched.
    let (status, enabled_cu) = send_json(
        &service,
        Method::PUT,
        "/api/plugins/computer_use",
        json!({ "enabled": true }),
    )
    .await;
    assert_eq!(status, 200, "{enabled_cu}");
    assert_eq!(enabled_cu["enabled"], true);
    assert_eq!(
        service.json("/api/computer/config").await,
        json!({
            "enabled": true,
            "mode": "guide_only",
            "pointer_pause": true,
            "double_esc_abort": true,
        })
    );
    assert_eq!(service.json("/api/voice/config").await, initial_voice);

    // Toggle computer_use OFF -> Off, still leaving streaming_voice & voice config untouched.
    let (status, disabled_cu) = send_json(
        &service,
        Method::PUT,
        "/api/plugins/computer_use",
        json!({ "enabled": false }),
    )
    .await;
    assert_eq!(status, 200, "{disabled_cu}");
    assert_eq!(disabled_cu["enabled"], false);
    assert_eq!(service.json("/api/computer/config").await["mode"], "off");
    assert_eq!(service.json("/api/voice/config").await, initial_voice);

    let after = service.json("/api/plugins").await;
    let voice_after = after["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "streaming_voice")
        .unwrap();
    assert_eq!(voice_after["enabled"], false);

    service.stop().await;
}

#[tokio::test]
async fn computer_config_permissions_grants_and_voice_endpoints_round_trip() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());

    // Computer config
    let (status, cu_cfg) = send_json(
        &service,
        Method::PUT,
        "/api/computer/config",
        json!({
            "enabled": true,
            "mode": "controlled",
            "pointer_pause": false,
            "double_esc_abort": true,
        }),
    )
    .await;
    assert_eq!(status, 200, "{cu_cfg}");
    assert_eq!(cu_cfg["mode"], "controlled");
    assert_eq!(cu_cfg["pointer_pause"], false);
    assert_eq!(service.json("/api/computer/config").await, cu_cfg);

    // macOS reports the current grants. Windows provides both desktop capabilities,
    // and unsupported platforms and unavailable helpers fail closed.
    let perms: orbyn_contracts::SystemPermissionStatus =
        serde_json::from_value(service.json("/api/computer/permissions").await).unwrap();
    assert_eq!(perms.platform, std::env::consts::OS);
    if !cfg!(target_os = "macos") {
        assert_eq!(perms.helper_running, None);
        assert_eq!(perms.accessibility, cfg!(windows));
        assert_eq!(perms.screen_recording, cfg!(windows));
    } else if perms.helper_running == Some(false) {
        assert!(!perms.accessibility && !perms.screen_recording);
    }
    if perms.helper_running != Some(true) {
        assert!(!perms.microphone);
    }

    // Grants CRUD
    assert_eq!(service.json("/api/computer/grants").await, json!([]));
    let (status, grant) = send_json(
        &service,
        Method::PUT,
        "/api/computer/grants",
        json!({
            "app_id": "com.apple.Safari",
            "bundle_or_aumid": "com.apple.Safari",
            "display_name": "Safari",
            "decision": "always_allow",
        }),
    )
    .await;
    assert_eq!(status, 200, "{grant}");
    assert_eq!(grant["app_id"], "com.apple.Safari");
    assert_eq!(grant["decision"], "always_allow");

    let grants = service.json("/api/computer/grants").await;
    assert_eq!(grants.as_array().unwrap().len(), 1);

    let deleted = service
        .client
        .delete(format!(
            "{}/api/computer/grants/com.apple.Safari",
            service.url
        ))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);
    assert_eq!(
        deleted.json::<Value>().await.unwrap(),
        json!({ "deleted": true })
    );
    assert_eq!(service.json("/api/computer/grants").await, json!([]));

    // Voice config & status
    let default_voice = service.json("/api/voice/config").await;
    assert_eq!(default_voice["enabled"], false);
    assert_eq!(default_voice["engine"], "builtin_sherpa");

    let (status, voice_cfg) = send_json(
        &service,
        Method::PUT,
        "/api/voice/config",
        json!({
            "enabled": false,
            "engine": "os_native",
            "hotkey": "Control+Space",
            "floating_pill": false,
            "tts_replies": true,
            "include_active_window_default": true,
        }),
    )
    .await;
    assert_eq!(status, 200, "{voice_cfg}");
    assert_eq!(voice_cfg["enabled"], false);
    assert_eq!(voice_cfg["engine"], "os_native");
    assert_eq!(voice_cfg["hotkey"], "Control+Space");
    assert_eq!(service.json("/api/voice/config").await, voice_cfg);

    let voice_status = service.json("/api/voice/status").await;
    assert_eq!(voice_status["engine"], "os_native");
    assert!(voice_status["ready"].is_boolean());

    service.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn computer_history_redacts_secrets_from_desktop_type_action() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new();
    let sidecar = dir.path().join("agent-desktop");
    std::fs::write(
        &sidecar,
        "#!/bin/sh\necho '{\"version\":\"2.5\",\"ok\":true,\"command\":\"type\",\"data\":{\"typed\":true}}'\n",
    )
    .unwrap();
    std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o755)).unwrap();

    let (service, thread) = setup(
        &dir,
        Options {
            env: vec![(
                "ORBYN_AGENT_DESKTOP".into(),
                sidecar.to_string_lossy().into_owned(),
            )],
            ..Options::default()
        },
        "codex",
    )
    .await;

    let (status, _) = send_json(
        &service,
        Method::PUT,
        "/api/computer/config",
        json!({
            "enabled": true,
            "mode": "controlled",
            "pointer_pause": true,
            "double_esc_abort": true,
        }),
    )
    .await;
    assert_eq!(status, 200);

    let (status, _) = send_json(
        &service,
        Method::PUT,
        "/api/computer/grants",
        json!({
            "app_id": "com.apple.Safari",
            "bundle_or_aumid": "com.apple.Safari",
            "display_name": "Safari",
            "decision": "always_allow",
        }),
    )
    .await;
    assert_eq!(status, 200);

    let (status, _) = service
        .send(
            "/api/policy/rules",
            json!({
                "effect": "allow",
                "kind": "computer",
                "pattern": "type *",
                "engine": null,
                "note": null,
            }),
        )
        .await;
    assert_eq!(status, 201);

    let secret = ["Sup", "erSecretPass99"].join("");
    let (blocked_status, _) = service
        .send(
            &format!("/api/threads/{thread}/computer"),
            json!({
                "action": "desktop.type",
                "target": format!("password={secret}"),
                "args": { "app_id": "com.apple.Safari", "argv": [secret] },
            }),
        )
        .await;
    assert_eq!(blocked_status, 403);

    let (status, result) = service
        .send(
            &format!("/api/threads/{thread}/computer"),
            json!({
                "action": "desktop.type",
                "target": "@s1:e2",
                "args": { "app_id": "com.apple.Safari", "argv": [secret] },
            }),
        )
        .await;
    assert_eq!(status, 200, "{result}");

    let history = service
        .json(&format!(
            "/api/computer/history?thread_id={thread}&limit=20"
        ))
        .await;
    let rows = history.as_array().unwrap();
    let row = rows
        .iter()
        .find(|entry| entry["action"] == "desktop.type" && entry["target"] == "type [REDACTED]")
        .unwrap_or_else(|| panic!("expected redacted desktop.type row in {history}"));
    assert_eq!(row["app_id"], "com.apple.Safari");
    assert_eq!(row["decision"], "always_allow");
    assert_eq!(row["thread_id"], thread);
    let history_json = serde_json::to_string(&history).unwrap();
    assert!(
        !history_json.contains(&secret),
        "secret leaked in history: {history_json}"
    );

    service.stop().await;
}

#[tokio::test]
async fn voice_runtime_start_stop_stream_and_person_key_enforcement() {
    use futures_util::StreamExt;
    use std::time::Duration;

    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--parent-stdin".into()],
            env: vec![("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into())],
        },
    );
    let key = service.person_key.clone().expect("person key enabled");

    // 1. Voice mutations reject missing person key with 403.
    for path in ["/api/voice/start", "/api/voice/stop", "/api/voice/refine"] {
        let resp = service
            .client
            .post(format!("{}{path}", service.url))
            .bearer_auth(&service.token)
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status().as_u16(),
            403,
            "{path} must require person key"
        );
    }

    // 2. GET /api/voice/stream (local) emits an initial `status` SSE event.
    let sse_resp = service
        .client
        .get(format!("{}/api/voice/stream", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status().as_u16(), 200);
    let content_type = sse_resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_type.contains("text/event-stream"),
        "unexpected content-type: {content_type}"
    );
    let mut chunks = sse_resp.bytes_stream();
    let first_chunk = tokio::time::timeout(Duration::from_secs(3), chunks.next())
        .await
        .expect("initial SSE status frame timed out")
        .expect("SSE stream ended prematurely")
        .expect("SSE chunk bytes");
    let frame_text = String::from_utf8_lossy(&first_chunk);
    assert!(
        frame_text.contains("event: status"),
        "expected status event in SSE frame, got: {frame_text}"
    );
    assert!(
        frame_text.contains("\"engine\":\"builtin_sherpa\""),
        "expected voice status JSON in SSE frame, got: {frame_text}"
    );

    let (enable_status, _) = send_json(
        &service,
        Method::PUT,
        "/api/voice/config",
        json!({
            "enabled": true,
            "engine": "builtin_sherpa",
            "hotkey": "Option+Space",
            "floating_pill": true,
            "tts_replies": false,
            "include_active_window_default": false,
        }),
    )
    .await;
    assert_eq!(enable_status, 200);

    // 3. POST /api/voice/start with person key refuses unavailable production engines before capture.
    let start_resp = service
        .client
        .post(format!("{}/api/voice/start", service.url))
        .bearer_auth(&service.token)
        .header("x-orbyn-person", &key)
        .send()
        .await
        .unwrap();
    assert_eq!(start_resp.status().as_u16(), 400);
    let status = service.json("/api/voice/status").await;
    assert_eq!(status["ready"], false);
    assert_eq!(status["listening"], false);
    assert!(status["error"].as_str().unwrap().contains("unavailable"));

    // 4. Stopping an unavailable session is harmless.
    let stop_resp = service
        .client
        .post(format!("{}/api/voice/stop", service.url))
        .bearer_auth(&service.token)
        .header("x-orbyn-person", &key)
        .send()
        .await
        .unwrap();
    assert_eq!(stop_resp.status().as_u16(), 200);
    let stopped: Value = stop_resp.json().await.unwrap();
    assert!(stopped["stopped"].is_boolean());

    // 5. Disabling voice config causes POST /api/voice/start to return 400.
    let (cfg_status, _) = send_json(
        &service,
        Method::PUT,
        "/api/voice/config",
        json!({
            "enabled": false,
            "engine": "builtin_sherpa",
            "hotkey": "Option+Space",
            "floating_pill": true,
            "tts_replies": false,
            "include_active_window_default": false,
        }),
    )
    .await;
    assert_eq!(cfg_status, 200);

    let (disabled_status, _) = send_json(
        &service,
        Method::POST,
        "/api/voice/start",
        json!({ "locale": "en-US" }),
    )
    .await;
    assert_eq!(disabled_status, 400);

    service.stop().await;
}
