//! Booting and frozen devices on the fake platform tools: the states the list reads beyond booted and shutdown, the seconds
//! a frozen device reports, and that a device that answers again is booted again. `crashed` is contract only and is
//! never listed.

use std::time::Duration;

use orbyn_contracts::DeviceState;

use super::test_support::Fake;

#[tokio::test]
async fn an_emulator_that_answers_but_has_not_finished_starting_is_booting() {
    let fake = Fake::new();
    fake.set("boot_completed", 0);
    let list = fake.devices().list().await;
    let row = list
        .devices
        .iter()
        .find(|d| d.id == "android:Pixel_8")
        .unwrap();
    assert_eq!(row.state, DeviceState::Booting);
    assert_eq!(
        (row.unresponsive_secs, row.exit_code, row.ended_secs_ago),
        (None, None, None)
    );
    assert!(row.version.is_empty() && row.orientation.is_none());
    // The row still names the one device once, never the shutdown AVD beside it.
    assert_eq!(
        list.devices
            .iter()
            .filter(|d| d.id == "android:Pixel_8")
            .count(),
        1
    );
}

#[tokio::test]
async fn an_ios_simulator_the_tool_lists_as_booting_is_booting() {
    let fake = Fake::new();
    fake.set("ios_fold_state", "Booting");
    let list = fake.devices().list().await;
    let row = list.devices.iter().find(|d| d.id == "ios:UDID-2").unwrap();
    assert_eq!(row.state, DeviceState::Booting);
}

#[tokio::test]
async fn a_silent_emulator_is_frozen_after_the_wait_and_booted_again_when_it_answers() {
    let fake = Fake::new();
    fake.set("boot_probe_fail", 1);
    let mut devices = fake.devices();
    // A long wait keeps the first silent reads as booted: one slow read never flips a card.
    devices.unresponsive_after = Duration::from_secs(3600);
    let early = devices.list().await;
    let row = early
        .devices
        .iter()
        .find(|d| d.id == "android:Pixel_8")
        .unwrap();
    assert_eq!(row.state, DeviceState::Booted);

    devices.unresponsive_after = Duration::ZERO;
    let frozen = devices.list().await;
    let row = frozen
        .devices
        .iter()
        .find(|d| d.id == "android:Pixel_8")
        .unwrap();
    assert_eq!(row.state, DeviceState::Frozen);
    assert!(row.unresponsive_secs.is_some());

    fake.set("boot_probe_fail", 0);
    let back = devices.list().await;
    let row = back
        .devices
        .iter()
        .find(|d| d.id == "android:Pixel_8")
        .unwrap();
    assert_eq!(row.state, DeviceState::Booted);
    assert_eq!(row.unresponsive_secs, None);
    assert!(
        devices.silent.lock().unwrap().is_empty(),
        "one answer clears the clock"
    );
}
