//! Device service tests. The platform tools are a fake Node program: every call is
//! logged, and the files beside it decide the list, the fold state, screenshots,
//! delays and failures, so no real adb, emulator or simctl runs.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use orbyn_contracts::{
    DeviceActionInput, DeviceActionType, DeviceButton, DeviceOrientation, DevicePlatform,
    DeviceState, DeviceToolList, DeviceToolRow, DeviceToolState, FoldPosture, HingePreset,
};
use serde_json::Value;

use super::test_support::{Fake, fake_png};
use super::*;

fn names(list: &DeviceList) -> Vec<String> {
    list.devices
        .iter()
        .map(|device| device.id.clone())
        .collect()
}

fn find<'a>(list: &'a DeviceList, id: &str) -> &'a Device {
    list.devices
        .iter()
        .find(|device| device.id == id)
        .unwrap_or_else(|| panic!("{id} is in {:?}", names(list)))
}

fn platform_row<'a>(tools: &'a DeviceToolList, id: &str) -> &'a DeviceToolRow {
    tools
        .tools
        .iter()
        .find(|tool| tool.id == id)
        .unwrap_or_else(|| panic!("{id} is in {tools:?}"))
}

fn call_args(call: &Value) -> Vec<&str> {
    call["args"]
        .as_array()
        .expect("the fake tool logs an argv array")
        .iter()
        .map(|arg| arg.as_str().expect("argv entries are strings"))
        .collect()
}

/// The temporary PNG path the service handed to `xcrun simctl io`.
fn screenshot_path(fake: &Fake) -> PathBuf {
    let call = fake
        .calls()
        .into_iter()
        .find(|call| {
            call_args(call).starts_with(&["simctl", "io", "UDID-1", "screenshot", "--type=png"])
        })
        .expect("the iOS screenshot command ran");
    let args = call_args(&call);
    PathBuf::from(*args.last().expect("the screenshot path is the last arg"))
}

/// Whether an adb call is an `input` action command, as opposed to the list's
/// `shell dumpsys input` read.
fn ran_input(fake: &Fake) -> bool {
    fake.calls()
        .iter()
        .any(|call| call_args(call).starts_with(&["-s", "emulator-5554", "shell", "input"]))
}

fn assert_screenshot_cleaned(fake: &Fake) {
    let path = screenshot_path(fake);
    assert!(!path.exists(), "{} still exists", path.display());
    let directory = path
        .parent()
        .expect("the screenshot has a private directory");
    assert!(!directory.exists(), "{} still exists", directory.display());
}

// Parsers.

#[test]
fn an_adb_device_list_keeps_running_emulators_only() {
    let text =
        "List of devices attached\nemulator-5554\tdevice\nemulator-5556\toffline\nR58M\tdevice\n\n";
    assert_eq!(
        parse::adb_emulator_serials(text),
        vec!["emulator-5554".to_owned()]
    );
}

#[test]
fn an_avd_list_is_one_name_per_line() {
    assert_eq!(
        parse::avd_names(" Pixel_8 \n\nTablet\r\n"),
        vec!["Pixel_8".to_owned(), "Tablet".to_owned()]
    );
}

#[test]
fn simctl_json_names_every_ios_simulator_with_its_runtime_version() {
    let text = r#"{"devices":{
        "com.apple.CoreSimulator.SimRuntime.iOS-26-1":[
            {"udid":"UDID-1","name":"iPhone 17 Pro","state":"Booted","isAvailable":true},
            {"udid":"UDID-2","name":"iPad","state":"Shutdown","isAvailable":true}
        ],
        "com.apple.CoreSimulator.SimRuntime.watchOS-11-0":[
            {"udid":"WATCH-1","name":"Watch","state":"Shutdown","isAvailable":true}
        ]}}"#;
    let devices = parse::simctl_devices(text).unwrap();
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[0].id, "ios:UDID-1");
    assert_eq!(devices[0].state, DeviceState::Booted);
    assert_eq!(devices[0].version, "26.1");
    assert_eq!(devices[1].id, "ios:UDID-2");
    assert_eq!(devices[1].platform, DevicePlatform::Ios);
    assert!(!devices[0].foldable);
}

#[test]
fn simctl_json_skips_unavailable_simulators() {
    let text = r#"{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-26-1":[
        {"udid":"UDID-2","name":"iPad","state":"Shutdown","isAvailable":false}
    ]}}"#;
    assert!(parse::simctl_devices(text).unwrap().is_empty());
}

#[test]
fn a_runtime_that_is_not_ios_has_no_version() {
    assert_eq!(
        parse::runtime_version("com.apple.CoreSimulator.SimRuntime.iOS-17-0").as_deref(),
        Some("17.0")
    );
    assert_eq!(
        parse::runtime_version("com.apple.CoreSimulator.SimRuntime.watchOS-11-0"),
        None
    );
}

#[test]
fn surface_orientation_maps_the_four_rotations() {
    for (value, want) in [
        (0, DeviceOrientation::Portrait),
        (1, DeviceOrientation::LandscapeLeft),
        (2, DeviceOrientation::PortraitUpsideDown),
        (3, DeviceOrientation::LandscapeRight),
    ] {
        assert_eq!(
            parse::surface_orientation(&format!("Input\n SurfaceOrientation: {value}\n")),
            Some(want)
        );
    }
    assert_eq!(parse::surface_orientation("SurfaceOrientation: 9"), None);
}

#[test]
fn device_state_names_are_postures_and_the_angle_never_decides_one() {
    let states = parse::device_states(
        "Supported states: [\n  DeviceState{identifier=0, name='CLOSED'},\n  DeviceState{identifier=1, name='HALF_OPENED'},\n]",
    );
    assert_eq!(
        states,
        vec![(0_i64, "CLOSED".to_owned()), (1, "HALF_OPENED".to_owned())]
    );
    assert_eq!(parse::posture("closed"), Some(FoldPosture::Closed));
    assert_eq!(parse::posture("half-opened"), Some(FoldPosture::HalfOpened));
    assert_eq!(parse::posture("tent"), Some(FoldPosture::Tent));
    assert_eq!(parse::posture("UNFOLDED"), None);
    let fold = parse::fold_from_states(&states, Some(0), Some(130.0)).unwrap();
    assert_eq!(fold.posture, Some(FoldPosture::Closed));
    assert_eq!(fold.hinge_angle, Some(130.0));
}

#[test]
fn a_print_state_id_maps_to_its_supported_name() {
    assert_eq!(parse::current_state_id("1\nOK\n"), Some(1));
    assert_eq!(
        parse::current_state_id("Committed state: DeviceState{identifier=2, name='OPENED'}"),
        Some(2)
    );
    assert!(parse::supports_fold(&[
        (0, "CLOSED".into()),
        (1, "OPENED".into())
    ]));
    assert!(!parse::supports_fold(&[(0, "UNFOLDED".into())]));
}

#[test]
fn foldable_config_uses_sensor_keys_and_not_the_display_name() {
    assert!(parse::config_declares_foldable(
        "hw.sensors.posture_list=closed,half_opened\n"
    ));
    assert!(parse::config_declares_foldable("hw.sensors.hinge0=90\n"));
    assert!(parse::config_declares_foldable("hw.device.foldable=true\n"));
    assert!(!parse::config_declares_foldable(
        "hw.device.name=Pixel Fold\n"
    ));
}

#[test]
fn a_hinge_angle_is_the_first_number_the_tool_prints() {
    assert_eq!(parse::hinge_angle("130.0\nOK\n"), Some(130.0));
    assert_eq!(parse::hinge_angle("not a number"), None);
}

#[test]
fn wm_size_prefers_the_override_and_else_reads_the_physical_size() {
    assert_eq!(
        parse::wm_size("Physical size: 1080x2400\n"),
        Some((1080, 2400))
    );
    assert_eq!(
        parse::wm_size("Physical size: 1080x2400\nOverride size: 720x1600\n"),
        Some((720, 1600))
    );
    assert_eq!(
        parse::wm_size("Override size: 720x1600\nPhysical size: 1080x2400\n"),
        Some((720, 1600))
    );
    assert_eq!(
        parse::wm_size("Physical size: 1080x2400\nOverride size: broken\n"),
        Some((1080, 2400)),
        "an unparsable override falls back to the physical line"
    );
    for text in [
        "",
        "not a size",
        "Physical size: 1080",
        "Physical size: 0x2400",
        "Physical size: -1x2400",
        "Physical size: axb",
    ] {
        assert_eq!(parse::wm_size(text), None, "{text:?}");
    }
}

#[test]
fn a_device_id_must_be_prefix_plus_a_safe_name() {
    assert!(parse::valid_id("android:Pixel_8"));
    assert!(parse::valid_id("ios:UDID-1"));
    for id in [
        "Pixel_8",
        "android:",
        "android:--x",
        "android:../x",
        "android:a/b",
        "android:a b..c",
        "android:\u{1}",
    ] {
        assert!(!parse::valid_id(id), "{id}");
    }
}

#[test]
fn an_avd_config_path_stays_inside_the_avd_home() {
    let home = Path::new("avd-home");
    assert_eq!(
        parse::avd_config_path(home, "Pixel_8"),
        Some(home.join("Pixel_8.avd").join("config.ini"))
    );
    for name in ["../x", "a/b", "a\\b", "..", ".", "/abs", "C:\\x", ""] {
        assert!(
            parse::avd_config_path(home, name).is_none(),
            "{name:?} escaped the AVD folder"
        );
    }
}

// List and detail.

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
    let pid = crate::testing::sleeper_pid(&fake.dir.path().join("pid")).await;
    crate::testing::assert_process_reaped(pid, "the device list timeout").await;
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

// Actions.

#[tokio::test]
async fn screenshot_answers_base64_png_and_reads_the_device_back() {
    let fake = Fake::new();
    fake.set("orientation", 1);
    let output = fake
        .devices()
        .act("android:Pixel_8", DeviceActionInput::Screenshot {})
        .await
        .unwrap();
    assert!(output.ok);
    assert_eq!(output.device.id, "android:Pixel_8");
    assert_eq!(
        output.device.orientation,
        Some(DeviceOrientation::LandscapeLeft)
    );
    let image = output.image.expect("a screenshot answers an image");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image)
        .expect("the image is base64");
    assert_eq!(bytes, fake_png(64));
    let call = fake
        .calls()
        .into_iter()
        .find(|call| call_args(call).ends_with(&["exec-out", "screencap", "-p"]))
        .expect("the screenshot command ran");
    assert_eq!(
        call_args(&call),
        ["-s", "emulator-5554", "exec-out", "screencap", "-p"]
    );
}

#[tokio::test]
async fn frame_answers_base64_png_and_the_device_the_list_built() {
    let fake = Fake::new();
    fake.set("orientation", 1);
    let output = fake
        .devices()
        .act("android:Pixel_8", DeviceActionInput::Frame {})
        .await
        .unwrap();
    assert!(output.ok);
    assert_eq!(output.device.id, "android:Pixel_8");
    assert_eq!(
        output.device.orientation,
        Some(DeviceOrientation::LandscapeLeft)
    );
    let image = output.image.expect("a frame answers an image");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image)
        .expect("the image is base64");
    assert_eq!(bytes, fake_png(64));
    let call = fake
        .calls()
        .into_iter()
        .find(|call| call_args(call).ends_with(&["exec-out", "screencap", "-p"]))
        .expect("the frame command ran");
    assert_eq!(
        call_args(&call),
        ["-s", "emulator-5554", "exec-out", "screencap", "-p"]
    );
}

#[tokio::test]
async fn frame_does_not_read_the_list_a_second_time() {
    let fake = Fake::new();
    fake.devices()
        .act("android:Pixel_8", DeviceActionInput::Frame {})
        .await
        .unwrap();
    let calls = fake.calls();
    let lists = calls
        .iter()
        .filter(|call| call["tool"] == "adb" && call_args(call) == ["devices"])
        .count();
    assert_eq!(lists, 1, "a frame lists the devices once: {calls:?}");
    let avds = calls
        .iter()
        .filter(|call| call["tool"] == "emulator" && call_args(call) == ["-list-avds"])
        .count();
    assert_eq!(avds, 1, "a frame lists the AVDs once: {calls:?}");
    assert_eq!(
        calls
            .iter()
            .filter(|call| call_args(call).ends_with(&["exec-out", "screencap", "-p"]))
            .count(),
        1,
        "a frame captures once: {calls:?}"
    );
}

#[tokio::test]
async fn frame_on_a_shutdown_device_is_device_not_booted() {
    let fake = Fake::new();
    fake.set("booted", 0);
    let error = fake
        .devices()
        .act("android:Pixel_8", DeviceActionInput::Frame {})
        .await
        .unwrap_err();
    assert_eq!(error.code(), "device_not_booted");
    assert_eq!(error.status(), 409);
    assert_eq!(error.public_message(), DEVICE_NOT_BOOTED_MESSAGE);
    assert!(
        !fake
            .calls()
            .iter()
            .any(|call| call_args(call).contains(&"screencap")),
        "a shutdown device captured nothing"
    );
}

#[tokio::test]
async fn a_frame_while_another_action_runs_is_device_busy() {
    let fake = Fake::new();
    fake.set("action_delay_ms", 500);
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
        .act("android:Pixel_8", DeviceActionInput::Frame {})
        .await
        .unwrap_err();
    assert_eq!(error.code(), "device_busy");
    assert_eq!(error.status(), 409);
    assert_eq!(error.public_message(), DEVICE_BUSY_MESSAGE);
    first.await.unwrap().unwrap();
    assert!(
        !fake
            .calls()
            .iter()
            .any(|call| call_args(call).contains(&"screencap")),
        "the refused frame captured nothing"
    );
}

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
    assert!(fake.called("xcrun", "home"));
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
    fake.set("action_delay_ms", 500);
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
    fake.set("action_delay_ms", 500);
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
    fake.set("action_delay_ms", 2000);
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
        let pid = crate::testing::sleeper_pid(&fake.dir.path().join("pid")).await;
        crate::testing::assert_process_reaped(pid, "the device action timeout").await;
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

#[tokio::test]
async fn installed_platform_tool_versions_are_read_from_their_own_output() {
    let fake = Fake::new();
    let tools = fake.devices().tools().await;

    for (id, expected) in [
        ("adb", "35.0.2-12147458"),
        ("emulator", "35.1.4.0"),
        ("xcrun", "66"),
    ] {
        let row = platform_row(&tools, id);
        assert_eq!(row.version.as_deref(), Some(expected), "{row:?}");
        assert_eq!(row.state, DeviceToolState::Ready, "{row:?}");
        assert_eq!(row.note, None, "{row:?}");
    }

    // Each row ran only its own fixed version argv.
    let calls = fake.calls();
    for (tool, argv) in [
        ("adb", vec!["version"]),
        ("emulator", vec!["-version"]),
        ("xcrun", vec!["--version"]),
    ] {
        assert!(
            calls.iter().any(|call| call_args(call) == argv),
            "{tool}: {calls:?}"
        );
    }
}

#[tokio::test]
async fn a_tool_that_prints_no_version_keeps_its_version_absent() {
    let fake = Fake::new();
    fake.set(
        "adb_version",
        "Android Debug Bridge\nInstalled as /fake/adb\n",
    );
    fake.set("emulator_version", "");
    fake.set("xcrun_version", "usage: xcrun [options] <tool>\n");
    let tools = fake.devices().tools().await;

    for id in ["adb", "emulator", "xcrun"] {
        let row = platform_row(&tools, id);
        assert_eq!(row.version, None, "{row:?}");
        assert_eq!(row.state, DeviceToolState::Ready, "{row:?}");
        assert_eq!(row.note, None, "{row:?}");
    }
}

#[tokio::test]
async fn a_version_read_failure_is_not_raw_output() {
    const CANARY: &str = "ORBYN_RAW_VERSION_CANARY_9";
    let fake = Fake::new();
    fake.set("adb_version", format!("Version {CANARY}\n"));
    fake.set("adb_version_stderr", CANARY);
    fake.set("adb_version_exit", 2);
    let tools = fake.devices().tools().await;

    let adb = platform_row(&tools, "adb");
    assert_eq!(adb.version, None, "{adb:?}");
    assert_eq!(adb.state, DeviceToolState::Ready, "{adb:?}");
    assert_eq!(adb.note, None, "{adb:?}");
    assert!(!format!("{adb:?}").contains(CANARY), "{adb:?}");
    assert!(!format!("{tools:?}").contains(CANARY), "{tools:?}");
}

#[test]
fn an_action_log_holds_only_the_action_device_exit_and_duration() {
    let entry = ActionLog::new(
        "screenshot",
        "android:Pixel_8",
        Some(0),
        Duration::from_millis(7),
    );
    let (action, device, exit, duration_ms) = entry.fields();
    assert_eq!(action, "screenshot");
    assert_eq!(device, "android:Pixel_8");
    assert_eq!(exit, Some(0));
    assert_eq!(duration_ms, 7);
    // The builder has no field for a request body, a screenshot, a path or tool output.
    let shown = format!("{entry:?}");
    assert!(!shown.contains("image"), "{shown}");
    assert!(!shown.contains("body"), "{shown}");
}
