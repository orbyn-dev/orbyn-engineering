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
        let pid = orbyn_util::testing::sleeper_pid(&fake.dir.path().join("pid")).await;
        orbyn_util::testing::assert_process_reaped(pid, "the screen size timeout").await;
    }
}
