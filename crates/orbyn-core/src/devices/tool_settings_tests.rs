//! The Device tools drawer tests. Every platform command is the shared fake Node
//! program: files beside it decide each answer and remember each write, so no real
//! adb or simctl runs.

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    AppearanceMode, DevicePlatform, DeviceToolChange, DeviceToolsState, PermissionDecision,
    PushRequest, ToolControl,
};
use serde_json::Value;

use super::test_support::Fake;
use super::*;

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
async fn the_android_font_scale_table_reads_back_to_its_own_steps_and_names() {
    let fake = Fake::new();
    let devices = fake.devices();
    let scales = [
        "0.85", "0.92", "1.0", "1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "1.7", "1.85", "2.0",
    ];
    let names = [
        "Extra small",
        "Small",
        "Default",
        "Large",
        "Larger",
        "Extra large",
        "2X large",
        "Accessibility 1",
        "Accessibility 2",
        "Accessibility 3",
        "Accessibility 4",
        "Accessibility 5",
    ];
    for (index, (scale, name)) in scales.into_iter().zip(names).enumerate() {
        fake.set("font_scale", scale);
        let state = devices.tools_state(ANDROID).await.unwrap();
        assert_eq!(state.text.step, index as u8 + 1, "{scale}");
        assert_eq!(state.text.name, name, "{scale}");
    }
    // The nearest step wins; a tie goes to the lower step.
    for (value, step) in [("1.04", 3), ("1.07", 4), ("2.5", 12), ("not a number", 3)] {
        fake.set("font_scale", value);
        let state = devices.tools_state(ANDROID).await.unwrap();
        assert_eq!(state.text.step, step, "{value}");
    }
}

const IOS_CATEGORIES: [&str; 12] = [
    "extra-small",
    "small",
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

#[tokio::test]
async fn ios_content_size_reads_back_to_its_own_step() {
    let fake = Fake::new();
    let devices = fake.devices();
    for (index, category) in IOS_CATEGORIES.into_iter().enumerate() {
        fake.set("ui_content_size", category);
        let state = devices.tools_state(IOS).await.unwrap();
        assert_eq!(state.text.step, index as u8 + 1, "{category}");
    }
    fake.set("ui_content_size", "gigantic");
    // Unreadable: the platform's own default, step 4 "Large (Default)".
    let state = devices.tools_state(IOS).await.unwrap();
    assert_eq!(
        (state.text.step, state.text.name.as_str()),
        (4, "Large (Default)")
    );
}

#[tokio::test]
async fn ios_names_step_3_medium_and_step_4_the_default() {
    let fake = Fake::new();
    let devices = fake.devices();
    for (category, name) in [("medium", "Medium"), ("large", "Large (Default)")] {
        fake.set("ui_content_size", category);
        assert_eq!(devices.tools_state(IOS).await.unwrap().text.name, name);
    }
    fake.set("font_scale", "1.0");
    assert_eq!(
        devices.tools_state(ANDROID).await.unwrap().text.name,
        "Default"
    );
    fake.set("font_scale", "1.1");
    assert_eq!(
        devices.tools_state(ANDROID).await.unwrap().text.name,
        "Large"
    );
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

#[tokio::test]
async fn every_ios_text_step_writes_and_reads_back_its_own_category() {
    let fake = Fake::new();
    set_apps(&fake);
    let devices = fake.devices();
    for (index, category) in IOS_CATEGORIES.into_iter().enumerate() {
        let step = index as u8 + 1;
        let state = devices
            .change_tool(IOS, DeviceToolChange::TextSize { step })
            .await
            .unwrap();
        assert_eq!(state.text.step, step, "{category}");
        assert_eq!(
            std::fs::read_to_string(fake.dir.path().join("ui_content_size")).unwrap(),
            category,
            "step {step}"
        );
    }
    expect_ran(
        &fake,
        &[
            "simctl",
            "ui",
            "UDID-1",
            "content_size",
            "accessibility-extra-extra-extra-large",
        ],
    );
}

// Changes.

#[tokio::test]
async fn every_ios_change_writes_its_argv_and_reads_back() {
    let fake = Fake::new();
    set_apps(&fake);
    let devices = fake.devices();

    let state = devices
        .change_tool(
            IOS,
            DeviceToolChange::Appearance {
                mode: AppearanceMode::Dark,
            },
        )
        .await
        .unwrap();
    assert_eq!(state.appearance.mode, Some(AppearanceMode::Dark));
    expect_ran(&fake, &["simctl", "ui", "UDID-1", "appearance", "dark"]);

    let state = devices
        .change_tool(IOS, DeviceToolChange::IncreaseContrast { on: true })
        .await
        .unwrap();
    assert_eq!(state.appearance.increase_contrast, Some(true));
    expect_ran(
        &fake,
        &["simctl", "ui", "UDID-1", "increase_contrast", "enabled"],
    );

    let state = devices
        .change_tool(IOS, DeviceToolChange::TextSize { step: 7 })
        .await
        .unwrap();
    assert_eq!(state.text.step, 7);
    assert_eq!(state.text.name, "2X large");
    expect_ran(
        &fake,
        &[
            "simctl",
            "ui",
            "UDID-1",
            "content_size",
            "extra-extra-extra-large",
        ],
    );

    let state = devices
        .change_tool(
            IOS,
            DeviceToolChange::Location {
                place: Some("Tokyo".to_owned()),
                latitude: None,
                longitude: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(state.location.place.as_deref(), Some("Tokyo"));
    assert_eq!(state.location.latitude, None);
    assert_eq!(state.location.longitude, None);
    expect_ran(
        &fake,
        &["simctl", "location", "UDID-1", "set", "35.6762,139.6503"],
    );

    let state = devices
        .change_tool(
            IOS,
            DeviceToolChange::Location {
                place: None,
                latitude: Some(51.5),
                longitude: Some(-0.125),
            },
        )
        .await
        .unwrap();
    assert_eq!(state.location.place, None);
    assert_eq!(state.location.latitude, Some(51.5));
    assert_eq!(state.location.longitude, Some(-0.125));
    expect_ran(
        &fake,
        &["simctl", "location", "UDID-1", "set", "51.5,-0.125"],
    );

    let state = devices
        .change_tool(
            IOS,
            DeviceToolChange::Permission {
                app: APP.to_owned(),
                id: "photos".to_owned(),
                decision: PermissionDecision::Grant,
            },
        )
        .await
        .unwrap();
    assert!(
        state
            .permissions
            .iter()
            .any(|row| row.id == "photos" && row.app == APP)
    );
    expect_ran(
        &fake,
        &["simctl", "privacy", "UDID-1", "grant", "photos", APP],
    );

    let _ = devices
        .change_tool(
            IOS,
            DeviceToolChange::Permission {
                app: APP.to_owned(),
                id: "contacts".to_owned(),
                decision: PermissionDecision::Revoke,
            },
        )
        .await
        .unwrap();
    expect_ran(
        &fake,
        &["simctl", "privacy", "UDID-1", "revoke", "contacts", APP],
    );

    let _ = devices
        .change_tool(
            IOS,
            DeviceToolChange::Permission {
                app: APP.to_owned(),
                id: "calendar".to_owned(),
                decision: PermissionDecision::Reset,
            },
        )
        .await
        .unwrap();
    expect_ran(
        &fake,
        &["simctl", "privacy", "UDID-1", "reset", "calendar", APP],
    );

    let state = devices
        .change_tool(
            IOS,
            DeviceToolChange::Location {
                place: None,
                latitude: None,
                longitude: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(state.location.place, None);
    assert_eq!(state.location.latitude, None);
    assert_eq!(state.location.longitude, None);
    expect_ran(&fake, &["simctl", "location", "UDID-1", "clear"]);
}

#[tokio::test]
async fn every_android_change_writes_its_argv_and_reads_back() {
    let fake = Fake::new();
    set_apps(&fake);
    let devices = fake.devices();

    let state = devices
        .change_tool(
            ANDROID,
            DeviceToolChange::Appearance {
                mode: AppearanceMode::Dark,
            },
        )
        .await
        .unwrap();
    assert_eq!(state.appearance.mode, Some(AppearanceMode::Dark));
    expect_ran(
        &fake,
        &[
            "-s",
            "emulator-5554",
            "shell",
            "cmd",
            "uimode",
            "night",
            "yes",
        ],
    );

    let state = devices
        .change_tool(ANDROID, DeviceToolChange::IncreaseContrast { on: true })
        .await
        .unwrap();
    assert_eq!(state.appearance.increase_contrast, Some(true));
    expect_ran(
        &fake,
        &[
            "-s",
            "emulator-5554",
            "shell",
            "settings",
            "put",
            "secure",
            "high_text_contrast_enabled",
            "1",
        ],
    );

    let state = devices
        .change_tool(ANDROID, DeviceToolChange::ReduceMotion { on: true })
        .await
        .unwrap();
    assert_eq!(state.appearance.reduce_motion, Some(true));
    expect_ran(
        &fake,
        &[
            "-s",
            "emulator-5554",
            "shell",
            "settings",
            "put",
            "global",
            "animator_duration_scale",
            "0",
        ],
    );

    let state = devices
        .change_tool(ANDROID, DeviceToolChange::TextSize { step: 12 })
        .await
        .unwrap();
    assert_eq!(state.text.step, 12);
    assert_eq!(state.text.name, "Accessibility 5");
    expect_ran(
        &fake,
        &[
            "-s",
            "emulator-5554",
            "shell",
            "settings",
            "put",
            "system",
            "font_scale",
            "2.0",
        ],
    );

    let state = devices
        .change_tool(
            ANDROID,
            DeviceToolChange::Location {
                place: Some("London".to_owned()),
                latitude: None,
                longitude: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(state.location.place.as_deref(), Some("London"));
    assert_eq!(state.location.latitude, None);
    assert_eq!(state.location.longitude, None);
    expect_ran(
        &fake,
        &[
            "-s",
            "emulator-5554",
            "emu",
            "geo",
            "fix",
            "-0.1278",
            "51.5074",
        ],
    );

    let state = devices
        .change_tool(
            ANDROID,
            DeviceToolChange::Location {
                place: None,
                latitude: Some(1.5),
                longitude: Some(2.5),
            },
        )
        .await
        .unwrap();
    assert_eq!(state.location.place, None);
    assert_eq!(state.location.latitude, Some(1.5));
    assert_eq!(state.location.longitude, Some(2.5));
    expect_ran(
        &fake,
        &["-s", "emulator-5554", "emu", "geo", "fix", "2.5", "1.5"],
    );

    let _ = devices
        .change_tool(
            ANDROID,
            DeviceToolChange::Permission {
                app: APP.to_owned(),
                id: "camera".to_owned(),
                decision: PermissionDecision::Grant,
            },
        )
        .await
        .unwrap();
    expect_ran(
        &fake,
        &[
            "-s",
            "emulator-5554",
            "shell",
            "pm",
            "grant",
            APP,
            "android.permission.CAMERA",
        ],
    );

    let _ = devices
        .change_tool(
            ANDROID,
            DeviceToolChange::Permission {
                app: APP.to_owned(),
                id: "microphone".to_owned(),
                decision: PermissionDecision::Revoke,
            },
        )
        .await
        .unwrap();
    expect_ran(
        &fake,
        &[
            "-s",
            "emulator-5554",
            "shell",
            "pm",
            "revoke",
            APP,
            "android.permission.RECORD_AUDIO",
        ],
    );
}

#[tokio::test]
async fn a_permission_for_an_app_the_device_did_not_report_is_invalid() {
    let fake = Fake::new();
    fake.set("ios_apps", listapps(&["com.other.app"]));
    fake.set("android_apps", pm_apps(&["com.other.app"]));
    let devices = fake.devices();
    for (id, permission) in [(ANDROID, "camera"), (IOS, "photos")] {
        fake.clear_calls();
        let error = devices
            .change_tool(
                id,
                DeviceToolChange::Permission {
                    app: APP.to_owned(),
                    id: permission.to_owned(),
                    decision: PermissionDecision::Grant,
                },
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), "invalid_action", "{id}");
        assert_eq!(error.status(), 400);
        let ran_a_change = logged(&fake).iter().any(|argv| {
            argv.iter().any(|arg| arg.as_str() == "privacy")
                || (argv.iter().any(|arg| arg.as_str() == "pm")
                    && argv
                        .iter()
                        .any(|arg| arg.as_str() == "grant" || arg.as_str() == "revoke"))
        });
        assert!(
            !ran_a_change,
            "a refused permission ran a change: {:#?}",
            logged(&fake)
        );
    }
}

#[tokio::test]
async fn every_ios_permission_id_uses_its_fixed_service() {
    let fake = Fake::new();
    set_apps(&fake);
    let devices = fake.devices();
    let services = [
        "photos",
        "contacts",
        "calendar",
        "location",
        "microphone",
        "reminders",
        "media-library",
        "motion",
    ];
    for service in services {
        fake.clear_calls();
        devices
            .change_tool(
                IOS,
                DeviceToolChange::Permission {
                    app: APP.to_owned(),
                    id: service.to_owned(),
                    decision: PermissionDecision::Grant,
                },
            )
            .await
            .unwrap();
        expect_ran(
            &fake,
            &["simctl", "privacy", "UDID-1", "grant", service, APP],
        );
    }
}

#[tokio::test]
async fn every_android_permission_id_uses_its_fixed_permission() {
    let fake = Fake::new();
    set_apps(&fake);
    let devices = fake.devices();
    let permissions = [
        ("camera", "android.permission.CAMERA"),
        ("microphone", "android.permission.RECORD_AUDIO"),
        ("location", "android.permission.ACCESS_FINE_LOCATION"),
        ("contacts", "android.permission.READ_CONTACTS"),
        ("calendar", "android.permission.READ_CALENDAR"),
        ("photos", "android.permission.READ_MEDIA_IMAGES"),
        ("notifications", "android.permission.POST_NOTIFICATIONS"),
    ];
    for (id, target) in permissions {
        fake.clear_calls();
        devices
            .change_tool(
                ANDROID,
                DeviceToolChange::Permission {
                    app: APP.to_owned(),
                    id: id.to_owned(),
                    decision: PermissionDecision::Grant,
                },
            )
            .await
            .unwrap();
        expect_ran(
            &fake,
            &["-s", "emulator-5554", "shell", "pm", "grant", APP, target],
        );
    }
}

// Refusals.

#[tokio::test]
async fn invalid_changes_are_four_hundred_and_run_no_tool() {
    let fake = Fake::new();
    let devices = fake.devices();
    for platform in [ANDROID, IOS] {
        for step in [0, 13] {
            assert_invalid(
                &fake,
                &devices,
                platform,
                DeviceToolChange::TextSize { step },
            )
            .await;
        }
        for (place, latitude, longitude) in [
            (Some("Berlin".to_owned()), None, None),
            (Some("Tokyo".to_owned()), Some(1.0), None),
            (None, Some(1.0), None),
            (None, None, Some(1.0)),
            (None, Some(91.0), Some(0.0)),
            (None, Some(-91.0), Some(0.0)),
            (None, Some(0.0), Some(181.0)),
            (None, Some(0.0), Some(-181.0)),
            (None, Some(f64::NAN), Some(0.0)),
            (None, Some(0.0), Some(f64::INFINITY)),
        ] {
            assert_invalid(
                &fake,
                &devices,
                platform,
                DeviceToolChange::Location {
                    place,
                    latitude,
                    longitude,
                },
            )
            .await;
        }
        for app in [
            "$(touch pwned)".to_owned(),
            String::new(),
            "a".repeat(156),
            "com.example app".to_owned(),
        ] {
            assert_invalid(
                &fake,
                &devices,
                platform,
                DeviceToolChange::Permission {
                    app,
                    id: "camera".to_owned(),
                    decision: PermissionDecision::Grant,
                },
            )
            .await;
        }
        assert_invalid(
            &fake,
            &devices,
            platform,
            DeviceToolChange::Permission {
                app: APP.to_owned(),
                id: "not-a-permission".to_owned(),
                decision: PermissionDecision::Grant,
            },
        )
        .await;
    }
}

#[tokio::test]
async fn unsupported_changes_are_four_hundred_twenty_two_and_run_no_tool() {
    let fake = Fake::new();
    let devices = fake.devices();
    for (platform, change) in [
        (IOS, DeviceToolChange::ReduceMotion { on: true }),
        (IOS, DeviceToolChange::Bold { on: true }),
        (ANDROID, DeviceToolChange::Bold { on: false }),
        (
            ANDROID,
            DeviceToolChange::Location {
                place: None,
                latitude: None,
                longitude: None,
            },
        ),
        (
            ANDROID,
            DeviceToolChange::Permission {
                app: APP.to_owned(),
                id: "camera".to_owned(),
                decision: PermissionDecision::Reset,
            },
        ),
    ] {
        assert_unsupported(&fake, &devices, platform, change).await;
    }
    fake.clear_calls();
    let error = devices
        .push(
            ANDROID,
            PushRequest {
                app: APP.to_owned(),
                payload: PUSH_PAYLOAD.to_owned(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "action_unsupported");
    assert_eq!(error.status(), 422);
    assert_eq!(error.public_message(), ACTION_UNSUPPORTED_MESSAGE);
    assert!(fake.calls().is_empty(), "an Android push ran a tool");
}

#[tokio::test]
async fn invalid_push_requests_are_four_hundred_and_run_no_tool() {
    let fake = Fake::new();
    let devices = fake.devices();
    let over_cap = format!("{}{}", "{\"aps\":{}}", " ".repeat(4000));
    for payload in [
        "{".to_owned(),
        "[]".to_owned(),
        r#"{"aps":1}"#.to_owned(),
        r#"{"alert":{}}"#.to_owned(),
        over_cap,
    ] {
        assert_push_invalid(
            &fake,
            &devices,
            PushRequest {
                app: APP.to_owned(),
                payload,
            },
        )
        .await;
    }
    for app in [
        "-x", "--foo", "--help", "-s", ".hidden", "nodot", "a..b", "a.", "-x.y", "a.-b",
    ] {
        assert_push_invalid(
            &fake,
            &devices,
            PushRequest {
                app: app.to_owned(),
                payload: PUSH_PAYLOAD.to_owned(),
            },
        )
        .await;
        assert_invalid(
            &fake,
            &devices,
            ANDROID,
            DeviceToolChange::Permission {
                app: app.to_owned(),
                id: "camera".to_owned(),
                decision: PermissionDecision::Grant,
            },
        )
        .await;
    }
    assert_push_invalid(
        &fake,
        &devices,
        PushRequest {
            app: "$(touch pwned)".to_owned(),
            payload: PUSH_PAYLOAD.to_owned(),
        },
    )
    .await;
}

#[tokio::test]
async fn a_second_change_while_one_hangs_is_device_busy() {
    let fake = Fake::new();
    fake.hold_actions();
    let devices = Arc::new(fake.devices());
    let first = {
        let devices = devices.clone();
        tokio::spawn(async move {
            devices
                .change_tool(
                    ANDROID,
                    DeviceToolChange::Appearance {
                        mode: AppearanceMode::Dark,
                    },
                )
                .await
        })
    };
    fake.wait_for_action().await;
    let error = devices
        .change_tool(ANDROID, DeviceToolChange::IncreaseContrast { on: true })
        .await
        .unwrap_err();
    assert_eq!(error.code(), "device_busy");
    assert_eq!(error.status(), 409);
    assert_eq!(error.public_message(), DEVICE_BUSY_MESSAGE);
    fake.release_actions();
    first.await.unwrap().unwrap();
    // The slot is released once the first change reads back.
    devices
        .change_tool(ANDROID, DeviceToolChange::IncreaseContrast { on: true })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_shutdown_device_is_device_not_booted_for_reads_and_writes() {
    let fake = Fake::new();
    fake.set("booted", 0);
    fake.set("ios_booted", 0);
    let devices = fake.devices();
    for (id, change) in [
        (
            ANDROID,
            DeviceToolChange::Appearance {
                mode: AppearanceMode::Dark,
            },
        ),
        (IOS, DeviceToolChange::IncreaseContrast { on: true }),
    ] {
        let error = devices.tools_state(id).await.unwrap_err();
        assert_eq!(error.code(), "device_not_booted", "{id}");
        assert_eq!(error.status(), 409);
        assert_eq!(error.public_message(), DEVICE_NOT_BOOTED_MESSAGE);
        let error = devices.change_tool(id, change).await.unwrap_err();
        assert_eq!(error.code(), "device_not_booted", "{id}");
        assert_eq!(error.public_message(), DEVICE_NOT_BOOTED_MESSAGE);
    }
    assert!(!fake.called("adb", "uimode"));
    assert!(!fake.called("xcrun", "increase_contrast"));
}

#[tokio::test]
async fn a_write_queued_behind_a_boot_sees_the_device_booted_once_it_has_the_slot() {
    let fake = Fake::new();
    fake.set("booted", 0);
    let devices = Arc::new(fake.devices());
    let reference = DeviceRef::parse(ANDROID).unwrap();
    let (_, tool_id) = devices.resolve_tool_device(&reference).await.unwrap();
    // The boot holds the slot while the device still lists as shut down.
    let boot = devices.try_busy(&tool_id).unwrap();
    let write = {
        let devices = devices.clone();
        tokio::spawn(async move {
            devices
                .change_tool(
                    ANDROID,
                    DeviceToolChange::Appearance {
                        mode: AppearanceMode::Dark,
                    },
                )
                .await
        })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while devices.writers.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the write never queued");
    fake.set("booted", 1);
    drop(boot);
    let state = write.await.unwrap().unwrap();
    assert_eq!(state.appearance.mode, Some(AppearanceMode::Dark));
}

#[tokio::test]
async fn a_failed_tool_is_tool_failed_with_fixed_copy_and_no_tool_text() {
    let fake = Fake::new();
    fake.set("action_exit", 2);
    let error = fake
        .devices()
        .change_tool(
            ANDROID,
            DeviceToolChange::Appearance {
                mode: AppearanceMode::Dark,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_failed");
    assert_eq!(error.status(), 502);
    assert_eq!(error.public_message(), TOOL_FAILED_MESSAGE);
    assert!(!error.public_message().contains("tool refused"));
    assert!(!format!("{error:?}").contains("tool refused"));
}

#[tokio::test]
async fn a_hung_tool_is_tool_timeout() {
    let fake = Fake::new();
    fake.set("action_timeout", 1);
    // Only the action is meant to time out: the reads before it get a generous limit, so a
    // loaded machine starting node slowly cannot make a read time out first.
    let timeouts = Timeouts {
        list: Duration::from_secs(30),
        action: Duration::from_secs(1),
        screenshot: Duration::from_secs(30),
    };
    let devices = fake.devices_with(fake.all_tools(), timeouts);
    let error = devices
        .change_tool(
            ANDROID,
            DeviceToolChange::Appearance {
                mode: AppearanceMode::Dark,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_timeout");
    assert_eq!(error.status(), 504);
    assert_eq!(error.public_message(), TOOL_TIMEOUT_MESSAGE);
}

#[tokio::test]
async fn a_missing_platform_tool_is_tool_missing() {
    let fake = Fake::new();
    let devices = fake.devices_with(fake.tools(false, true, true), Timeouts::default());
    let error = devices.tools_state(ANDROID).await.unwrap_err();
    assert_eq!(error.code(), "tool_missing");
    assert_eq!(
        error.public_message(),
        tool_missing_message(DevicePlatform::Android)
    );
}

#[tokio::test]
async fn an_unlisted_device_is_device_not_found() {
    let fake = Fake::new();
    let devices = fake.devices();
    for id in ["android:not-listed", "ios:not-listed", "bogus"] {
        let error = devices.tools_state(id).await.unwrap_err();
        assert_eq!(error.code(), "device_not_found", "{id}");
        assert_eq!(error.status(), 404);
        assert_eq!(error.public_message(), DEVICE_NOT_FOUND_MESSAGE);
    }
}

// Location memory.

#[tokio::test]
async fn location_state_is_remembered_per_device_and_clear_forgets_it() {
    let fake = Fake::new();
    set_apps(&fake);
    let devices = fake.devices();
    let state = devices.tools_state(ANDROID).await.unwrap();
    assert_eq!(state.location.place, None);
    assert_eq!(state.location.latitude, None);
    assert_eq!(state.location.longitude, None);

    let state = devices
        .change_tool(
            ANDROID,
            DeviceToolChange::Location {
                place: Some("Tokyo".to_owned()),
                latitude: None,
                longitude: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(state.location.place.as_deref(), Some("Tokyo"));
    assert_eq!(state.location.latitude, None);
    assert_eq!(state.location.longitude, None);

    let state = devices
        .change_tool(
            IOS,
            DeviceToolChange::Location {
                place: Some("London".to_owned()),
                latitude: None,
                longitude: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(state.location.place.as_deref(), Some("London"));
    assert_eq!(state.location.latitude, None);
    assert_eq!(state.location.longitude, None);

    // The other device keeps its own remembered value.
    let state = devices.tools_state(ANDROID).await.unwrap();
    assert_eq!(state.location.place.as_deref(), Some("Tokyo"));

    let state = devices
        .change_tool(
            IOS,
            DeviceToolChange::Location {
                place: None,
                latitude: None,
                longitude: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(state.location.place, None);
    assert_eq!(state.location.latitude, None);
    assert_eq!(state.location.longitude, None);
    let state = devices.tools_state(ANDROID).await.unwrap();
    assert_eq!(state.location.place.as_deref(), Some("Tokyo"));
}

// Push.

#[tokio::test]
async fn push_writes_the_payload_hands_it_to_the_tool_and_removes_the_file() {
    let fake = Fake::new();
    fake.set("ios_apps", listapps(&[APP]));
    let outcome = fake
        .devices()
        .push(
            IOS,
            PushRequest {
                app: APP.to_owned(),
                payload: PUSH_PAYLOAD.to_owned(),
            },
        )
        .await
        .unwrap();
    assert!(outcome.ok);
    assert!(outcome.reason.is_none());
    assert_eq!(
        std::fs::read_to_string(fake.dir.path().join("push_payload")).unwrap(),
        PUSH_PAYLOAD
    );
    let call = push_call(&fake);
    assert_eq!(call[0], "simctl");
    assert_eq!(call[1], "push");
    assert_eq!(call[2], "UDID-1");
    assert_eq!(call[3], APP);
    let file = call.last().expect("the payload path is the last arg");
    assert!(file.ends_with(".json"), "{file}");
    assert!(!Path::new(file.as_str()).exists(), "{file} still exists");
    let directory = fake.dir.path().join("data/devices/push");
    assert!(directory.is_dir());
    assert!(
        std::fs::read_dir(&directory).unwrap().next().is_none(),
        "the push folder still holds a file"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
}

#[tokio::test]
async fn a_refused_push_answers_ok_false_with_fixed_copy_and_removes_the_file() {
    let fake = Fake::new();
    fake.set("ios_apps", listapps(&[APP]));
    fake.set("action_exit", 2);
    let outcome = fake
        .devices()
        .push(
            IOS,
            PushRequest {
                app: APP.to_owned(),
                payload: PUSH_PAYLOAD.to_owned(),
            },
        )
        .await
        .unwrap();
    assert!(!outcome.ok);
    assert_eq!(
        outcome.reason.as_deref(),
        Some("The simulator did not accept the notification.")
    );
    assert_eq!(
        std::fs::read_to_string(fake.dir.path().join("push_payload")).unwrap(),
        PUSH_PAYLOAD
    );
    let mut call = push_call(&fake);
    let file = call.pop().expect("the payload path is the last arg");
    assert!(!Path::new(file.as_str()).exists(), "{file} still exists");
}

#[tokio::test]
async fn a_push_timeout_is_tool_timeout_and_still_removes_the_file() {
    let fake = Fake::new();
    fake.set("ios_apps", listapps(&[APP]));
    fake.set("action_timeout", 1);
    let devices = fake.devices_with(fake.all_tools(), Fake::hung_action_timeouts());
    let error = devices
        .push(
            IOS,
            PushRequest {
                app: APP.to_owned(),
                payload: PUSH_PAYLOAD.to_owned(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_timeout");
    assert_eq!(error.status(), 504);
    let mut call = push_call(&fake);
    let file = call.pop().expect("the payload path is the last arg");
    assert!(!Path::new(file.as_str()).exists(), "{file} still exists");
}

#[tokio::test]
async fn a_push_for_an_app_that_is_not_installed_is_invalid_and_runs_no_push() {
    let fake = Fake::new();
    fake.set("ios_apps", listapps(&["com.other.app"]));
    let devices = fake.devices();
    let error = devices
        .push(
            IOS,
            PushRequest {
                app: APP.to_owned(),
                payload: PUSH_PAYLOAD.to_owned(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "invalid_action");
    assert_eq!(error.status(), 400);
    assert!(
        !logged(&fake)
            .iter()
            .any(|argv| argv.first().map(String::as_str) == Some("simctl")
                && argv.get(1).map(String::as_str) == Some("push")),
        "a refused push ran simctl push"
    );
}

// Client text never reaches argv.

#[tokio::test]
async fn no_invalid_client_value_reaches_any_argv_element() {
    const CANARIES: [&str; 5] = [
        "ORBYN_CANARY_$(touch pwned)",
        "ORBYN_CANARY; touch pwned",
        "ORBYN_CANARY`touch pwned`",
        "ORBYN_CANARY|touch pwned",
        "ORBYN_CANARY\n--flag",
    ];
    let fake = Fake::new();
    set_apps(&fake);
    let devices = fake.devices();
    for canary in CANARIES {
        let _ = devices
            .change_tool(
                ANDROID,
                DeviceToolChange::Permission {
                    app: canary.to_owned(),
                    id: "camera".to_owned(),
                    decision: PermissionDecision::Grant,
                },
            )
            .await;
        let _ = devices
            .change_tool(
                ANDROID,
                DeviceToolChange::Permission {
                    app: APP.to_owned(),
                    id: canary.to_owned(),
                    decision: PermissionDecision::Grant,
                },
            )
            .await;
        let _ = devices
            .change_tool(
                IOS,
                DeviceToolChange::Location {
                    place: Some(canary.to_owned()),
                    latitude: None,
                    longitude: None,
                },
            )
            .await;
        let _ = devices
            .push(
                IOS,
                PushRequest {
                    app: canary.to_owned(),
                    payload: PUSH_PAYLOAD.to_owned(),
                },
            )
            .await;
        let _ = devices
            .push(
                IOS,
                PushRequest {
                    app: APP.to_owned(),
                    payload: format!(r#"{{"aps":{{"alert":"{canary}"}}}}"#),
                },
            )
            .await;
    }
    for argv in logged(&fake) {
        for arg in argv {
            for canary in CANARIES {
                assert!(!arg.contains(canary), "{canary:?} reached argv: {arg:?}");
            }
        }
    }
}

#[tokio::test]
async fn an_app_list_entry_with_shell_text_is_never_an_app() {
    let fake = Fake::new();
    fake.set(
        "android_apps",
        format!("package:{APP}\npackage:ORBYN_CANARY_$(touch pwned)\n"),
    );
    let state = fake.devices().tools_state(ANDROID).await.unwrap();
    assert!(!state.permissions.is_empty());
    assert!(state.permissions.iter().all(|row| row.app == APP));
}

#[tokio::test]
async fn an_app_list_entry_that_reads_as_an_option_is_never_an_app() {
    let fake = Fake::new();
    fake.set(
        "android_apps",
        format!(
            "package:{APP}\npackage:-x.y\npackage:--help\npackage:.hidden.app\npackage:nodot\n"
        ),
    );
    let state = fake.devices().tools_state(ANDROID).await.unwrap();
    assert!(!state.permissions.is_empty());
    assert!(state.permissions.iter().all(|row| row.app == APP));
}

// Counts.

#[tokio::test]
async fn permissions_cover_at_most_twenty_apps_sorted_by_id() {
    let fake = Fake::new();
    let apps: Vec<String> = (0..21).map(|index| format!("com.app.{index:02}")).collect();
    let refs: Vec<&str> = apps.iter().map(String::as_str).collect();
    fake.set("android_apps", pm_apps(&refs));
    let state = fake.devices().tools_state(ANDROID).await.unwrap();
    assert_eq!(state.permissions.len(), 20 * 7);
    let covered: Vec<String> = state
        .permissions
        .chunks(7)
        .map(|rows| rows[0].app.clone())
        .collect();
    assert_eq!(covered, apps[..20].to_vec());
}

// The Xcode developer folder fallback.

#[tokio::test]
async fn simctl_retries_with_the_xcode_folder_when_only_the_command_line_tools_are_active() {
    let fake = Fake::new();
    set_apps(&fake);
    fake.set("ui_appearance", "dark");
    let xcode = fake.dir.path().join("Xcode/Developer");
    std::fs::create_dir_all(&xcode).unwrap();
    fake.set("developer_dir_required", xcode.display());
    let mut devices = fake.devices();
    devices.xcode_dir = Some(xcode.clone());

    let state = devices.tools_state(IOS).await.unwrap();
    assert_eq!(state.appearance.mode, Some(AppearanceMode::Dark));

    // Once the retry worked the folder is passed at once: a later call fails no extra simctl call first.
    let before = fake.calls().len();
    devices.tools_state(IOS).await.unwrap();
    let ran = fake.calls().len() - before;
    fake.clear_calls();
    devices.tools_state(IOS).await.unwrap();
    assert_eq!(
        fake.calls().len(),
        ran,
        "no failing first attempt once the folder is known"
    );

    // Without the fallback folder the same fake fails like the command-line tools, and a field reads Unknown.
    let plain = fake.devices();
    assert!(plain.xcode_dir.is_none());
    assert!(plain.tools_state(IOS).await.is_err());
}

#[tokio::test]
async fn an_unrelated_simctl_failure_is_not_retried_with_the_xcode_folder() {
    let fake = Fake::new();
    set_apps(&fake);
    let xcode = fake.dir.path().join("Xcode/Developer");
    std::fs::create_dir_all(&xcode).unwrap();
    let mut devices = fake.devices();
    devices.xcode_dir = Some(xcode);
    fake.set("action_exit", 2);
    fake.clear_calls();

    let error = devices
        .change_tool(
            IOS,
            DeviceToolChange::Appearance {
                mode: AppearanceMode::Dark,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "tool_failed");
    let writes = logged(&fake)
        .into_iter()
        .filter(|call| {
            call.iter().any(|arg| arg == "appearance") && call.iter().any(|arg| arg == "dark")
        })
        .count();
    assert_eq!(
        writes, 1,
        "the write ran once, not again with the Xcode folder"
    );
}
