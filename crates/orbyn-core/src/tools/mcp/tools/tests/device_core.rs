use super::*;

#[test]
fn the_device_tools_are_listed_only_when_one_platform_has_its_tools() {
    let fake = Fake::new();
    assert_eq!(
        device_tool_names(&fake.devices()),
        [
            "orbyn_device_list",
            "orbyn_device_screenshot",
            "orbyn_device_fold",
            "orbyn_device_unfold",
            "orbyn_device_rotate",
            "orbyn_device_button",
            "orbyn_device_hinge",
            "orbyn_device_hinge_preset",
            "orbyn_device_power_off",
            "orbyn_device_open",
        ]
    );
    assert_eq!(
        device_tool_names(&fake.unavailable_devices()),
        Vec::<String>::new()
    );
    for name in device_tools() {
        assert!(has_effect(name), "{name}");
        assert!(is_tool(name), "{name}");
    }
}

#[tokio::test]
async fn the_device_tools_are_hidden_from_a_machine_without_platform_tools() {
    let w = DeviceWorld::new(Fake::unavailable_devices).await;
    let names = w.tool_names().await;
    assert!(!names.iter().any(|name| is_device_tool(name)), "{names:?}");
    // A hidden tool answers its own NotFound, as if the table never held it.
    for name in ["orbyn_device_list", "orbyn_device_power_off"] {
        let (text, error) = w.call_text(name, json!({})).await;
        assert!(error, "{name}: {text}");
        assert_eq!(text, format!("tool {name} not found"));
    }
    // A name the table never held is the transport's own error, not a tool's answer.
    let (text, error) = w.call_text("orbyn_no_such_tool", json!({})).await;
    assert!(error, "{text}");
    assert_eq!(text, "Unknown tool orbyn_no_such_tool.");
}

#[tokio::test]
async fn the_device_list_is_gated_once_and_audited_before_the_effect() {
    let w = DeviceWorld::new(Fake::devices).await;
    w.fake.set("orientation", 2);
    let (answer, error) = w.call_json("orbyn_device_list", json!({})).await;
    assert!(!error, "{answer}");
    // The service's own list: ids, names, platforms, states; no paths.
    assert_eq!(
        answer["devices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|device| device["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>(),
        [
            "android:Pixel_8",
            "android:Tablet",
            "ios:UDID-1",
            "ios:UDID-2"
        ]
    );
    assert_eq!(answer["devices"][0]["state"], "booted");
    assert_eq!(answer["devices"][1]["state"], "shutdown");
    assert_eq!(answer["devices"][0]["platform"], "android");
    assert!(answer["platforms"][0]["available"].as_bool().unwrap());

    let audit = w.audit();
    the_gate_allowed_once(&audit, "orbyn_device_list");
    let row = the_one(&audit, "device.tool.list");
    assert_eq!(row.actor, "engine:alpha");
    assert_eq!(row.target, "");
    assert_eq!(row.thread_id.as_deref(), Some(w.thread.as_str()));
    // Rule 6: written before the list is read, so it holds fixed values only.
    assert_eq!(row.detail, json!({}));
}

#[tokio::test]
async fn the_device_screenshot_is_gated_once_and_audited_before_the_effect() {
    let w = DeviceWorld::new(Fake::devices).await;
    w.fake.set("screenshot_bytes", 64);
    let (answer, error) = w
        .call_json(
            "orbyn_device_screenshot",
            json!({ "device_id": "android:Pixel_8" }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["device"]["id"], "android:Pixel_8");
    let image = base64::engine::general_purpose::STANDARD.encode(fake_png(64));
    assert_eq!(answer["image"], json!(image));
    // The effect ran: the fake tool took exactly one screenshot.
    let screenshots = w
        .fake
        .calls()
        .into_iter()
        .filter(|call| {
            call["args"]
                .as_array()
                .unwrap()
                .iter()
                .any(|arg| arg.as_str() == Some("screencap"))
        })
        .count();
    assert_eq!(screenshots, 1);

    let audit = w.audit();
    the_gate_allowed_once(&audit, "orbyn_device_screenshot");
    let row = the_one(&audit, "device.tool.screenshot");
    assert_eq!(row.actor, "engine:alpha");
    assert_eq!(row.target, "android:Pixel_8");
    // Rule 6: written before the shot, so it holds fixed values only.
    assert_eq!(row.detail, json!({}));
    let serialized = serde_json::to_string(row).unwrap();
    assert!(!serialized.contains(&image[..16]), "the row holds no bytes");
    assert!(!serialized.contains('/'), "the row holds no path");
}

#[tokio::test]
async fn a_denied_device_call_answers_the_denial_and_runs_nothing() {
    for (tool, args) in [
        ("orbyn_device_list", json!({})),
        (
            "orbyn_device_screenshot",
            json!({ "device_id": "android:Pixel_8" }),
        ),
        (
            "orbyn_device_fold",
            json!({ "device_id": "android:Pixel_Fold" }),
        ),
        (
            "orbyn_device_unfold",
            json!({ "device_id": "android:Pixel_Fold" }),
        ),
        (
            "orbyn_device_rotate",
            json!({ "device_id": "android:Pixel_8", "value": "portrait" }),
        ),
        (
            "orbyn_device_button",
            json!({ "device_id": "android:Pixel_8", "value": "home" }),
        ),
        (
            "orbyn_device_hinge",
            json!({ "device_id": "android:Pixel_Fold", "angle": 90 }),
        ),
        (
            "orbyn_device_hinge_preset",
            json!({ "device_id": "android:Pixel_Fold", "preset": "open" }),
        ),
        (
            "orbyn_device_power_off",
            json!({ "device_id": "android:Pixel_8" }),
        ),
        ("orbyn_device_open", json!({ "device_id": "ios:UDID-2" })),
    ] {
        let w = DeviceWorld::new(Fake::devices).await;
        w.core
            .store
            .add_rule(
                &CreatePolicyRule {
                    effect: PolicyEffect::Deny,
                    kind: ActionKind::Tool,
                    pattern: format!("={tool}"),
                    engine: None,
                    note: None,
                },
                "test",
            )
            .unwrap();
        let (text, error) = w.call_text(tool, args).await;
        assert!(error, "{tool}: {text}");
        assert_eq!(text, format!("Blocked by policy: Matched rule ={tool}"));
        // The gate refused before either tool ran, and no device tool row was written.
        assert!(w.fake.calls().is_empty(), "{tool} reached a platform tool");
        let audit = w.audit();
        let row = the_one(&audit, "action.deny");
        assert_eq!(row.target, tool);
        assert_eq!(row.detail["kind"], json!("tool"));
        assert!(
            audit
                .iter()
                .all(|row| !row.action.starts_with("device.tool.")),
            "{tool} was audited as done"
        );
    }
}

#[tokio::test]
async fn a_crew_worker_is_refused_the_device_tools_before_the_gate() {
    let w = DeviceWorld::new(Fake::devices).await;
    make_crew_worker(&w.core, &w.thread);
    for (tool, args) in [
        ("orbyn_device_list", json!({})),
        (
            "orbyn_device_screenshot",
            json!({ "device_id": "android:Pixel_8" }),
        ),
        (
            "orbyn_device_fold",
            json!({ "device_id": "android:Pixel_Fold" }),
        ),
        (
            "orbyn_device_unfold",
            json!({ "device_id": "android:Pixel_Fold" }),
        ),
        (
            "orbyn_device_rotate",
            json!({ "device_id": "android:Pixel_8", "value": "portrait" }),
        ),
        (
            "orbyn_device_button",
            json!({ "device_id": "android:Pixel_8", "value": "home" }),
        ),
        (
            "orbyn_device_hinge",
            json!({ "device_id": "android:Pixel_Fold", "angle": 90 }),
        ),
        (
            "orbyn_device_hinge_preset",
            json!({ "device_id": "android:Pixel_Fold", "preset": "open" }),
        ),
        (
            "orbyn_device_power_off",
            json!({ "device_id": "android:Pixel_8" }),
        ),
    ] {
        let (text, error) = w.call_text(tool, args).await;
        assert!(error, "{tool}: {text}");
        assert_eq!(text, format!("A crew worker cannot use {tool}."));
    }
    // Refused before the gate: no decision, no platform process, no device tool row.
    assert!(w.fake.calls().is_empty());
    let audit = w.audit();
    assert!(
        audit
            .iter()
            .all(|row| row.action != "action.allow" && row.action != "action.deny"),
        "{audit:?}"
    );
    assert!(
        audit
            .iter()
            .all(|row| !row.action.starts_with("device.tool."))
    );
}

#[tokio::test]
async fn an_unknown_device_id_is_the_services_device_not_found() {
    let w = DeviceWorld::new(Fake::devices).await;
    let (text, error) = w
        .call_text(
            "orbyn_device_screenshot",
            json!({ "device_id": "android:NoSuchDevice" }),
        )
        .await;
    assert!(error, "{text}");
    assert_eq!(text, crate::devices::DEVICE_NOT_FOUND_MESSAGE);
    // No screenshot was taken for a device the list never named.
    let screenshots = w
        .fake
        .calls()
        .iter()
        .filter(|call| {
            call["args"]
                .as_array()
                .unwrap()
                .iter()
                .any(|arg| arg.as_str() == Some("screencap"))
        })
        .count();
    assert_eq!(screenshots, 0);
    // The row exists even though the device call failed: it is written before that call.
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.screenshot");
    assert_eq!(row.target, "android:NoSuchDevice");
    assert_eq!(row.detail, json!({}));
}

#[tokio::test]
async fn a_screenshot_over_the_tools_image_cap_is_taken_and_says_its_size() {
    let w = DeviceWorld::new(Fake::devices).await;
    // 200 KiB of PNG: 273068 base64 characters, over the tool's 192 KiB image cap.
    w.fake.set("screenshot_bytes", 200 * 1024);
    let (answer, error) = w
        .call_json(
            "orbyn_device_screenshot",
            json!({ "device_id": "android:Pixel_8" }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["device"]["id"], "android:Pixel_8");
    assert!(answer.get("image").is_none(), "{answer}");
    assert_eq!(answer["image_base64_bytes"], json!(273_068));
    let note = answer["note"].as_str().unwrap();
    assert!(note.contains("over the tool's 192 KiB image cap"), "{note}");
    assert!(!note.contains('/'), "the note holds no path");
    // The row is written before the call, so it never carries the image's size either.
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.screenshot");
    assert_eq!(row.detail, json!({}));
    let serialized = serde_json::to_string(row).unwrap();
    assert!(!serialized.contains("273068"), "the row holds no size");
}

#[tokio::test]
async fn the_device_list_row_is_written_before_the_devices_are_read() {
    let w = DeviceWorld::new(Fake::devices).await;
    w.fake.set("list_delay_ms", 2000);
    let core = w.core.clone();
    let binding = w.binding.clone();
    let call = tokio::spawn(async move {
        core.call_orbyn_tool(&binding, "orbyn_device_list", &json!({}))
            .await
    });
    w.fake.wait_for_call("adb", "devices").await;
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.list");
    assert_eq!(row.target, "");
    assert_eq!(row.detail, json!({}));
    let answer = call.await.unwrap().unwrap();
    assert_eq!(answer["devices"].as_array().unwrap().len(), 4);
    // One row for the one call, not a second one after the answer.
    let audit = w.audit();
    assert_eq!(
        audit
            .iter()
            .filter(|row| row.action == "device.tool.list")
            .count(),
        1
    );
}

#[tokio::test]
async fn the_device_screenshot_row_is_written_before_the_device_answers() {
    let w = DeviceWorld::new(Fake::devices).await;
    // The fake logs the screenshot command and then holds its answer, so the row has to be
    // there while the call is still running.
    w.fake.hold_screenshots();
    let core = w.core.clone();
    let binding = w.binding.clone();
    let args = json!({ "device_id": "android:Pixel_8" });
    let call = tokio::spawn(async move {
        core.call_orbyn_tool(&binding, "orbyn_device_screenshot", &args)
            .await
    });
    w.fake.wait_for_call("adb", "screencap").await;
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.screenshot");
    assert_eq!(row.target, "android:Pixel_8");
    assert_eq!(row.detail, json!({}));
    w.fake.release_screenshots();
    let answer = call.await.unwrap().unwrap();
    assert_eq!(answer["ok"], true);
    // One row for the one call, not a second one after the answer.
    let audit = w.audit();
    assert_eq!(
        audit
            .iter()
            .filter(|row| row.action == "device.tool.screenshot")
            .count(),
        1
    );
}

/// The screenshot's success path through the transport on a normal debug test thread: the
/// reply is the JSON-RPC envelope the shell reads, with the image inside it. A device call
/// that grew past the thread's stack would abort this test instead of failing it (#1515).
#[tokio::test]
async fn the_device_screenshot_succeeds_through_the_mcp_transport() {
    let w = DeviceWorld::new(Fake::devices).await;
    let reply = w
        .rpc(
            "tools/call",
            json!({
                "name": "orbyn_device_screenshot",
                "arguments": { "device_id": "android:Pixel_8" },
            }),
        )
        .await;
    assert!(reply.get("error").is_none(), "{reply}");
    let content = &reply["result"]["content"][0];
    assert_eq!(content["type"], "text", "{reply}");
    assert!(reply["result"]["isError"] != json!(true), "{reply}");
    let answer: Value = serde_json::from_str(content["text"].as_str().unwrap()).unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["device"]["id"], "android:Pixel_8", "{answer}");
    assert!(
        answer["image"]
            .as_str()
            .is_some_and(|image| !image.is_empty()),
        "{answer}"
    );
    // One row for the one call, written before the device answered (rule 6).
    the_one(&w.audit(), "device.tool.screenshot");
}

/// The list tool takes the same transport path, so its counts arrive inside the envelope
/// too, and the deep future is not only the screenshot's (#1515).
#[tokio::test]
async fn the_device_list_succeeds_through_the_mcp_transport() {
    let w = DeviceWorld::new(Fake::devices).await;
    let reply = w
        .rpc(
            "tools/call",
            json!({ "name": "orbyn_device_list", "arguments": {} }),
        )
        .await;
    assert!(reply.get("error").is_none(), "{reply}");
    assert!(reply["result"]["isError"] != json!(true), "{reply}");
    let answer: Value =
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(answer["devices"].as_array().unwrap().len(), 4, "{answer}");
    assert_eq!(answer["platforms"].as_array().unwrap().len(), 2, "{answer}");
    the_one(&w.audit(), "device.tool.list");
}

#[tokio::test]
async fn a_path_like_device_id_never_reaches_the_audit_target() {
    for id in [
        "/Users/alice/private.png",
        "C:\\Users\\alice\\private.png",
        "android:Pi\ncel",
    ] {
        let w = DeviceWorld::new(Fake::devices).await;
        let (text, error) = w
            .call_text("orbyn_device_screenshot", json!({ "device_id": id }))
            .await;
        assert!(error, "{id}: {text}");
        assert_eq!(text, crate::devices::DEVICE_NOT_FOUND_MESSAGE, "{id}");
        // The row exists even though the call failed, because it is written before the call.
        let audit = w.audit();
        let row = the_one(&audit, "device.tool.screenshot");
        assert_eq!(row.target, "-", "{id}");
        assert_eq!(row.detail, json!({}));
        let serialized = serde_json::to_string(row).unwrap();
        assert!(!serialized.contains('/'), "{id}: {serialized}");
        assert!(!serialized.contains('\\'), "{id}: {serialized}");
        assert!(!serialized.contains("alice"), "{id}: {serialized}");
        assert!(!serialized.contains("private"), "{id}: {serialized}");
    }
}

#[tokio::test]
async fn an_invalid_device_action_is_refused_before_the_gate_asks() {
    let w = DeviceWorld::new(Fake::devices).await;
    for (tool, args, wanted) in [
        ("orbyn_device_fold", json!({}), "device_id is required."),
        (
            "orbyn_device_rotate",
            json!({ "device_id": "android:Pixel_8", "value": "sideways" }),
            "value must be portrait, landscape_left, portrait_upside_down or landscape_right.",
        ),
        (
            "orbyn_device_button",
            json!({ "device_id": "android:Pixel_8", "value": "power" }),
            "value must be home, back or recents.",
        ),
        (
            "orbyn_device_hinge",
            json!({ "device_id": "android:Pixel_Fold" }),
            "angle is required.",
        ),
        (
            "orbyn_device_hinge",
            json!({ "device_id": "android:Pixel_Fold", "angle": 0 }),
            "angle must be a whole number from 1 to 179.",
        ),
        (
            "orbyn_device_hinge",
            json!({ "device_id": "android:Pixel_Fold", "angle": 180 }),
            "angle must be a whole number from 1 to 179.",
        ),
        (
            "orbyn_device_hinge",
            json!({ "device_id": "android:Pixel_Fold", "angle": -1 }),
            "angle must be a whole number from 1 to 179.",
        ),
        (
            "orbyn_device_hinge",
            json!({ "device_id": "android:Pixel_Fold", "angle": 90.5 }),
            "angle must be a whole number from 1 to 179.",
        ),
        (
            "orbyn_device_hinge_preset",
            json!({ "device_id": "android:Pixel_Fold", "preset": "tent" }),
            "preset must be closed, half_open or open.",
        ),
        (
            "orbyn_device_power_off",
            json!({ "device_id": "  " }),
            "device_id is required.",
        ),
    ] {
        let (text, error) = w.call_text(tool, args).await;
        assert!(error, "{tool}: {text}");
        assert_eq!(text, wanted, "{tool}");
    }
    // Refused before the gate and before any platform tool: no decision, no effect.
    assert!(
        w.fake.calls().is_empty(),
        "an invalid action reached a tool"
    );
    let audit = w.audit();
    assert!(
        audit
            .iter()
            .all(|row| row.action != "action.allow" && row.action != "action.deny"),
        "{audit:?}"
    );
    assert!(
        audit
            .iter()
            .all(|row| !row.action.starts_with("device.tool.")),
        "{audit:?}"
    );
}
