//! Starting and restarting a simulator on the fake platform tools: the argv, the order, the id check, the typed
//! refusals, the one-at-a-time guard and the rate cap with a test clock.

use std::time::Duration;

use orbyn_contracts::DeviceState;
use serde_json::{Value, json};

use super::test_support::Fake;

/// The simctl calls that boot or shut a simulator down, in the order they ran.
fn power_calls(fake: &Fake) -> Vec<Value> {
    fake.calls()
        .into_iter()
        .filter(|call| {
            call["tool"] == "xcrun"
                && call["args"][0] == "simctl"
                && matches!(call["args"][1].as_str(), Some("boot" | "shutdown"))
        })
        .map(|call| call["args"].clone())
        .collect()
}

#[tokio::test]
async fn start_boots_a_shutdown_simulator_and_answers_its_row() {
    let fake = Fake::new();
    let row = fake.devices().start("ios:UDID-2").await.unwrap();
    assert_eq!(row.id, "ios:UDID-2");
    assert!(matches!(
        row.state,
        DeviceState::Booted | DeviceState::Booting
    ));
    // Only the validated udid reaches argv.
    assert_eq!(
        power_calls(&fake),
        vec![json!(["simctl", "boot", "UDID-2"])]
    );
}

#[tokio::test]
async fn an_unknown_or_malformed_id_is_not_found_and_runs_nothing() {
    let fake = Fake::new();
    let devices = fake.devices();
    for id in [
        "ios:NOPE",
        "android:Nope",
        "ios:UDID-2; rm -rf /",
        "UDID-2",
        "",
    ] {
        let error = devices.start(id).await.unwrap_err();
        assert_eq!(error.code(), "device_not_found", "{id}");
        assert_eq!(error.status(), 404);
        let error = devices.restart(id).await.unwrap_err();
        assert_eq!(error.code(), "device_not_found", "{id}");
    }
    assert!(power_calls(&fake).is_empty());
}

#[tokio::test]
async fn android_is_refused_with_a_typed_error_and_nothing_runs() {
    let fake = Fake::new();
    let devices = fake.devices();
    for result in [
        devices.start("android:Pixel_8").await,
        devices.restart("android:Pixel_8").await,
    ] {
        let error = result.unwrap_err();
        assert_eq!(error.code(), "device_start_unsupported");
        assert_eq!(error.status(), 409);
        assert_eq!(error.public_message(), super::START_UNSUPPORTED_MESSAGE);
    }
    assert!(power_calls(&fake).is_empty());
    assert!(!fake.called("adb", "kill"));
    assert!(!fake.called("emulator", "-avd"));
}

#[tokio::test]
async fn restart_shuts_down_then_boots_in_that_order() {
    let fake = Fake::new();
    let row = fake.devices().restart("ios:UDID-1").await.unwrap();
    assert_eq!(row.state, DeviceState::Booted);
    assert_eq!(
        power_calls(&fake),
        vec![
            json!(["simctl", "shutdown", "UDID-1"]),
            json!(["simctl", "boot", "UDID-1"]),
        ]
    );
}

#[tokio::test]
async fn a_simulator_that_is_already_booted_counts_as_started() {
    let fake = Fake::new();
    fake.set("boot_fail", 149);
    let row = fake.devices().start("ios:UDID-1").await.unwrap();
    assert_eq!(row.state, DeviceState::Booted);
}

#[tokio::test]
async fn a_failed_boot_is_tool_failed() {
    let fake = Fake::new();
    fake.set("boot_fail", 1);
    let error = fake.devices().start("ios:UDID-2").await.unwrap_err();
    assert_eq!(error.code(), "tool_failed");
}

#[tokio::test]
async fn a_second_call_inside_the_cap_is_refused_and_allowed_after_it() {
    let fake = Fake::new();
    let mut devices = fake.devices();
    devices.starts.set_cap(Duration::from_secs(10));
    devices.start("ios:UDID-2").await.unwrap();

    for result in [
        devices.start("ios:UDID-2").await,
        devices.restart("ios:UDID-2").await,
    ] {
        let error = result.unwrap_err();
        assert_eq!(error.code(), "device_start_rate_limited");
        assert_eq!(error.status(), 429);
    }
    assert_eq!(power_calls(&fake).len(), 1, "a refused call ran a tool");
    // The cap is per device.
    devices.start("ios:UDID-1").await.unwrap();

    devices.starts.age("ios:UDID-2", Duration::from_secs(11));
    devices.start("ios:UDID-2").await.unwrap();
    assert_eq!(power_calls(&fake).len(), 3);
}

#[tokio::test]
async fn a_call_while_another_runs_on_the_device_is_busy() {
    let fake = Fake::new();
    let devices = fake.devices();
    let held = devices.try_busy("UDID-2").unwrap();
    let error = devices.start("ios:UDID-2").await.unwrap_err();
    assert_eq!(error.code(), "device_busy");
    assert!(power_calls(&fake).is_empty());
    drop(held);
    devices.start("ios:UDID-2").await.unwrap();
}
