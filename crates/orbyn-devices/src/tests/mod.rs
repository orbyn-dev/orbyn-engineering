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

use super::*;
use crate::test_support::{Fake, fake_png};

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

mod actions;
mod actions_input;
mod android_start;
mod elements;
mod errors;
mod frames;
mod list;
mod start;
mod state;
mod tool_settings;
mod versions;
