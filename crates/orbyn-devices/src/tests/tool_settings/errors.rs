use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    AppearanceMode, DevicePlatform, DeviceToolChange, PermissionDecision, PushRequest,
};

use super::*;
use crate::test_support::Fake;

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
    // An explicit Xcode selection disables fallback by design. Re-run just this case
    // without the host's selection, leaving parallel tests and the CI toolchain alone.
    if std::env::var_os("DEVELOPER_DIR").is_some() {
        const CHILD: &str = "ORBYN_TEST_SIMCTL_FALLBACK_CHILD";
        assert!(
            std::env::var_os(CHILD).is_none(),
            "child inherited DEVELOPER_DIR"
        );
        let case = "tests::tool_settings::errors::simctl_retries_with_the_xcode_folder_when_only_the_command_line_tools_are_active";
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", case])
            .env(CHILD, "1")
            .env_remove("DEVELOPER_DIR")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && stdout.contains(case) && stdout.contains("1 passed;"),
            "{stdout}{}",
            String::from_utf8_lossy(&child.stderr)
        );
        return;
    }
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
