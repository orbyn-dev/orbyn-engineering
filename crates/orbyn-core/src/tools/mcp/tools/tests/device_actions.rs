use super::*;

#[tokio::test]
async fn the_fold_and_unfold_tools_send_the_emulator_commands_and_answer_the_read_back() {
    for (tool, action, posture) in [
        ("orbyn_device_fold", "fold", "closed"),
        ("orbyn_device_unfold", "unfold", "opened"),
    ] {
        let w = DeviceWorld::new(Fake::devices).await;
        w.fake.set("android_mode", "foldable");
        let (answer, error) = w
            .call_json(tool, json!({ "device_id": "android:Pixel_Fold" }))
            .await;
        assert!(!error, "{tool}: {answer}");
        assert_eq!(answer["ok"], true, "{tool}");
        assert_eq!(answer["device"]["id"], "android:Pixel_Fold", "{tool}");
        assert_eq!(answer["device"]["fold"]["posture"], posture, "{tool}");
        assert!(
            device_calls(&w, "adb")
                .iter()
                .any(|argv| argv_ends_with(argv, &["emu", action])),
            "{tool}: {:?}",
            device_calls(&w, "adb")
        );
        let audit = w.audit();
        the_gate_allowed_once(&audit, tool);
        let row = the_one(&audit, &format!("device.tool.{action}"));
        assert_eq!(row.actor, "engine:alpha", "{tool}");
        assert_eq!(row.target, "android:Pixel_Fold", "{tool}");
        assert_eq!(row.detail, json!({}), "{tool}");
    }
}

#[tokio::test]
async fn the_rotate_tool_sends_the_orientation_the_caller_chose() {
    for (value, rotation) in [
        ("portrait", "0"),
        ("landscape_left", "1"),
        ("portrait_upside_down", "2"),
        ("landscape_right", "3"),
    ] {
        let w = DeviceWorld::new(Fake::devices).await;
        let (answer, error) = w
            .call_json(
                "orbyn_device_rotate",
                json!({ "device_id": "android:Pixel_8", "value": value }),
            )
            .await;
        assert!(!error, "{value}: {answer}");
        assert_eq!(answer["ok"], true, "{value}");
        assert_eq!(answer["device"]["id"], "android:Pixel_8", "{value}");
        // The service reads the display back rather than trusting the request.
        assert_eq!(answer["device"]["orientation"], value, "{value}");
        let calls = device_calls(&w, "adb");
        assert!(
            calls.iter().any(|argv| argv_ends_with(
                argv,
                &[
                    "shell",
                    "settings",
                    "put",
                    "system",
                    "accelerometer_rotation",
                    "0"
                ]
            )),
            "{value}: {calls:?}"
        );
        assert!(
            calls.iter().any(|argv| argv_ends_with(
                argv,
                &[
                    "shell",
                    "settings",
                    "put",
                    "system",
                    "user_rotation",
                    rotation
                ]
            )),
            "{value}: {calls:?}"
        );
        let audit = w.audit();
        the_gate_allowed_once(&audit, "orbyn_device_rotate");
        let row = the_one(&audit, "device.tool.rotate");
        assert_eq!(row.target, "android:Pixel_8");
        assert_eq!(row.detail, json!({}));
    }
}

#[tokio::test]
async fn the_button_tool_presses_the_named_button() {
    for (value, key) in [
        ("home", "KEYCODE_HOME"),
        ("back", "KEYCODE_BACK"),
        ("recents", "KEYCODE_APP_SWITCH"),
    ] {
        let w = DeviceWorld::new(Fake::devices).await;
        let (answer, error) = w
            .call_json(
                "orbyn_device_button",
                json!({ "device_id": "android:Pixel_8", "value": value }),
            )
            .await;
        assert!(!error, "{value}: {answer}");
        assert_eq!(answer["device"]["id"], "android:Pixel_8", "{value}");
        assert!(
            device_calls(&w, "adb")
                .iter()
                .any(|argv| argv_ends_with(argv, &["shell", "input", "keyevent", key])),
            "{value}: {:?}",
            device_calls(&w, "adb")
        );
        let audit = w.audit();
        the_gate_allowed_once(&audit, "orbyn_device_button");
        let row = the_one(&audit, "device.tool.button");
        assert_eq!(row.target, "android:Pixel_8");
        assert_eq!(row.detail, json!({}));
    }
}

// Keep each platform's real MCP dispatch on a normal test stack. Combining
// both scenarios in one debug future overflows the Windows test thread.
#[tokio::test]
async fn the_ios_button_tool_presses_home_through_simctl() {
    let w = DeviceWorld::new(Fake::devices).await;
    let (answer, error) = w
        .call_json(
            "orbyn_device_button",
            json!({ "device_id": "ios:UDID-1", "value": "home" }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["device"]["id"], "ios:UDID-1");
    assert!(
        device_calls(&w, "xcrun").iter().any(|argv| argv_ends_with(
            argv,
            &["simctl", "launch", "UDID-1", "com.apple.springboard"]
        )),
        "{:?}",
        device_calls(&w, "xcrun")
    );
    let audit = w.audit();
    the_gate_allowed_once(&audit, "orbyn_device_button");
    the_one(&audit, "device.tool.button");
}

#[tokio::test]
async fn the_hinge_tool_sends_the_angle_and_answers_the_read_back() {
    let w = DeviceWorld::new(Fake::devices).await;
    w.fake.set("android_mode", "foldable");
    let (answer, error) = w
        .call_json(
            "orbyn_device_hinge",
            json!({ "device_id": "android:Pixel_Fold", "angle": 90 }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["device"]["id"], "android:Pixel_Fold");
    assert_eq!(answer["device"]["fold"]["posture"], "half_opened");
    assert_eq!(answer["device"]["fold"]["hinge_angle"].as_f64(), Some(90.0));
    assert!(
        device_calls(&w, "adb")
            .iter()
            .any(|argv| argv_ends_with(argv, &["emu", "sensor", "set", "hinge-angle0", "90"])),
        "{:?}",
        device_calls(&w, "adb")
    );
    let audit = w.audit();
    the_gate_allowed_once(&audit, "orbyn_device_hinge");
    let row = the_one(&audit, "device.tool.hinge");
    assert_eq!(row.target, "android:Pixel_Fold");
    assert_eq!(row.detail, json!({}));
}

#[tokio::test]
async fn the_hinge_preset_tool_sends_the_services_own_pose() {
    for (preset, action, posture, angle) in [
        ("closed", &["emu", "fold"][..], "closed", 0.0),
        (
            "half_open",
            &["emu", "sensor", "set", "hinge-angle0", "130"],
            "half_opened",
            130.0,
        ),
        ("open", &["emu", "unfold"][..], "opened", 180.0),
    ] {
        let w = DeviceWorld::new(Fake::devices).await;
        w.fake.set("android_mode", "foldable");
        let (answer, error) = w
            .call_json(
                "orbyn_device_hinge_preset",
                json!({ "device_id": "android:Pixel_Fold", "preset": preset }),
            )
            .await;
        assert!(!error, "{preset}: {answer}");
        assert_eq!(answer["device"]["id"], "android:Pixel_Fold", "{preset}");
        assert_eq!(answer["device"]["fold"]["posture"], posture, "{preset}");
        assert_eq!(
            answer["device"]["fold"]["hinge_angle"].as_f64(),
            Some(angle),
            "{preset}"
        );
        assert!(
            device_calls(&w, "adb")
                .iter()
                .any(|argv| argv_ends_with(argv, action)),
            "{preset}: {:?}",
            device_calls(&w, "adb")
        );
        let audit = w.audit();
        the_gate_allowed_once(&audit, "orbyn_device_hinge_preset");
        let row = the_one(&audit, "device.tool.hinge_preset");
        assert_eq!(row.target, "android:Pixel_Fold");
        assert_eq!(row.detail, json!({}));
    }
}

#[tokio::test]
async fn the_power_off_tool_shuts_the_device_down_and_answers_the_read_back() {
    // Android: the emulator console's kill, then the list reads it back as shutdown.
    let w = DeviceWorld::new(Fake::devices).await;
    let (answer, error) = w
        .call_json(
            "orbyn_device_power_off",
            json!({ "device_id": "android:Pixel_8" }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["device"]["id"], "android:Pixel_8");
    assert_eq!(answer["device"]["state"], "shutdown");
    assert!(
        device_calls(&w, "adb")
            .iter()
            .any(|argv| argv_ends_with(argv, &["emu", "kill"])),
        "{:?}",
        device_calls(&w, "adb")
    );
    let audit = w.audit();
    the_gate_allowed_once(&audit, "orbyn_device_power_off");
    let row = the_one(&audit, "device.tool.power_off");
    assert_eq!(row.actor, "engine:alpha");
    assert_eq!(row.target, "android:Pixel_8");
    assert_eq!(row.detail, json!({}));
}

#[tokio::test]
async fn the_ios_power_off_tool_shuts_the_simulator_down_and_answers_the_read_back() {
    let w = DeviceWorld::new(Fake::devices).await;
    let (answer, error) = w
        .call_json(
            "orbyn_device_power_off",
            json!({ "device_id": "ios:UDID-1" }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["device"]["id"], "ios:UDID-1");
    assert_eq!(answer["device"]["state"], "shutdown");
    assert!(
        device_calls(&w, "xcrun")
            .iter()
            .any(|argv| argv_ends_with(argv, &["simctl", "shutdown", "UDID-1"])),
        "{:?}",
        device_calls(&w, "xcrun")
    );
    let audit = w.audit();
    the_gate_allowed_once(&audit, "orbyn_device_power_off");
    the_one(&audit, "device.tool.power_off");
}

#[tokio::test]
async fn the_device_action_tools_pass_the_services_refusals_through() {
    // A device that does not fold.
    let w = DeviceWorld::new(Fake::devices).await;
    let (text, error) = w
        .call_text(
            "orbyn_device_fold",
            json!({ "device_id": "android:Pixel_8" }),
        )
        .await;
    assert!(error, "{text}");
    assert_eq!(text, crate::devices::NOT_FOLDABLE_MESSAGE);
    assert!(
        !device_calls(&w, "adb")
            .iter()
            .any(|argv| argv_ends_with(argv, &["emu", "fold"])),
        "a fold reached the emulator"
    );
    // The row is written before the call, so the failed action still has its one row.
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.fold");
    assert_eq!(row.target, "android:Pixel_8");

    // A shutdown device lists no action: power off refuses it the same way.
    let w = DeviceWorld::new(Fake::devices).await;
    let (text, error) = w
        .call_text(
            "orbyn_device_button",
            json!({ "device_id": "android:Tablet", "value": "home" }),
        )
        .await;
    assert!(error, "{text}");
    assert_eq!(text, crate::devices::DEVICE_NOT_BOOTED_MESSAGE);

    let w = DeviceWorld::new(Fake::devices).await;
    let (text, error) = w
        .call_text(
            "orbyn_device_power_off",
            json!({ "device_id": "android:Tablet" }),
        )
        .await;
    assert!(error, "{text}");
    assert_eq!(text, crate::devices::DEVICE_NOT_BOOTED_MESSAGE);
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.power_off");
    assert_eq!(row.target, "android:Tablet");

    // iOS has no rotate, back or recents.
    for (tool, args) in [
        (
            "orbyn_device_rotate",
            json!({ "device_id": "ios:UDID-1", "value": "portrait" }),
        ),
        (
            "orbyn_device_button",
            json!({ "device_id": "ios:UDID-1", "value": "back" }),
        ),
        (
            "orbyn_device_button",
            json!({ "device_id": "ios:UDID-1", "value": "recents" }),
        ),
    ] {
        let w = DeviceWorld::new(Fake::devices).await;
        let (text, error) = w.call_text(tool, args).await;
        assert!(error, "{tool}: {text}");
        assert_eq!(text, crate::devices::ACTION_UNSUPPORTED_MESSAGE, "{tool}");
    }
}
