use super::*;

#[tokio::test]
async fn a_non_screenshot_action_answers_no_image() {
    let fake = Fake::new();
    let output = fake
        .devices()
        .act("android:Pixel_8", DeviceActionInput::PowerOff {})
        .await
        .unwrap();
    assert!(output.image.is_none());
}

#[tokio::test]
async fn an_unknown_type_is_refused_by_the_schema() {
    assert!(serde_json::from_str::<DeviceActionInput>(r#"{"type":"scroll"}"#).is_err());
}

#[tokio::test]
async fn an_extra_field_is_refused_by_the_schema() {
    assert!(serde_json::from_str::<DeviceActionInput>(r#"{"type":"screenshot","x":1}"#).is_err());
    assert!(serde_json::from_str::<DeviceActionInput>(r#"{"type":"frame","x":1}"#).is_err());
    assert!(
        serde_json::from_str::<DeviceActionInput>(r#"{"type":"tap","x":0.5,"y":0.5,"z":1}"#)
            .is_err()
    );
    assert!(
        serde_json::from_str::<DeviceActionInput>(r#"{"type":"type_text","text":"hello","z":1}"#)
            .is_err()
    );
}

#[tokio::test]
async fn hinge_angles_outside_one_to_179_are_invalid_action() {
    let fake = Fake::new();
    let devices = fake.devices();
    for angle in [0, 180, 1000, -1] {
        let error = devices
            .act("android:Pixel_Fold", DeviceActionInput::Hinge { angle })
            .await
            .unwrap_err();
        assert_eq!(error.code(), "invalid_action", "{angle}");
        assert_eq!(error.status(), 400);
        assert_eq!(error.public_message(), INVALID_ACTION_MESSAGE);
    }
    assert!(fake.calls().is_empty(), "a refused value starts no process");
}

#[tokio::test]
async fn injection_shaped_ids_are_refused_before_any_process_starts() {
    let fake = Fake::new();
    let devices = fake.devices();
    for id in [
        "a b",
        "--x",
        "../x",
        "android:../x",
        "android:--x",
        "ios:/tmp",
    ] {
        let error = devices
            .act(
                id,
                DeviceActionInput::Button {
                    value: DeviceButton::Home,
                },
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), "device_not_found", "{id}");
    }
    assert!(
        fake.calls().is_empty(),
        "no tool ran for an injection-shaped id"
    );
}

#[tokio::test]
async fn an_unlisted_id_is_device_not_found() {
    let fake = Fake::new();
    let error = fake
        .devices()
        .act(
            "android:Nope",
            DeviceActionInput::Button {
                value: DeviceButton::Home,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "device_not_found");
}

#[tokio::test]
async fn rotate_on_ios_is_action_unsupported() {
    let fake = Fake::new();
    let error = fake
        .devices()
        .act(
            "ios:UDID-1",
            DeviceActionInput::Rotate {
                value: DeviceOrientation::Portrait,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "action_unsupported");
    assert_eq!(error.status(), 422);
    assert_eq!(error.public_message(), ACTION_UNSUPPORTED_MESSAGE);
}

#[tokio::test]
async fn back_and_recents_on_ios_are_action_unsupported() {
    let fake = Fake::new();
    let devices = fake.devices();
    for value in [DeviceButton::Back, DeviceButton::Recents] {
        let error = devices
            .act("ios:UDID-1", DeviceActionInput::Button { value })
            .await
            .unwrap_err();
        assert_eq!(error.code(), "action_unsupported", "{value:?}");
    }
}

#[tokio::test]
async fn a_shutdown_device_is_not_booted() {
    let fake = Fake::new();
    fake.set("booted", 0);
    let error = fake
        .devices()
        .act(
            "android:Pixel_8",
            DeviceActionInput::Button {
                value: DeviceButton::Home,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "device_not_booted");
    assert_eq!(error.status(), 409);
    assert_eq!(error.public_message(), DEVICE_NOT_BOOTED_MESSAGE);
}

#[tokio::test]
async fn fold_actions_on_a_flat_device_are_not_foldable() {
    let fake = Fake::new();
    let devices = fake.devices();
    for action in [
        DeviceActionInput::Fold {},
        DeviceActionInput::Unfold {},
        DeviceActionInput::Hinge { angle: 90 },
        DeviceActionInput::HingePreset {
            preset: HingePreset::HalfOpen,
        },
    ] {
        let error = devices.act("android:Pixel_8", action).await.unwrap_err();
        assert_eq!(error.code(), "not_foldable");
        assert_eq!(error.status(), 422);
        assert_eq!(error.public_message(), NOT_FOLDABLE_MESSAGE);
    }
}

#[tokio::test]
async fn an_unnameable_avd_is_listed_once_by_serial() {
    let fake = Fake::new();
    fake.set("avd_name_fail", 1);
    let list = fake.devices().list().await;
    let android: Vec<_> = list
        .devices
        .iter()
        .filter(|device| device.platform == DevicePlatform::Android)
        .map(|device| device.id.as_str())
        .collect();
    assert_eq!(android, ["android:emulator-5554"]);
    let device = find(&list, "android:emulator-5554");
    assert_eq!(device.name, "emulator-5554");
    assert_eq!(device.state, DeviceState::Booted);
}

#[tokio::test]
async fn a_second_action_on_one_device_is_device_busy() {
    let fake = Fake::new();
    fake.hold_actions();
    let devices = Arc::new(fake.devices());
    let first = {
        let devices = devices.clone();
        tokio::spawn(async move {
            devices
                .act(
                    "android:Pixel_8",
                    DeviceActionInput::Button {
                        value: DeviceButton::Home,
                    },
                )
                .await
        })
    };
    fake.wait_for_action().await;
    let error = devices
        .act(
            "android:Pixel_8",
            DeviceActionInput::Button {
                value: DeviceButton::Back,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "device_busy");
    assert_eq!(error.status(), 409);
    assert_eq!(error.public_message(), DEVICE_BUSY_MESSAGE);
    fake.release_actions();
    first.await.unwrap().unwrap();
    devices
        .act(
            "android:Pixel_8",
            DeviceActionInput::Button {
                value: DeviceButton::Home,
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn busy_is_keyed_on_the_tool_id_not_the_wire_id() {
    let fake = Fake::new();
    fake.hold_actions();
    let devices = Arc::new(fake.devices());
    let first = {
        let devices = devices.clone();
        tokio::spawn(async move {
            devices
                .act(
                    "android:Pixel_8",
                    DeviceActionInput::Button {
                        value: DeviceButton::Home,
                    },
                )
                .await
        })
    };
    fake.wait_for_action().await;
    // A second list cannot read the AVD name, so the same running emulator now
    // has the serial as its wire id. One writer must still refuse it.
    fake.set("avd_name_fail", 1);
    let error = devices
        .act(
            "android:emulator-5554",
            DeviceActionInput::Button {
                value: DeviceButton::Back,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "device_busy");
    assert_eq!(error.status(), 409);
    assert_eq!(error.public_message(), DEVICE_BUSY_MESSAGE);
    // The first action reads back under the name it started with.
    fake.set("avd_name_fail", 0);
    fake.release_actions();
    first.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_timed_out_action_is_tool_timeout() {
    let fake = Fake::new();
    fake.set("action_timeout", 1);
    let error = fake
        .devices_with(
            fake.all_tools(),
            Timeouts {
                list: Duration::from_secs(10),
                action: Duration::from_secs(1),
                screenshot: Duration::from_secs(2),
            },
        )
        .act(
            "android:Pixel_8",
            DeviceActionInput::Button {
                value: DeviceButton::Home,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_timeout");
    assert_eq!(error.status(), 504);
    assert_eq!(error.public_message(), TOOL_TIMEOUT_MESSAGE);
    #[cfg(unix)]
    {
        let pid = orbyn_util::testing::sleeper_pid(&fake.dir.path().join("pid")).await;
        orbyn_util::testing::assert_process_reaped(pid, "the device action timeout").await;
    }
}

#[tokio::test]
async fn an_output_over_one_mib_is_tool_output_too_large() {
    let fake = Fake::new();
    fake.set("action_stdout_bytes", STDOUT_CAP + 1);
    let error = fake
        .devices()
        .act(
            "android:Pixel_8",
            DeviceActionInput::Button {
                value: DeviceButton::Home,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_output_too_large");
    assert_eq!(error.status(), 413);
    assert_eq!(error.public_message(), TOOL_OUTPUT_TOO_LARGE_MESSAGE);
}

#[tokio::test]
async fn a_screenshot_over_sixteen_mib_is_tool_output_too_large() {
    let fake = Fake::new();
    fake.set("screenshot_bytes", SCREENSHOT_CAP + 1);
    let error = fake
        .devices()
        .act("android:Pixel_8", DeviceActionInput::Screenshot {})
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_output_too_large");
}

#[tokio::test]
async fn an_ios_screenshot_file_over_sixteen_mib_is_tool_output_too_large() {
    let fake = Fake::new();
    fake.set("screenshot_bytes", SCREENSHOT_CAP + 1);
    let error = fake
        .devices()
        .act("ios:UDID-1", DeviceActionInput::Screenshot {})
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_output_too_large");
}

#[tokio::test]
async fn a_screenshot_that_is_not_a_png_is_tool_failed() {
    let fake = Fake::new();
    fake.set("screenshot_png", 0);
    let error = fake
        .devices()
        .act("android:Pixel_8", DeviceActionInput::Screenshot {})
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_failed");
}

#[tokio::test]
async fn an_action_on_a_missing_tool_is_tool_missing() {
    let fake = Fake::new();
    let error = fake
        .devices_with(fake.tools(false, true, true), Timeouts::default())
        .act(
            "android:Pixel_8",
            DeviceActionInput::Button {
                value: DeviceButton::Home,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_missing");
    assert_eq!(
        error.public_message(),
        tool_missing_message(DevicePlatform::Android)
    );
}

#[tokio::test]
async fn ios_screenshot_writes_a_temporary_file_and_answers_png() {
    let fake = Fake::new();
    let output = fake
        .devices()
        .act("ios:UDID-1", DeviceActionInput::Screenshot {})
        .await
        .unwrap();
    let image = output.image.expect("a screenshot answers an image");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image)
        .expect("the image is base64");
    assert_eq!(bytes, fake_png(64));
    let call = fake
        .calls()
        .into_iter()
        .find(|call| {
            let args = call_args(call);
            args.starts_with(&["simctl", "io", "UDID-1", "screenshot", "--type=png"])
        })
        .expect("the screenshot command ran");
    let args = call_args(&call);
    assert_eq!(
        &args[..5],
        ["simctl", "io", "UDID-1", "screenshot", "--type=png"]
    );
    assert_eq!(args.len(), 6);
    assert!(args[5].ends_with(".png"));
    assert_screenshot_cleaned(&fake);
}

#[tokio::test]
async fn ios_frame_uses_the_screenshot_argv_and_cleans_its_directory() {
    let fake = Fake::new();
    let output = fake
        .devices()
        .act("ios:UDID-1", DeviceActionInput::Frame {})
        .await
        .unwrap();
    assert_eq!(output.device.id, "ios:UDID-1");
    let image = output.image.expect("a frame answers an image");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image)
        .expect("the image is base64");
    assert_eq!(bytes, fake_png(64));
    let call = fake
        .calls()
        .into_iter()
        .find(|call| {
            let args = call_args(call);
            args.starts_with(&["simctl", "io", "UDID-1", "screenshot", "--type=png"])
        })
        .expect("the frame command ran");
    let args = call_args(&call);
    assert_eq!(
        &args[..5],
        ["simctl", "io", "UDID-1", "screenshot", "--type=png"]
    );
    assert_eq!(args.len(), 6);
    assert!(args[5].ends_with(".png"));
    assert_screenshot_cleaned(&fake);
    assert_eq!(
        fake.calls()
            .iter()
            .filter(|call| call_args(call) == ["simctl", "list", "devices", "--json"])
            .count(),
        1,
        "a frame lists the simulators once"
    );
}

#[tokio::test]
async fn a_failed_ios_screenshot_removes_its_directory() {
    let fake = Fake::new();
    fake.set("screenshot_exit", 2);
    let error = fake
        .devices()
        .act("ios:UDID-1", DeviceActionInput::Screenshot {})
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_failed");
    assert_screenshot_cleaned(&fake);
}

#[tokio::test]
async fn a_timed_out_ios_screenshot_removes_its_directory() {
    let fake = Fake::new();
    fake.set("screenshot_timeout", 1);
    let error = fake
        .devices_with(
            fake.all_tools(),
            Timeouts {
                list: Duration::from_secs(10),
                action: Duration::from_secs(1),
                screenshot: Duration::from_secs(1),
            },
        )
        .act("ios:UDID-1", DeviceActionInput::Screenshot {})
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_timeout");
    assert_screenshot_cleaned(&fake);
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_at_the_ios_screenshot_path_is_tool_failed() {
    let fake = Fake::new();
    let outside = fake.dir.path().join("outside.png");
    std::fs::write(&outside, fake_png(64)).unwrap();
    fake.set("screenshot_symlink", 1);
    let error = fake
        .devices()
        .act("ios:UDID-1", DeviceActionInput::Screenshot {})
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_failed");
    assert_screenshot_cleaned(&fake);
    assert!(
        outside.exists(),
        "the symlink target is not the service's to remove"
    );
}
