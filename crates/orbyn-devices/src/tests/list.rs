use super::*;

#[tokio::test]
async fn the_list_reports_both_platforms_with_states_versions_and_orientation() {
    let fake = Fake::new();
    fake.set("orientation", 2);
    let list = fake.devices().list().await;
    assert_eq!(
        names(&list),
        [
            "android:Pixel_8",
            "android:Tablet",
            "ios:UDID-1",
            "ios:UDID-2"
        ]
    );
    let android = find(&list, "android:Pixel_8");
    assert_eq!(android.state, DeviceState::Booted);
    assert_eq!(android.version, "14");
    assert_eq!(
        android.orientation,
        Some(DeviceOrientation::PortraitUpsideDown)
    );
    assert_eq!(find(&list, "android:Tablet").state, DeviceState::Shutdown);
    let ios = find(&list, "ios:UDID-1");
    assert_eq!(ios.platform, DevicePlatform::Ios);
    assert_eq!(ios.version, "26.1");
    assert!(!ios.foldable);
    assert_eq!(ios.orientation, None);
    let platforms: Vec<_> = list
        .platforms
        .iter()
        .map(|status| (status.platform, status.available))
        .collect();
    assert_eq!(
        platforms,
        [(DevicePlatform::Android, true), (DevicePlatform::Ios, true)]
    );
}

#[tokio::test]
async fn a_missing_android_tool_leaves_ios_working() {
    let fake = Fake::new();
    let list = fake
        .devices_with(fake.tools(false, true, true), Timeouts::default())
        .list()
        .await;
    let android = list
        .platforms
        .iter()
        .find(|status| status.platform == DevicePlatform::Android)
        .unwrap();
    assert!(!android.available);
    assert_eq!(android.code.as_deref(), Some("tool_missing"));
    assert_eq!(
        android.message.as_deref(),
        Some(tool_missing_message(DevicePlatform::Android))
    );
    assert!(
        list.devices
            .iter()
            .any(|device| device.platform == DevicePlatform::Ios)
    );
}

#[tokio::test]
async fn a_missing_xcrun_leaves_android_working() {
    let fake = Fake::new();
    let list = fake
        .devices_with(fake.tools(true, true, false), Timeouts::default())
        .list()
        .await;
    let ios = list
        .platforms
        .iter()
        .find(|status| status.platform == DevicePlatform::Ios)
        .unwrap();
    assert!(!ios.available);
    assert_eq!(ios.code.as_deref(), Some("tool_missing"));
    assert_eq!(
        ios.message.as_deref(),
        Some(tool_missing_message(DevicePlatform::Ios))
    );
    assert!(
        list.devices
            .iter()
            .any(|device| device.platform == DevicePlatform::Android)
    );
}

/// The tool list asks this before it lists an agent device tool: one whole platform's
/// tools must be here, so a lone adb is not a device platform.
#[test]
fn platform_tools_are_available_only_as_a_whole_platform() {
    let fake = Fake::new();
    assert!(fake.devices().tools_available(), "adb, emulator and xcrun");
    assert!(
        fake.devices_with(fake.tools(true, true, false), Timeouts::default())
            .tools_available()
    );
    assert!(
        fake.devices_with(fake.tools(false, false, true), Timeouts::default())
            .tools_available(),
        "iOS alone is a platform"
    );
    for (adb, emulator) in [(true, false), (false, true)] {
        assert!(
            !fake
                .devices_with(fake.tools(adb, emulator, false), Timeouts::default())
                .tools_available(),
            "Android needs both its tools"
        );
    }
    assert!(!fake.unavailable_devices().tools_available());
}

#[tokio::test]
async fn a_platform_tool_failure_is_available_false_with_fixed_copy() {
    let fake = Fake::new();
    fake.set("android_mode", "fail");
    let list = fake.devices().list().await;
    let android = list
        .platforms
        .iter()
        .find(|status| status.platform == DevicePlatform::Android)
        .unwrap();
    assert!(!android.available);
    assert_eq!(android.code.as_deref(), Some("tool_failed"));
    assert_eq!(android.message.as_deref(), Some(LIST_FAILED_MESSAGE));
    assert!(
        list.devices
            .iter()
            .all(|device| device.platform == DevicePlatform::Ios)
    );
}

#[tokio::test]
async fn a_list_timeout_does_not_fail_the_other_platform() {
    let fake = Fake::new();
    fake.set("android_mode", "timeout");
    let list = fake
        .devices_with(fake.all_tools(), Fake::fast_timeouts())
        .list()
        .await;
    let android = list
        .platforms
        .iter()
        .find(|status| status.platform == DevicePlatform::Android)
        .unwrap();
    assert_eq!(android.code.as_deref(), Some("tool_failed"));
    assert!(
        list.devices
            .iter()
            .any(|device| device.platform == DevicePlatform::Ios)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_list_timeout_kills_the_tool() {
    let fake = Fake::new();
    fake.set("android_mode", "timeout");
    let list = fake
        .devices_with(fake.all_tools(), Fake::fast_timeouts())
        .list()
        .await;
    assert!(
        list.platforms
            .iter()
            .any(|status| status.code.as_deref() == Some("tool_failed"))
    );
    let pid = orbyn_util::testing::sleeper_pid(&fake.dir.path().join("pid")).await;
    orbyn_util::testing::assert_process_reaped(pid, "the device list timeout").await;
}

#[tokio::test]
async fn foldable_detection_is_true_from_the_device_state_rows() {
    let fake = Fake::new();
    fake.set("android_mode", "foldable");
    fake.set("fold", "half_opened");
    fake.set("hinge", "130");
    let list = fake.devices().list().await;
    let device = find(&list, "android:Pixel_Fold");
    assert!(device.foldable);
    let fold = device.fold.as_ref().unwrap();
    assert_eq!(fold.posture, Some(FoldPosture::HalfOpened));
    assert_eq!(fold.hinge_angle, Some(130.0));
}

#[tokio::test]
async fn foldable_detection_is_false_when_the_state_read_fails() {
    let fake = Fake::new();
    fake.set("android_mode", "foldable");
    fake.set("foldable_read", 0);
    let list = fake.devices().list().await;
    assert!(!find(&list, "android:Pixel_Fold").foldable);
    assert!(find(&list, "android:Pixel_Fold").fold.is_none());
}

#[tokio::test]
async fn foldable_detection_is_false_for_a_flat_device() {
    let fake = Fake::new();
    let list = fake.devices().list().await;
    assert!(!find(&list, "android:Pixel_8").foldable);
}

#[tokio::test]
async fn a_shutdown_foldable_avd_is_detected_from_its_config() {
    let fake = Fake::new();
    fake.set("android_mode", "foldable");
    fake.set("booted", 0);
    let home = fake.avd_home();
    std::fs::create_dir_all(home.join("Pixel_Fold.avd")).unwrap();
    std::fs::write(
        home.join("Pixel_Fold.avd/config.ini"),
        "hw.sensors.posture_list=closed,half_opened,opened\n",
    )
    .unwrap();
    let list = fake.devices().list().await;
    let device = find(&list, "android:Pixel_Fold");
    assert_eq!(device.state, DeviceState::Shutdown);
    assert!(device.foldable);
    assert!(device.fold.is_none());
}

#[tokio::test]
async fn a_foldable_name_in_the_avd_config_alone_is_not_foldable() {
    let fake = Fake::new();
    let home = fake.avd_home();
    std::fs::create_dir_all(home.join("Tablet.avd")).unwrap();
    std::fs::write(
        home.join("Tablet.avd/config.ini"),
        "hw.device.name=Pixel Fold\n",
    )
    .unwrap();
    let list = fake.devices().list().await;
    assert!(!find(&list, "android:Tablet").foldable);
}

#[tokio::test]
async fn posture_is_what_the_tool_reports_not_what_the_angle_suggests() {
    let fake = Fake::new();
    fake.set("android_mode", "foldable");
    fake.set("hinge", "130");
    // The tool reports CLOSED; the angle must not turn it into half_opened.
    fake.set("fold", "closed");
    let list = fake.devices().list().await;
    let fold = find(&list, "android:Pixel_Fold").fold.as_ref().unwrap();
    assert_eq!(fold.posture, Some(FoldPosture::Closed));
}

#[tokio::test]
async fn an_ios_simulator_is_never_foldable() {
    let fake = Fake::new();
    fake.set("android_mode", "flat");
    fake.set("ios_available", 1);
    let list = fake.devices().list().await;
    assert!(!find(&list, "ios:UDID-2").foldable);
    assert!(find(&list, "ios:UDID-2").fold.is_none());
}

#[tokio::test]
async fn detail_lists_the_actions_a_booted_android_supports() {
    let fake = Fake::new();
    let detail = fake.devices().detail("android:Pixel_8").await.unwrap();
    assert_eq!(
        detail.actions,
        [
            DeviceActionType::Screenshot,
            DeviceActionType::Frame,
            DeviceActionType::Tap,
            DeviceActionType::Swipe,
            DeviceActionType::TypeText,
            DeviceActionType::Rotate,
            DeviceActionType::Button,
            DeviceActionType::PowerOff
        ]
    );
}

#[tokio::test]
async fn detail_adds_the_fold_actions_only_for_a_foldable() {
    let fake = Fake::new();
    fake.set("android_mode", "foldable");
    let detail = fake.devices().detail("android:Pixel_Fold").await.unwrap();
    assert!(detail.actions.contains(&DeviceActionType::Fold));
    assert!(detail.actions.contains(&DeviceActionType::Hinge));
    assert!(detail.actions.contains(&DeviceActionType::HingePreset));
}

#[tokio::test]
async fn detail_hides_every_action_on_a_shutdown_device() {
    let fake = Fake::new();
    fake.set("booted", 0);
    let detail = fake.devices().detail("android:Pixel_8").await.unwrap();
    assert!(detail.actions.is_empty());
}

#[tokio::test]
async fn detail_for_ios_lists_no_rotate_and_no_fold() {
    let fake = Fake::new();
    let detail = fake.devices().detail("ios:UDID-1").await.unwrap();
    assert_eq!(
        detail.actions,
        [
            DeviceActionType::Screenshot,
            DeviceActionType::Frame,
            DeviceActionType::Button,
            DeviceActionType::PowerOff
        ]
    );
}

#[tokio::test]
async fn detail_for_an_unknown_id_is_device_not_found() {
    let fake = Fake::new();
    let error = fake.devices().detail("android:Nope").await.unwrap_err();
    assert_eq!(error.code(), "device_not_found");
    assert_eq!(error.status(), 404);
    assert_eq!(error.public_message(), DEVICE_NOT_FOUND_MESSAGE);
}

#[tokio::test]
async fn detail_on_a_missing_tool_is_tool_missing() {
    let fake = Fake::new();
    let error = fake
        .devices_with(fake.tools(false, true, true), Timeouts::default())
        .detail("android:Pixel_8")
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_missing");
    assert_eq!(
        error.public_message(),
        tool_missing_message(DevicePlatform::Android)
    );
}
