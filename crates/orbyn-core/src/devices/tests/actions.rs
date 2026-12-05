use super::*;

#[tokio::test]
async fn rotate_sets_the_value_and_reads_the_orientation_back() {
    let fake = Fake::new();
    let output = fake
        .devices()
        .act(
            "android:Pixel_8",
            DeviceActionInput::Rotate {
                value: DeviceOrientation::LandscapeLeft,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        output.device.orientation,
        Some(DeviceOrientation::LandscapeLeft)
    );
    let rotations: Vec<_> = fake
        .calls()
        .into_iter()
        .filter(|call| call_args(call).contains(&"settings"))
        .collect();
    assert_eq!(rotations.len(), 2, "{rotations:?}");
    assert_eq!(
        call_args(&rotations[0]),
        [
            "-s",
            "emulator-5554",
            "shell",
            "settings",
            "put",
            "system",
            "accelerometer_rotation",
            "0"
        ]
    );
    assert_eq!(
        call_args(&rotations[1]),
        [
            "-s",
            "emulator-5554",
            "shell",
            "settings",
            "put",
            "system",
            "user_rotation",
            "1"
        ]
    );
}

#[tokio::test]
async fn button_sends_home_on_android() {
    let fake = Fake::new();
    let output = fake
        .devices()
        .act(
            "android:Pixel_8",
            DeviceActionInput::Button {
                value: DeviceButton::Home,
            },
        )
        .await
        .unwrap();
    assert_eq!(output.device.id, "android:Pixel_8");
    assert!(fake.called("adb", "KEYCODE_HOME"));
}

#[tokio::test]
async fn button_sends_back_and_recents_on_android() {
    let fake = Fake::new();
    let devices = fake.devices();
    for (value, key) in [
        (DeviceButton::Back, "KEYCODE_BACK"),
        (DeviceButton::Recents, "KEYCODE_APP_SWITCH"),
    ] {
        fake.clear_calls();
        devices
            .act("android:Pixel_8", DeviceActionInput::Button { value })
            .await
            .unwrap();
        assert!(fake.called("adb", key), "{value:?} -> {key}");
    }
}

#[tokio::test]
async fn button_sends_home_on_ios() {
    let fake = Fake::new();
    fake.devices()
        .act(
            "ios:UDID-1",
            DeviceActionInput::Button {
                value: DeviceButton::Home,
            },
        )
        .await
        .unwrap();
    // Xcode 27.2's `simctl ui` has no `home` (it exits 117): Home is a launch of SpringBoard, which brings the home screen up.
    assert!(fake.called("xcrun", "launch"));
    assert!(fake.called("xcrun", "com.apple.springboard"));
    assert!(!fake.called("xcrun", "home"));
}

#[tokio::test]
async fn tap_reads_the_screen_size_and_sends_rounded_portrait_pixels() {
    let fake = Fake::new();
    let output = fake
        .devices()
        .act(
            "android:Pixel_8",
            DeviceActionInput::Tap { x: 0.5, y: 0.25 },
        )
        .await
        .unwrap();
    assert_eq!(output.device.id, "android:Pixel_8");
    assert!(output.image.is_none());
    let calls = fake.calls();
    assert!(
        calls
            .iter()
            .any(|call| { call_args(call) == ["-s", "emulator-5554", "shell", "wm", "size"] }),
        "{calls:?}"
    );
    let tap = calls
        .iter()
        .find(|call| call_args(call).starts_with(&["-s", "emulator-5554", "shell", "input"]))
        .expect("the tap command ran");
    assert_eq!(
        call_args(tap),
        ["-s", "emulator-5554", "shell", "input", "tap", "540", "600"]
    );
}

#[tokio::test]
async fn a_landscape_screen_swaps_the_width_and_height() {
    let fake = Fake::new();
    let devices = fake.devices();
    for orientation in [1, 3] {
        fake.clear_calls();
        fake.set("orientation", orientation);
        devices
            .act(
                "android:Pixel_8",
                DeviceActionInput::Tap { x: 0.5, y: 0.25 },
            )
            .await
            .unwrap();
        let tap = fake
            .calls()
            .into_iter()
            .find(|call| call_args(call).starts_with(&["-s", "emulator-5554", "shell", "input"]))
            .unwrap_or_else(|| panic!("the tap command ran in orientation {orientation}"));
        assert_eq!(
            call_args(&tap),
            [
                "-s",
                "emulator-5554",
                "shell",
                "input",
                "tap",
                "1200",
                "270"
            ],
            "orientation {orientation}"
        );
    }
}

#[tokio::test]
async fn swipe_sends_four_pixels_and_the_duration() {
    let fake = Fake::new();
    fake.devices()
        .act(
            "android:Pixel_8",
            DeviceActionInput::Swipe {
                x1: 0.1,
                y1: 0.2,
                x2: 0.8,
                y2: 0.9,
                duration_ms: 300,
            },
        )
        .await
        .unwrap();
    let swipe = fake
        .calls()
        .into_iter()
        .find(|call| {
            call_args(call).starts_with(&["-s", "emulator-5554", "shell", "input", "swipe"])
        })
        .expect("the swipe command ran");
    assert_eq!(
        call_args(&swipe),
        [
            "-s",
            "emulator-5554",
            "shell",
            "input",
            "swipe",
            "108",
            "480",
            "863",
            "2159",
            "300"
        ]
    );
}

#[tokio::test]
async fn a_wm_size_override_wins_over_the_physical_size() {
    let fake = Fake::new();
    fake.set("wm_size", "1080x2400");
    fake.set("wm_size_override", "720x1600");
    fake.devices()
        .act("android:Pixel_8", DeviceActionInput::Tap { x: 0.5, y: 0.5 })
        .await
        .unwrap();
    let tap = fake
        .calls()
        .into_iter()
        .find(|call| call_args(call).starts_with(&["-s", "emulator-5554", "shell", "input", "tap"]))
        .expect("the tap command ran");
    assert_eq!(
        call_args(&tap),
        ["-s", "emulator-5554", "shell", "input", "tap", "360", "800"]
    );
}

#[tokio::test]
async fn tap_pixels_stay_on_a_one_pixel_screen() {
    let fake = Fake::new();
    fake.set("wm_size", "1x1");
    fake.devices()
        .act("android:Pixel_8", DeviceActionInput::Tap { x: 1.0, y: 1.0 })
        .await
        .unwrap();
    let tap = fake
        .calls()
        .into_iter()
        .find(|call| call_args(call).starts_with(&["-s", "emulator-5554", "shell", "input", "tap"]))
        .expect("the tap command ran");
    assert_eq!(
        call_args(&tap),
        ["-s", "emulator-5554", "shell", "input", "tap", "0", "0"]
    );
}

#[tokio::test]
async fn a_failed_wm_size_read_is_tool_failed() {
    let fake = Fake::new();
    fake.set("wm_size_fail", 1);
    let error = fake
        .devices()
        .act("android:Pixel_8", DeviceActionInput::Tap { x: 0.5, y: 0.5 })
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_failed");
    assert_eq!(error.status(), 502);
    assert!(!ran_input(&fake), "no input command ran");
}

#[tokio::test]
async fn an_unparsable_wm_size_read_is_tool_failed() {
    let fake = Fake::new();
    fake.set("wm_size", "not a size");
    let error = fake
        .devices()
        .act("android:Pixel_8", DeviceActionInput::Tap { x: 0.5, y: 0.5 })
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_failed");
    assert!(!ran_input(&fake), "no input command ran");
}

#[tokio::test]
async fn a_timed_out_wm_size_read_is_tool_timeout() {
    let fake = Fake::new();
    fake.set("wm_size_timeout", 1);
    let error = fake
        .devices_with(
            fake.all_tools(),
            Timeouts {
                list: Duration::from_secs(10),
                action: Duration::from_secs(1),
                screenshot: Duration::from_secs(2),
            },
        )
        .act("android:Pixel_8", DeviceActionInput::Tap { x: 0.5, y: 0.5 })
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_timeout");
    #[cfg(unix)]
    {
        let pid = crate::testing::sleeper_pid(&fake.dir.path().join("pid")).await;
        crate::testing::assert_process_reaped(pid, "the screen size timeout").await;
    }
}

#[tokio::test]
async fn type_text_splits_runs_newlines_and_spaces() {
    let fake = Fake::new();
    fake.devices()
        .act(
            "android:Pixel_8",
            DeviceActionInput::TypeText {
                text: "hello world\nbye now".to_owned(),
            },
        )
        .await
        .unwrap();
    let calls = fake.calls();
    assert!(
        !calls.iter().any(|call| call_args(call).contains(&"wm")),
        "type text needs no screen size read: {calls:?}"
    );
    let typed: Vec<Vec<&str>> = calls
        .iter()
        .map(call_args)
        .filter(|args| {
            args.starts_with(&["-s", "emulator-5554", "shell", "input"])
                && (args.contains(&"text") || args.contains(&"keyevent"))
        })
        .collect();
    assert_eq!(
        typed,
        [
            vec![
                "-s",
                "emulator-5554",
                "shell",
                "input",
                "text",
                "hello%sworld"
            ],
            vec![
                "-s",
                "emulator-5554",
                "shell",
                "input",
                "keyevent",
                "KEYCODE_ENTER"
            ],
            vec!["-s", "emulator-5554", "shell", "input", "text", "bye%snow"],
        ]
    );
}

#[tokio::test]
async fn type_text_uses_one_enter_per_newline() {
    let fake = Fake::new();
    fake.devices()
        .act(
            "android:Pixel_8",
            DeviceActionInput::TypeText {
                text: "\nhello\n".to_owned(),
            },
        )
        .await
        .unwrap();
    let calls = fake.calls();
    let typed: Vec<Vec<&str>> = calls
        .iter()
        .map(call_args)
        .filter(|args| {
            args.starts_with(&["-s", "emulator-5554", "shell", "input"])
                && (args.contains(&"text") || args.contains(&"keyevent"))
        })
        .collect();
    assert_eq!(
        typed,
        [
            vec![
                "-s",
                "emulator-5554",
                "shell",
                "input",
                "keyevent",
                "KEYCODE_ENTER"
            ],
            vec!["-s", "emulator-5554", "shell", "input", "text", "hello"],
            vec![
                "-s",
                "emulator-5554",
                "shell",
                "input",
                "keyevent",
                "KEYCODE_ENTER"
            ],
        ]
    );
}

#[tokio::test]
async fn type_text_refuses_every_disallowed_character_class_before_a_process_starts() {
    let fake = Fake::new();
    let devices = fake.devices();
    for text in [
        String::new(),
        "a".repeat(201),
        "semi;colon".to_owned(),
        "pipe|".to_owned(),
        "amp&".to_owned(),
        "dollar$".to_owned(),
        "back`tick".to_owned(),
        "single'quote".to_owned(),
        "double\"quote".to_owned(),
        "back\\slash".to_owned(),
        "paren(thesis)".to_owned(),
        "angle<less".to_owned(),
        "greater>than".to_owned(),
        "star*".to_owned(),
        "percent%".to_owned(),
        "tab\there".to_owned(),
        "carriage\rreturn".to_owned(),
        "non-ascii é".to_owned(),
    ] {
        let error = devices
            .act("android:Pixel_8", DeviceActionInput::TypeText { text })
            .await
            .unwrap_err();
        assert_eq!(error.code(), "invalid_action");
        assert_eq!(error.status(), 400);
        assert_eq!(error.public_message(), INVALID_ACTION_MESSAGE);
    }
    assert!(fake.calls().is_empty(), "a refused text started a tool");
}

#[tokio::test]
async fn type_text_argvs_hold_no_shell_metacharacter() {
    let fake = Fake::new();
    fake.devices()
        .act(
            "android:Pixel_8",
            DeviceActionInput::TypeText {
                text: "AZaz09 .,_-@:/+=\nsecond line".to_owned(),
            },
        )
        .await
        .unwrap();
    let forbidden = [
        ';', '|', '&', '$', '`', '\'', '"', '\\', '(', ')', '<', '>', '*',
    ];
    for call in fake.calls() {
        for argument in call_args(&call) {
            for character in forbidden {
                assert!(
                    !argument.contains(character),
                    "{character:?} reached argv in {argument:?}"
                );
            }
        }
    }
}

#[tokio::test]
async fn tap_swipe_and_type_text_are_action_unsupported_on_ios() {
    let fake = Fake::new();
    let devices = fake.devices();
    for action in [
        DeviceActionInput::Tap { x: 0.5, y: 0.5 },
        DeviceActionInput::Swipe {
            x1: 0.1,
            y1: 0.2,
            x2: 0.8,
            y2: 0.9,
            duration_ms: 300,
        },
        DeviceActionInput::TypeText {
            text: "hello".to_owned(),
        },
    ] {
        let error = devices.act("ios:UDID-1", action).await.unwrap_err();
        assert_eq!(error.code(), "action_unsupported");
        assert_eq!(error.status(), 422);
        assert_eq!(error.public_message(), ACTION_UNSUPPORTED_MESSAGE);
    }
    assert!(!ran_input(&fake), "no input command ran");
}

#[tokio::test]
async fn tap_swipe_and_type_text_need_a_booted_device() {
    let fake = Fake::new();
    fake.set("booted", 0);
    let devices = fake.devices();
    for action in [
        DeviceActionInput::Tap { x: 0.5, y: 0.5 },
        DeviceActionInput::Swipe {
            x1: 0.1,
            y1: 0.2,
            x2: 0.8,
            y2: 0.9,
            duration_ms: 300,
        },
        DeviceActionInput::TypeText {
            text: "hello".to_owned(),
        },
    ] {
        let error = devices.act("android:Pixel_8", action).await.unwrap_err();
        assert_eq!(error.code(), "device_not_booted");
        assert_eq!(error.status(), 409);
        assert_eq!(error.public_message(), DEVICE_NOT_BOOTED_MESSAGE);
    }
    assert!(!fake.called("adb", "wm"), "no screen size read ran");
}

#[tokio::test]
async fn a_second_pointer_action_is_device_busy() {
    let fake = Fake::new();
    fake.hold_actions();
    let devices = Arc::new(fake.devices());
    let first = {
        let devices = devices.clone();
        tokio::spawn(async move {
            devices
                .act(
                    "android:Pixel_8",
                    DeviceActionInput::TypeText {
                        text: "hello".to_owned(),
                    },
                )
                .await
        })
    };
    fake.wait_for_action().await;
    let error = devices
        .act("android:Pixel_8", DeviceActionInput::Tap { x: 0.5, y: 0.5 })
        .await
        .unwrap_err();
    assert_eq!(error.code(), "device_busy");
    assert_eq!(error.status(), 409);
    assert_eq!(error.public_message(), DEVICE_BUSY_MESSAGE);
    fake.release_actions();
    first.await.unwrap().unwrap();
}

#[tokio::test]
async fn power_off_reads_the_device_as_shutdown() {
    let fake = Fake::new();
    let output = fake
        .devices()
        .act("android:Pixel_8", DeviceActionInput::PowerOff {})
        .await
        .unwrap();
    assert_eq!(output.device.state, DeviceState::Shutdown);
    assert!(output.image.is_none());
    assert!(fake.called("adb", "kill"));
}

#[tokio::test]
async fn power_off_on_ios_shuts_the_simulator_down() {
    let fake = Fake::new();
    let output = fake
        .devices()
        .act("ios:UDID-1", DeviceActionInput::PowerOff {})
        .await
        .unwrap();
    assert_eq!(output.device.state, DeviceState::Shutdown);
    assert!(fake.called("xcrun", "shutdown"));
}

#[tokio::test]
async fn fold_runs_the_emulator_command_and_reads_the_posture_back() {
    let fake = Fake::new();
    fake.set("android_mode", "foldable");
    let output = fake
        .devices()
        .act("android:Pixel_Fold", DeviceActionInput::Fold {})
        .await
        .unwrap();
    assert_eq!(
        output.device.fold.as_ref().unwrap().posture,
        Some(FoldPosture::Closed)
    );
    assert!(fake.called("adb", "fold"));
}

#[tokio::test]
async fn unfold_runs_the_emulator_command_and_reads_the_posture_back() {
    let fake = Fake::new();
    fake.set("android_mode", "foldable");
    let output = fake
        .devices()
        .act("android:Pixel_Fold", DeviceActionInput::Unfold {})
        .await
        .unwrap();
    assert_eq!(
        output.device.fold.as_ref().unwrap().posture,
        Some(FoldPosture::Opened)
    );
    assert!(fake.called("adb", "unfold"));
}

#[tokio::test]
async fn hinge_sets_the_angle() {
    let fake = Fake::new();
    fake.set("android_mode", "foldable");
    let output = fake
        .devices()
        .act("android:Pixel_Fold", DeviceActionInput::Hinge { angle: 90 })
        .await
        .unwrap();
    assert_eq!(output.device.fold.as_ref().unwrap().hinge_angle, Some(90.0));
    let call = fake
        .calls()
        .into_iter()
        .find(|call| call_args(call).ends_with(&["emu", "sensor", "set", "hinge-angle0", "90"]))
        .expect("the free hinge angle command ran");
    assert_eq!(
        call_args(&call),
        [
            "-s",
            "emulator-5554",
            "emu",
            "sensor",
            "set",
            "hinge-angle0",
            "90"
        ]
    );
}

#[tokio::test]
async fn hinge_presets_use_their_fixed_values() {
    let fake = Fake::new();
    fake.set("android_mode", "foldable");
    let devices = fake.devices();
    for preset in [
        HingePreset::Closed,
        HingePreset::HalfOpen,
        HingePreset::Open,
    ] {
        fake.clear_calls();
        devices
            .act(
                "android:Pixel_Fold",
                DeviceActionInput::HingePreset { preset },
            )
            .await
            .unwrap();
        match preset {
            HingePreset::Closed => assert!(
                fake.calls()
                    .iter()
                    .any(|call| call_args(call).ends_with(&["emu", "fold"])),
                "closed sends fold"
            ),
            HingePreset::HalfOpen => {
                let call = fake
                    .calls()
                    .into_iter()
                    .find(|call| {
                        call_args(call).ends_with(&["emu", "sensor", "set", "hinge-angle0", "130"])
                    })
                    .expect("half_open sends the fixed 130");
                assert_eq!(
                    call_args(&call),
                    [
                        "-s",
                        "emulator-5554",
                        "emu",
                        "sensor",
                        "set",
                        "hinge-angle0",
                        "130"
                    ]
                );
            }
            HingePreset::Open => assert!(
                fake.calls()
                    .iter()
                    .any(|call| call_args(call).ends_with(&["emu", "unfold"])),
                "open sends unfold"
            ),
        }
    }
}
