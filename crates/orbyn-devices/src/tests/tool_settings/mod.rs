//! The Device tools drawer tests. Every platform command is the shared fake Node
//! program: files beside it decide each answer and remember each write, so no real
//! adb or simctl runs.

use orbyn_contracts::{
    AppearanceMode, DeviceToolChange, DeviceToolsState, PermissionDecision, PushRequest,
    ToolControl,
};
use serde_json::Value;

use super::*;
use crate::test_support::Fake;

const ANDROID: &str = "android:Pixel_8";
const IOS: &str = "ios:UDID-1";
const APP: &str = "com.example.app";
const PUSH_PAYLOAD: &str = r#"{"aps":{"alert":{"title":"Order shipped","body":"Arrives Friday"}}}"#;

fn call_args(call: &Value) -> Vec<&str> {
    call["args"]
        .as_array()
        .expect("the fake tool logs an argv array")
        .iter()
        .map(|arg| arg.as_str().expect("argv entries are strings"))
        .collect()
}

fn logged(fake: &Fake) -> Vec<Vec<String>> {
    fake.calls()
        .into_iter()
        .map(|call| call_args(&call).into_iter().map(str::to_owned).collect())
        .collect()
}

fn ran(fake: &Fake, expected: &[&str]) -> bool {
    fake.calls().into_iter().any(|call| {
        let args = call_args(&call);
        args.len() == expected.len() && args.into_iter().eq(expected.iter().copied())
    })
}

fn expect_ran(fake: &Fake, expected: &[&str]) {
    assert!(
        ran(fake, expected),
        "expected {expected:?} in {:#?}",
        logged(fake)
    );
}

/// One `simctl listapps` document with the given user bundle ids.
fn listapps(ids: &[&str]) -> String {
    let mut text = String::from(
        "{\n    \"com.apple.Preferences\" = {\n        ApplicationType = System;\n    };\n",
    );
    for id in ids {
        text.push_str(&format!(
            "    \"{id}\" = {{\n        ApplicationType = User;\n        Bundle = \"{id}\";\n    }};\n"
        ));
    }
    text.push_str("}\n");
    text
}

fn pm_apps(ids: &[&str]) -> String {
    let mut text = String::new();
    for id in ids {
        text.push_str(&format!("package:{id}\n"));
    }
    text
}

fn set_apps(fake: &Fake) {
    fake.set("ios_apps", listapps(&[APP]));
    fake.set("android_apps", pm_apps(&[APP]));
}

fn push_call(fake: &Fake) -> Vec<String> {
    logged(fake)
        .into_iter()
        .find(|argv| argv.len() >= 2 && argv[0] == "simctl" && argv[1] == "push")
        .unwrap_or_else(|| panic!("no simctl push in {:#?}", logged(fake)))
}

async fn assert_invalid(fake: &Fake, devices: &Devices, id: &str, change: DeviceToolChange) {
    fake.clear_calls();
    let error = devices.change_tool(id, change).await.unwrap_err();
    assert_eq!(error.code(), "invalid_action", "{error:?}");
    assert_eq!(error.status(), 400, "{error:?}");
    assert_eq!(error.public_message(), INVALID_ACTION_MESSAGE);
    assert!(
        fake.calls().is_empty(),
        "a refused change ran a tool: {:#?}",
        logged(fake)
    );
}

async fn assert_unsupported(fake: &Fake, devices: &Devices, id: &str, change: DeviceToolChange) {
    fake.clear_calls();
    let error = devices.change_tool(id, change).await.unwrap_err();
    assert_eq!(error.code(), "action_unsupported", "{error:?}");
    assert_eq!(error.status(), 422, "{error:?}");
    assert_eq!(error.public_message(), ACTION_UNSUPPORTED_MESSAGE);
    assert!(
        fake.calls().is_empty(),
        "an unsupported change ran a tool: {:#?}",
        logged(fake)
    );
}

async fn assert_push_invalid(fake: &Fake, devices: &Devices, request: PushRequest) {
    fake.clear_calls();
    let error = devices.push(IOS, request).await.unwrap_err();
    assert_eq!(error.code(), "invalid_action", "{error:?}");
    assert_eq!(error.status(), 400, "{error:?}");
    assert_eq!(error.public_message(), INVALID_ACTION_MESSAGE);
    assert!(
        fake.calls().is_empty(),
        "a refused push ran a tool: {:#?}",
        logged(fake)
    );
}

// State reads.

#[tokio::test]
async fn ios_state_reads_every_field_and_hides_reduce_motion() {
    let fake = Fake::new();
    fake.set("ui_appearance", "dark");
    fake.set("ui_increase_contrast", "enabled");
    fake.set("ui_content_size", "extra-extra-large");
    fake.set(
        "ios_apps",
        listapps(&["com.example.app", "com.orbyn.preview"]),
    );
    let state = fake.devices().tools_state(IOS).await.unwrap();
    assert_eq!(
        state.controls,
        vec![
            ToolControl::Appearance,
            ToolControl::IncreaseContrast,
            ToolControl::TextSize,
            ToolControl::Location,
            ToolControl::Permissions,
            ToolControl::Push,
        ]
    );
    assert_eq!(state.appearance.mode, Some(AppearanceMode::Dark));
    assert_eq!(state.appearance.increase_contrast, Some(true));
    assert_eq!(state.appearance.reduce_motion, None);
    assert_eq!(state.text.step, 6);
    assert_eq!(state.text.name, "Extra large");
    assert_eq!(state.text.bold, None);
    assert_eq!(state.location.place, None);
    assert_eq!(state.location.latitude, None);
    assert_eq!(state.location.longitude, None);
    assert_eq!(
        state.location.places,
        vec![
            "Cupertino".to_owned(),
            "San Francisco".to_owned(),
            "London".to_owned(),
            "Tokyo".to_owned(),
            "Sydney".to_owned(),
        ]
    );
    // Both user apps, every fixed iOS row, in app-id order.
    assert_eq!(state.permissions.len(), 2 * 8);
    assert!(
        state
            .permissions
            .iter()
            .all(|row| row.asked_once.is_none() && row.decision.is_none())
    );
    assert_eq!(state.permissions[0].app, APP);
    assert_eq!(state.permissions[0].id, "photos");
    assert_eq!(state.permissions[0].name, "Photos");
    assert_eq!(state.permissions[8].app, "com.orbyn.preview");
    assert_eq!(
        state.push.apps,
        vec!["com.example.app".to_owned(), "com.orbyn.preview".to_owned()]
    );
}

#[tokio::test]
async fn android_state_reads_every_field_and_lists_reduce_motion() {
    let fake = Fake::new();
    fake.set("uimode_night", "yes");
    fake.set("high_contrast", "1");
    fake.set("animator_scale", "0");
    fake.set("font_scale", "1.1");
    fake.set("android_apps", pm_apps(&[APP]));
    let state = fake.devices().tools_state(ANDROID).await.unwrap();
    assert_eq!(
        state.controls,
        vec![
            ToolControl::Appearance,
            ToolControl::IncreaseContrast,
            ToolControl::ReduceMotion,
            ToolControl::TextSize,
            ToolControl::Location,
            ToolControl::Permissions,
        ]
    );
    assert_eq!(state.appearance.mode, Some(AppearanceMode::Dark));
    assert_eq!(state.appearance.increase_contrast, Some(true));
    assert_eq!(state.appearance.reduce_motion, Some(true));
    assert_eq!(state.text.step, 4);
    assert_eq!(state.text.name, "Large");
    assert_eq!(state.text.bold, None);
    assert_eq!(state.permissions.len(), 7);
    assert_eq!(state.permissions[0].app, APP);
    assert_eq!(state.permissions[0].id, "camera");
    assert_eq!(state.permissions[0].name, "Camera");
    assert_eq!(
        state
            .permissions
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        [
            "camera",
            "microphone",
            "location",
            "contacts",
            "calendar",
            "photos",
            "notifications"
        ]
    );
    assert!(state.push.apps.is_empty());
}

/// One `dumpsys package` document whose runtime-permission block holds `rows`.
fn dumpsys(rows: &[&str]) -> String {
    let mut text = String::from(
        "Packages:\n  Package [com.example.app] (1):\n    install permissions:\n      android.permission.INTERNET: granted=true\n    User 0: installed=true\n      runtime permissions:\n",
    );
    for row in rows {
        text.push_str(&format!("        {row}\n"));
    }
    text.push_str("    Shared libraries:\n      android.permission.RECORD_AUDIO: granted=true\n");
    text
}

fn decision(state: &DeviceToolsState, app: &str, id: &str) -> Option<PermissionDecision> {
    state
        .permissions
        .iter()
        .find(|row| row.app == app && row.id == id)
        .unwrap_or_else(|| panic!("no {id} row for {app}"))
        .decision
}

#[tokio::test]
async fn android_permission_rows_read_their_runtime_decision_from_dumpsys() {
    let fake = Fake::new();
    fake.set("android_apps", pm_apps(&[APP, "com.orbyn.preview"]));
    let state = fake.devices().tools_state(ANDROID).await.unwrap();
    // The default dump: camera granted, contacts denied, notifications granted.
    assert_eq!(
        decision(&state, APP, "camera"),
        Some(PermissionDecision::Grant)
    );
    assert_eq!(
        decision(&state, APP, "contacts"),
        Some(PermissionDecision::Revoke)
    );
    assert_eq!(
        decision(&state, APP, "notifications"),
        Some(PermissionDecision::Grant)
    );
    // Not in the runtime block (the RECORD_AUDIO line sits in another section): unknown.
    assert_eq!(decision(&state, APP, "microphone"), None);
    assert_eq!(decision(&state, APP, "location"), None);
    assert!(state.permissions.iter().all(|row| row.asked_once.is_none()));
    // Each app is read on its own, with its own package id as the last argument.
    expect_ran(
        &fake,
        &["-s", "emulator-5554", "shell", "dumpsys", "package", APP],
    );
    expect_ran(
        &fake,
        &[
            "-s",
            "emulator-5554",
            "shell",
            "dumpsys",
            "package",
            "com.orbyn.preview",
        ],
    );
    fake.set(
        "dumpsys_package_com.orbyn.preview",
        dumpsys(&["android.permission.CAMERA: granted=false, flags=[ ]"]),
    );
    let state = fake.devices().tools_state(ANDROID).await.unwrap();
    assert_eq!(
        decision(&state, "com.orbyn.preview", "camera"),
        Some(PermissionDecision::Revoke)
    );
    assert_eq!(
        decision(&state, APP, "camera"),
        Some(PermissionDecision::Grant)
    );
}

#[tokio::test]
async fn android_decisions_come_from_user_zero_whatever_the_block_order() {
    let fake = Fake::new();
    let user = |n: u32, rows: &str| {
        format!("    User {n}: installed=true\n      runtime permissions:\n{rows}")
    };
    let zero = "        android.permission.CAMERA: granted=true\n";
    let ten = "        android.permission.CAMERA: granted=false\n        android.permission.READ_CONTACTS: granted=true\n";
    for text in [
        format!("Packages:\n{}{}", user(0, zero), user(10, ten)),
        format!("Packages:\n{}{}", user(10, ten), user(0, zero)),
    ] {
        fake.set("dumpsys_package", text);
        let state = fake.devices().tools_state(ANDROID).await.unwrap();
        assert_eq!(
            decision(&state, APP, "camera"),
            Some(PermissionDecision::Grant)
        );
        // Only user 10 decided contacts, and the writes never act on user 10.
        assert_eq!(decision(&state, APP, "contacts"), None);
    }
}

#[tokio::test]
async fn hung_permission_reads_share_one_action_timeout() {
    let fake = Fake::new();
    fake.set(
        "android_apps",
        pm_apps(&[APP, "com.orbyn.preview", "com.b.c"]),
    );
    fake.set("dumpsys_package_timeout", 1);
    let devices = fake.devices_with(fake.all_tools(), Fake::hung_action_timeouts());
    let state = devices.tools_state(ANDROID).await.unwrap();
    assert!(state.permissions.iter().all(|row| row.decision.is_none()));
    // The first read used the whole budget; the other apps were not read.
    let reads = fake
        .calls()
        .iter()
        .filter(|call| {
            call["args"].as_array().is_some_and(|args| {
                args.iter().any(|arg| arg == "dumpsys") && args.iter().any(|arg| arg == "package")
            })
        })
        .count();
    assert_eq!(reads, 1);
}

#[tokio::test]
async fn an_unparseable_or_failed_dumpsys_leaves_the_android_decisions_unknown() {
    let fake = Fake::new();
    let devices = fake.devices();
    for text in [
        "",
        "Unable to find package: com.example.app",
        "runtime permissions:\n  android.permission.CAMERA: granted=maybe",
        "runtime permissions:\n  android.permission.CAMERA granted=true",
    ] {
        fake.set("dumpsys_package", text);
        let state = devices.tools_state(ANDROID).await.unwrap();
        assert_eq!(state.permissions.len(), 14, "{text}");
        assert!(
            state.permissions.iter().all(|row| row.decision.is_none()),
            "{text}: {:#?}",
            state.permissions
        );
    }
    fake.set("dumpsys_package", "");
    fake.set("read_exit", 2);
    let state = devices.tools_state(ANDROID).await.unwrap();
    assert!(state.permissions.iter().all(|row| row.decision.is_none()));
}

#[tokio::test]
async fn unreadable_fields_are_none_and_text_answers_default() {
    let fake = Fake::new();
    fake.set("ui_appearance", "purple");
    fake.set("ui_increase_contrast", "maybe");
    fake.set("ui_content_size", "gigantic");
    fake.set("ios_apps", "not a plist");
    let state = fake.devices().tools_state(IOS).await.unwrap();
    assert_eq!(state.appearance.mode, None);
    assert_eq!(state.appearance.increase_contrast, None);
    assert_eq!(state.appearance.reduce_motion, None);
    assert_eq!(state.text.step, 4);
    assert_eq!(state.text.name, "Large (Default)");
    assert_eq!(state.text.bold, None);
    assert!(state.permissions.is_empty());
    assert!(state.push.apps.is_empty());
}

#[tokio::test]
async fn a_failed_read_leaves_fields_unknown_without_an_error() {
    let fake = Fake::new();
    fake.set("read_exit", 2);
    let devices = fake.devices();
    for platform in [ANDROID, IOS] {
        let state = devices.tools_state(platform).await.unwrap();
        assert_eq!(state.appearance.mode, None, "{platform}");
        assert_eq!(state.appearance.increase_contrast, None, "{platform}");
        assert_eq!(state.appearance.reduce_motion, None, "{platform}");
        let (step, name) = if platform == IOS {
            (4, "Large (Default)")
        } else {
            (3, "Default")
        };
        assert_eq!(state.text.step, step, "{platform}");
        assert_eq!(state.text.name, name, "{platform}");
        assert_eq!(state.location.place, None, "{platform}");
        assert!(state.permissions.is_empty(), "{platform}");
        assert!(state.push.apps.is_empty(), "{platform}");
    }
}

#[tokio::test]
async fn android_reduce_motion_reads_zero_as_on_and_anything_else_as_off() {
    let fake = Fake::new();
    let devices = fake.devices();
    for (value, expected) in [
        ("0", Some(true)),
        ("0.0", Some(true)),
        ("1.0", Some(false)),
        ("0.5", Some(false)),
        ("null", Some(false)),
        ("not a number", None),
    ] {
        fake.set("animator_scale", value);
        let state = devices.tools_state(ANDROID).await.unwrap();
        assert_eq!(state.appearance.reduce_motion, expected, "{value}");
    }
}

#[tokio::test]
async fn a_missing_high_contrast_value_reads_as_off() {
    let fake = Fake::new();
    fake.set("high_contrast", "null");
    let devices = fake.devices();
    let state = devices.tools_state(ANDROID).await.unwrap();
    assert_eq!(state.appearance.increase_contrast, Some(false));
    fake.set("high_contrast", "1");
    let state = devices.tools_state(ANDROID).await.unwrap();
    assert_eq!(state.appearance.increase_contrast, Some(true));
}

// Text size.

#[tokio::test]
async fn android_font_scale_picks_nearest_step_and_falls_back_on_unreadable() {
    let fake = Fake::new();
    let devices = fake.devices();
    // The nearest step wins; a tie goes to the lower step; unreadable values fall back to default.
    for (value, step) in [("1.04", 3), ("1.07", 4), ("2.5", 12), ("not a number", 3)] {
        fake.set("font_scale", value);
        let state = devices.tools_state(ANDROID).await.unwrap();
        assert_eq!(state.text.step, step, "{value}");
    }
}

#[tokio::test]
async fn ios_content_size_reads_back_in_the_casing_simctl_prints() {
    let fake = Fake::new();
    let devices = fake.devices();
    // A real `xcrun simctl ui <udid> content_size` capitalises the two smallest.
    let printed = [
        "extra-Small",
        "Small",
        "medium",
        "large",
        "extra-large",
        "extra-extra-large",
        "extra-extra-extra-large",
        "accessibility-medium",
        "accessibility-large",
        "accessibility-extra-large",
        "accessibility-extra-extra-large",
        "accessibility-extra-extra-extra-large",
    ];
    for (index, category) in printed.into_iter().enumerate() {
        fake.set("ui_content_size", category);
        let state = devices.tools_state(IOS).await.unwrap();
        assert_eq!(state.text.step, index as u8 + 1, "{category}");
    }
}

mod errors;
mod writes;
