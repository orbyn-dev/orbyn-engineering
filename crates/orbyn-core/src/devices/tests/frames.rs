use super::*;
use orbyn_contracts::{AppearanceMode, DeviceToolChange};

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
    fake.hold_actions();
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
    fake.release_actions();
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
async fn a_tools_write_during_a_slow_frame_lands_and_frames_resume() {
    let fake = Fake::new();
    fake.set("screenshot_delay_ms", 1500);
    let mut devices = fake.devices();
    devices.write_wait = Duration::from_secs(5);
    let devices = Arc::new(devices);
    let frame = {
        let devices = devices.clone();
        tokio::spawn(async move {
            devices
                .act("android:Pixel_8", DeviceActionInput::Frame {})
                .await
        })
    };
    fake.wait_for_call("adb", "screencap").await;
    // The write arrives while the frame is in flight: it waits, then lands.
    let state = devices
        .change_tool(
            "android:Pixel_8",
            DeviceToolChange::Appearance {
                mode: AppearanceMode::Dark,
            },
        )
        .await
        .unwrap();
    assert_eq!(state.appearance.mode, Some(AppearanceMode::Dark));
    frame.await.unwrap().unwrap();
    // Frames resume once the write is done.
    devices
        .act("android:Pixel_8", DeviceActionInput::Frame {})
        .await
        .unwrap();
}

#[tokio::test]
async fn a_frame_is_refused_while_a_write_is_registered_even_with_the_slot_free() {
    let fake = Fake::new();
    let devices = fake.devices();
    // A write that has queued but not yet taken the slot: the frame must yield on
    // the queue itself, not only on a busy slot.
    devices
        .writers
        .lock()
        .unwrap()
        .entry("emulator-5554".to_owned())
        .or_default()
        .count += 1;
    let error = devices
        .try_busy_unless_writing("emulator-5554", true)
        .err()
        .expect("a frame yields to a queued write");
    assert_eq!(error.code(), "device_busy");
    // An action that is not a frame does not yield, and another device is free.
    drop(
        devices
            .try_busy_unless_writing("emulator-5554", false)
            .unwrap(),
    );
    drop(
        devices
            .try_busy_unless_writing("emulator-5556", true)
            .unwrap(),
    );
    devices.writers.lock().unwrap().clear();
    drop(
        devices
            .try_busy_unless_writing("emulator-5554", true)
            .unwrap(),
    );
}

#[tokio::test]
async fn a_frame_is_skipped_while_a_tools_write_waits_behind_an_action() {
    let fake = Fake::new();
    fake.hold_actions();
    let mut devices = fake.devices();
    // The write must outlast the held action, and the action is released by the test, not by a
    // clock: the wait is far longer than any loaded run, so only the release ends it.
    devices.write_wait = Duration::from_secs(300);
    let devices = Arc::new(devices);
    let action = {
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
    let write = {
        let devices = devices.clone();
        tokio::spawn(async move {
            devices
                .change_tool(
                    "android:Pixel_8",
                    DeviceToolChange::IncreaseContrast { on: true },
                )
                .await
        })
    };
    // The write queues behind the held action. The bound only guards a hang.
    tokio::time::timeout(Duration::from_secs(60), async {
        while devices.writers.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the write never queued");
    let error = devices
        .act("android:Pixel_8", DeviceActionInput::Frame {})
        .await
        .unwrap_err();
    assert_eq!(error.code(), "device_busy");
    fake.release_actions();
    action.await.unwrap().unwrap();
    write.await.unwrap().unwrap();
    devices
        .act("android:Pixel_8", DeviceActionInput::Frame {})
        .await
        .unwrap();
}
