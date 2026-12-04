use super::*;

#[tokio::test]
async fn a_device_action_answers_tool_missing_when_that_platforms_tools_are_gone() {
    let w = DeviceWorld::new(Fake::android_less_devices).await;
    let (text, error) = w
        .call_text(
            "orbyn_device_power_off",
            json!({ "device_id": "android:Pixel_8" }),
        )
        .await;
    assert!(error, "{text}");
    assert_eq!(
        text,
        "Android tools were not found. Install Android platform-tools and the emulator."
    );
    // The row is written before the service answers its fixed copy.
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.power_off");
    assert_eq!(row.target, "android:Pixel_8");
}

#[tokio::test]
async fn a_path_like_device_id_never_reaches_a_device_action_row() {
    let w = DeviceWorld::new(Fake::devices).await;
    let (text, error) = w
        .call_text(
            "orbyn_device_power_off",
            json!({ "device_id": "/Users/alice/private.png" }),
        )
        .await;
    assert!(error, "{text}");
    assert_eq!(text, crate::devices::DEVICE_NOT_FOUND_MESSAGE);
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.power_off");
    assert_eq!(row.target, "-");
    assert_eq!(row.detail, json!({}));
    let serialized = serde_json::to_string(row).unwrap();
    assert!(!serialized.contains('/'), "{serialized}");
    assert!(!serialized.contains("alice"), "{serialized}");
    assert!(!serialized.contains("private"), "{serialized}");
}

#[tokio::test]
async fn the_device_action_row_is_written_before_the_device_answers() {
    let w = DeviceWorld::new(Fake::devices).await;
    // The fake logs the button command and then holds its answer, so the row has to be
    // there while the call is still running.
    w.fake.hold_actions();
    let core = w.core.clone();
    let binding = w.binding.clone();
    let args = json!({ "device_id": "android:Pixel_8", "value": "home" });
    let call = tokio::spawn(async move {
        core.call_orbyn_tool(&binding, "orbyn_device_button", &args)
            .await
    });
    w.fake.wait_for_call("adb", "keyevent").await;
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.button");
    assert_eq!(row.target, "android:Pixel_8");
    assert_eq!(row.detail, json!({}));
    w.fake.release_actions();
    let answer = call.await.unwrap().unwrap();
    assert_eq!(answer["ok"], true);
    // One row for the one call, not a second one after the answer.
    let audit = w.audit();
    assert_eq!(
        audit
            .iter()
            .filter(|row| row.action == "device.tool.button")
            .count(),
        1
    );
}

#[tokio::test]
async fn the_power_off_tool_asks_a_person_to_power_off_that_device() {
    let w = DeviceWorld::new(Fake::devices)
        .await
        .in_mode(PermissionMode::Supervised);
    let core = w.core.clone();
    let binding = w.binding.clone();
    let call = tokio::spawn(async move {
        core.call_orbyn_tool(
            &binding,
            "orbyn_device_power_off",
            &json!({ "device_id": "android:Pixel_8" }),
        )
        .await
    });
    let pending = wait_for_pending_approval(&w).await;
    assert_eq!(pending.len(), 1, "{pending:?}");
    let ask = &pending[0];
    assert_eq!(ask.kind, ActionKind::Tool);
    // The confirmation names the one device the call is allowed to touch.
    assert_eq!(ask.summary, "Power off device android:Pixel_8");
    assert_eq!(ask.detail, json!({ "device_id": "android:Pixel_8" }));
    // Nothing ran while the person decides.
    assert!(
        w.fake.calls().is_empty(),
        "the device was powered off before the answer"
    );
    w.core.gate.decide(&ask.id, true, false, "test").unwrap();
    let answer = call.await.unwrap().unwrap();
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["device"]["state"], "shutdown");
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.power_off");
    assert_eq!(row.target, "android:Pixel_8");
}

#[test]
fn a_crew_worker_cannot_use_the_device_tools() {
    for name in device_tools() {
        assert_eq!(
            crate::crew::worker_refusal(
                name,
                &json!({ "device_id": "android:Pixel_8" }),
                "own-thread"
            ),
            Some(format!("A crew worker cannot use {name}."))
        );
    }
}
