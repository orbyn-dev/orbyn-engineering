use orbyn_contracts::{AppearanceMode, DeviceToolChange, PermissionDecision, PushRequest};

use super::super::support::Fake;
use super::*;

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
