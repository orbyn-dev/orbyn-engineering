//! Starting, restarting and watching an Android emulator on the fake tools: the spawn argv, the name check, one child
//! per AVD, expected stop versus crash, the sidecar, and the rule that only a pid whose start time still matches is
//! ever signalled. The fake `emulator -avd <name>` is a real long-running child (devices-fake-tool.js).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{Device, DeviceState};
use serde_json::{Value, json};

use super::*;
use crate::emulator::{Emulators, OsProcess, ProcessOps, Signal, Timing};
use crate::test_support::Fake;

/// Answers start times for the pids a test names and records every signal it is asked to send.
#[derive(Default)]
struct MockOps {
    times: Mutex<HashMap<u32, String>>,
    signals: Mutex<Vec<(u32, Signal)>>,
}

impl MockOps {
    fn set(&self, pid: u32, time: &str) {
        self.times.lock().unwrap().insert(pid, time.to_owned());
    }

    /// Only the adoption test drops a pid, and adoption needs an OS start time the service can read
    /// (unix only, see `a_restarted_core_still_observes_the_emulator_it_started_exit`).
    #[cfg(unix)]
    fn forget(&self, pid: u32) {
        self.times.lock().unwrap().remove(&pid);
    }

    fn signals(&self) -> Vec<(u32, Signal)> {
        self.signals.lock().unwrap().clone()
    }
}

impl ProcessOps for MockOps {
    fn start_time(&self, pid: u32) -> Option<String> {
        self.times.lock().unwrap().get(&pid).cloned()
    }

    fn signal(&self, pid: u32, signal: Signal) -> bool {
        self.signals.lock().unwrap().push((pid, signal));
        true
    }
}

fn timing() -> Timing {
    Timing {
        stop_wait: Duration::from_millis(300),
        signal_wait: Duration::from_millis(400),
        poll_every: Duration::from_millis(30),
        crash_ttl: Duration::from_secs(600),
    }
}

fn devices(fake: &Fake, ops: Option<Arc<MockOps>>, timing: Timing) -> Devices {
    let mut devices = fake.devices();
    let ops: Arc<dyn ProcessOps> = match ops {
        Some(ops) => ops,
        None => Arc::new(OsProcess),
    };
    devices.emulators = Emulators::with(&devices.data_dir, ops, timing);
    devices
}

/// The argv of every `emulator -avd` spawn, in order.
fn spawns(fake: &Fake) -> Vec<Value> {
    fake.calls()
        .into_iter()
        .filter(|call| call["tool"] == "emulator" && call["args"][0] == "-avd")
        .map(|call| call["args"].clone())
        .collect()
}

/// Wait until the fake emulator child has logged at least `expected` spawns. The endpoint returns
/// after spawning the child, which logs its argv from Node; under load that write can trail the
/// response, so an immediate `spawns` read races it. Bounded like the fake tool's other waits.
async fn spawns_until(fake: &Fake, expected: usize) -> Vec<Value> {
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        loop {
            let spawns = spawns(fake);
            if spawns.len() >= expected {
                return spawns;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "the fake emulator never logged {expected} spawn(s): {:?}",
            spawns(fake)
        )
    })
}

async fn row(devices: &Devices, id: &str) -> Device {
    devices
        .list()
        .await
        .devices
        .into_iter()
        .find(|device| device.id == id)
        .unwrap_or_else(|| panic!("{id} is listed"))
}

async fn wait_state(devices: &Devices, id: &str, state: DeviceState) -> Device {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let device = row(devices, id).await;
            if device.state == state {
                return device;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{id} never reached {state:?}"))
}

fn write_sidecar(fake: &Fake, avd: &str, pid: u32, start_time: &str) -> std::path::PathBuf {
    let dir = fake.dir.path().join("data/devices/emulators");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{avd}.json"));
    let body = json!({
        "avd": avd, "pid": pid, "started_at_unix": 1, "start_time": start_time, "expected_stop": false,
    });
    std::fs::write(&path, body.to_string()).unwrap();
    path
}

#[tokio::test]
async fn start_spawns_the_fixed_argv_with_the_listed_name_and_writes_a_sidecar() {
    let fake = Fake::new();
    fake.set("booted", 0);
    let devices = devices(&fake, None, timing());
    let device = devices.start("android:Pixel_8").await.unwrap();
    assert_eq!(device.state, DeviceState::Booting);
    let emulator_spawns = spawns_until(&fake, 1).await;
    assert_eq!(
        emulator_spawns,
        vec![json!(["-avd", "Pixel_8", "-no-snapshot-save"])]
    );
    let sidecar: Value = serde_json::from_str(
        &std::fs::read_to_string(devices.emulators.sidecar_path("Pixel_8")).unwrap(),
    )
    .unwrap();
    assert_eq!(sidecar["avd"], "Pixel_8");
    assert_eq!(sidecar["expected_stop"], false);
    assert!(sidecar["pid"].as_u64().unwrap() > 1);
    // The start time is the OS probe's answer, and only `/proc` or `ps` can give one (`ps_start_time`
    // is `None` off unix): on Windows the sidecar records none, and the pid is never signalled.
    #[cfg(unix)]
    assert!(sidecar["start_time"].is_string(), "{sidecar}");
    #[cfg(not(unix))]
    assert!(sidecar["start_time"].is_null(), "{sidecar}");
}

#[tokio::test]
async fn a_name_the_list_does_not_hold_starts_and_kills_nothing() {
    // `adb` lists a booted emulator whose AVD name it will not report, so the row is named by its serial.
    let fake = Fake::new();
    fake.set("avd_name_fail", 1);
    let devices = devices(&fake, None, timing());
    let error = devices.restart("android:emulator-5554").await.unwrap_err();
    assert_eq!(error.code(), "device_not_found");
    assert!(spawns(&fake).is_empty());
    assert!(!fake.called("adb", "kill"));

    // A listed name that is not a safe argv value is refused the same way.
    let fake = Fake::new();
    fake.set("booted", 0);
    fake.set("avd_list", "Bad Name");
    let devices = devices_for(&fake);
    let error = devices.start("android:Bad Name").await.unwrap_err();
    assert_eq!(error.code(), "device_not_found");
    assert!(spawns(&fake).is_empty());
}

fn devices_for(fake: &Fake) -> Devices {
    devices(fake, None, timing())
}

#[tokio::test]
async fn a_second_start_of_the_same_avd_is_refused() {
    let fake = Fake::new();
    fake.set("booted", 0);
    let devices = devices_for(&fake);
    devices.start("android:Pixel_8").await.unwrap();
    let error = devices.start("android:Pixel_8").await.unwrap_err();
    assert_eq!(error.code(), "device_already_running");
    assert_eq!(error.status(), 409);
    assert_eq!(error.public_message(), EMULATOR_RUNNING_MESSAGE);
    assert_eq!(spawns_until(&fake, 1).await.len(), 1);
}

#[tokio::test]
async fn a_start_while_another_owned_emulator_is_booting_is_refused() {
    let fake = Fake::new();
    fake.set("booted", 0);
    let devices = devices_for(&fake);
    devices.start("android:Pixel_8").await.unwrap();
    let error = devices.start("android:Tablet").await.unwrap_err();
    assert_eq!(error.code(), "emulator_still_booting");
    assert_eq!(error.public_message(), EMULATOR_BOOTING_MESSAGE);
    assert_eq!(spawns_until(&fake, 1).await.len(), 1);
}

#[tokio::test]
async fn a_restart_stops_through_emu_kill_and_is_not_a_crash() {
    let fake = Fake::new();
    fake.set("booted", 0);
    fake.set("emulator_boots", 1);
    let devices = devices_for(&fake);
    devices.start("android:Pixel_8").await.unwrap();
    wait_state(&devices, "android:Pixel_8", DeviceState::Booted).await;

    let device = devices.restart("android:Pixel_8").await.unwrap();
    assert_ne!(device.state, DeviceState::Crashed);
    assert!(fake.called("adb", "kill"));
    assert_eq!(spawns_until(&fake, 2).await.len(), 2);
    assert!(devices.emulators.crash_of("Pixel_8").is_none());
    wait_state(&devices, "android:Pixel_8", DeviceState::Booted).await;
    assert!(devices.emulators.crash_of("Pixel_8").is_none());
}

#[tokio::test]
async fn an_unexpected_exit_code_reads_crashed_with_its_code() {
    let fake = Fake::new();
    fake.set("booted", 0);
    fake.set("emulator_exit", 1);
    let devices = devices_for(&fake);
    devices.start("android:Pixel_8").await.unwrap();
    let device = wait_state(&devices, "android:Pixel_8", DeviceState::Crashed).await;
    assert_eq!(device.exit_code, Some(1));
    assert!(device.ended_secs_ago.unwrap() <= 2, "{device:?}");
    assert!(!devices.emulators.sidecar_path("Pixel_8").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_signal_exit_reads_crashed_as_128_plus_the_signal() {
    let fake = Fake::new();
    fake.set("booted", 0);
    fake.set("emulator_signal", "SIGKILL");
    let devices = devices_for(&fake);
    devices.start("android:Pixel_8").await.unwrap();
    let device = wait_state(&devices, "android:Pixel_8", DeviceState::Crashed).await;
    assert_eq!(device.exit_code, Some(137));
    assert!(device.ended_secs_ago.is_some());
}

#[tokio::test]
async fn a_crash_is_cleared_by_a_later_start_and_by_ten_minutes() {
    let fake = Fake::new();
    fake.set("booted", 0);
    fake.set("emulator_exit", 1);
    let devices = devices_for(&fake);
    devices.start("android:Pixel_8").await.unwrap();
    wait_state(&devices, "android:Pixel_8", DeviceState::Crashed).await;

    // Ten minutes later the row is plain shutdown again.
    devices
        .emulators
        .age_crash("Pixel_8", Duration::from_secs(601));
    let device = row(&devices, "android:Pixel_8").await;
    assert_eq!(device.state, DeviceState::Shutdown);
    assert_eq!(device.exit_code, None);

    // A new crash, then a start that works clears it.
    devices.start("android:Pixel_8").await.unwrap();
    wait_state(&devices, "android:Pixel_8", DeviceState::Crashed).await;
    fake.set("emulator_exit", "");
    let device = devices.start("android:Pixel_8").await.unwrap();
    assert_eq!(device.state, DeviceState::Booting);
    assert!(devices.emulators.crash_of("Pixel_8").is_none());
}

/// A restarted core watches the emulator it adopted by the start time the sidecar recorded, and only
/// `/proc` or `ps` can give one (`ps_start_time` is `None` off unix). Off unix a sidecar holds no start
/// time, so `Emulators::adopt` deletes it rather than adopt an unverifiable pid, and the emulator is
/// stopped only through `adb emu kill`.
#[cfg(unix)]
#[tokio::test]
async fn a_restarted_core_still_observes_the_emulator_it_started_exit() {
    let fake = Fake::new();
    fake.set("booted", 0);
    let first = devices_for(&fake);
    first.start("android:Pixel_8").await.unwrap();
    let sidecar: Value = serde_json::from_str(
        &std::fs::read_to_string(first.emulators.sidecar_path("Pixel_8")).unwrap(),
    )
    .unwrap();
    let pid = sidecar["pid"].as_u64().unwrap() as u32;

    // A fresh service on the same data folder: only the sidecar and the probe tell it about the child.
    let ops = Arc::new(MockOps::default());
    ops.set(pid, sidecar["start_time"].as_str().unwrap());
    let second = devices(&fake, Some(ops.clone()), timing());
    assert_eq!(
        row(&second, "android:Pixel_8").await.state,
        DeviceState::Booting
    );
    ops.forget(pid);
    let device = wait_state(&second, "android:Pixel_8", DeviceState::Crashed).await;
    assert_eq!(device.exit_code, None);
    assert!(ops.signals().is_empty());
}

#[tokio::test]
async fn a_sidecar_whose_start_time_does_not_match_is_never_signalled() {
    let fake = Fake::new();
    fake.set("emu_kill_ignored", 1);
    let sidecar = write_sidecar(&fake, "Pixel_8", 4242, "old");
    let ops = Arc::new(MockOps::default());
    ops.set(4242, "new");
    let devices = devices(&fake, Some(ops.clone()), timing());
    let error = devices.restart("android:Pixel_8").await.unwrap_err();
    assert_eq!(error.code(), "tool_timeout");
    assert!(fake.called("adb", "kill"));
    assert!(ops.signals().is_empty(), "{:?}", ops.signals());
    assert!(!sidecar.exists());
    assert!(spawns(&fake).is_empty());
}

#[tokio::test]
async fn a_pid_reused_after_adoption_is_not_signalled_either() {
    let fake = Fake::new();
    fake.set("emu_kill_ignored", 1);
    write_sidecar(&fake, "Pixel_8", 4242, "t1");
    let ops = Arc::new(MockOps::default());
    ops.set(4242, "t1");
    let slow = Timing {
        poll_every: Duration::from_secs(3600),
        ..timing()
    };
    let devices = devices(&fake, Some(ops.clone()), slow);
    // The list adopts the sidecar; the pid then changes hands before the stop reaches the signal step.
    devices.list().await;
    assert!(devices.emulators.is_running("Pixel_8"));
    ops.set(4242, "t2");
    let error = devices.restart("android:Pixel_8").await.unwrap_err();
    assert_eq!(error.code(), "tool_timeout");
    assert!(ops.signals().is_empty(), "{:?}", ops.signals());
}

#[tokio::test]
async fn an_emulator_the_person_started_is_stopped_only_through_emu_kill() {
    let fake = Fake::new();
    let ops = Arc::new(MockOps::default());
    let devices = devices(&fake, Some(ops.clone()), timing());
    let device = devices.restart("android:Pixel_8").await.unwrap();
    assert_ne!(device.state, DeviceState::Crashed);
    let kills: Vec<Value> = fake
        .calls()
        .into_iter()
        .filter(|call| call["tool"] == "adb" && call["args"].to_string().contains("kill"))
        .map(|call| call["args"].clone())
        .collect();
    assert_eq!(kills, vec![json!(["-s", "emulator-5554", "emu", "kill"])]);
    assert!(ops.signals().is_empty());
    assert_eq!(spawns_until(&fake, 1).await.len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn our_own_child_that_ignores_emu_kill_is_ended_by_its_pid() {
    for ignore_term in [false, true] {
        let fake = Fake::new();
        fake.set("booted", 0);
        fake.set("emulator_boots", 1);
        fake.set("emu_kill_ignored", 1);
        fake.set("emulator_ignore_term", u8::from(ignore_term));
        let devices = devices_for(&fake);
        devices.start("android:Pixel_8").await.unwrap();
        wait_state(&devices, "android:Pixel_8", DeviceState::Booted).await;
        let device = devices.restart("android:Pixel_8").await.unwrap();
        assert_ne!(device.state, DeviceState::Crashed);
        assert_eq!(
            spawns_until(&fake, 2).await.len(),
            2,
            "ignore_term={ignore_term}"
        );
        assert!(devices.emulators.crash_of("Pixel_8").is_none());
    }
}

#[tokio::test]
async fn shutdown_of_an_owned_emulator_marks_expected_stop_and_clears_crash() {
    let fake = Fake::new();
    fake.set("booted", 0);
    fake.set("emulator_boots", 1);
    let devices = devices_for(&fake);
    devices.start("android:Pixel_8").await.unwrap();
    wait_state(&devices, "android:Pixel_8", DeviceState::Booted).await;

    let device = devices.shutdown("android:Pixel_8").await.unwrap();
    assert_eq!(device.state, DeviceState::Shutdown);
    assert!(fake.called("adb", "kill"));
    assert!(devices.emulators.crash_of("Pixel_8").is_none());
}

#[tokio::test]
async fn end_owned_detects_adopted_emulator_exit_before_watch_pid_poll() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct ExitOnSignal(AtomicBool);
    impl ProcessOps for ExitOnSignal {
        fn start_time(&self, _pid: u32) -> Option<String> {
            self.0.load(Ordering::SeqCst).then(|| "t1".into())
        }
        fn signal(&self, _pid: u32, signal: Signal) -> bool {
            if matches!(signal, Signal::Term | Signal::Kill) {
                self.0.store(false, Ordering::SeqCst);
            }
            true
        }
    }
    let fake = Fake::new();
    write_sidecar(&fake, "Pixel_8", 4242, "t1");
    let slow = Timing {
        stop_wait: Duration::from_millis(10),
        signal_wait: Duration::from_millis(250),
        poll_every: Duration::from_secs(60),
        crash_ttl: Duration::from_secs(60),
    };
    let mut devices = fake.devices();
    devices.emulators = Emulators::with(
        &devices.data_dir,
        Arc::new(ExitOnSignal(AtomicBool::new(true))),
        slow,
    );
    devices.emulators.adopt();
    assert!(devices.emulators.is_running("Pixel_8"));
    assert!(
        devices.emulators.end_owned("Pixel_8").await,
        "end_owned must reap adopted emulator promptly without waiting for poll_every"
    );
    assert!(!devices.emulators.is_running("Pixel_8"));
}

#[tokio::test]
async fn end_owned_reaps_adopted_emulator_exiting_cleanly_during_stop_wait() {
    let fake = Fake::new();
    write_sidecar(&fake, "Pixel_8", 4242, "t1");
    let ops = Arc::new(MockOps::default());
    ops.set(4242, "t1");
    let slow = Timing {
        stop_wait: Duration::from_millis(250),
        signal_wait: Duration::from_millis(100),
        poll_every: Duration::from_secs(60),
        crash_ttl: Duration::from_secs(60),
    };
    let devices = devices(&fake, Some(ops.clone()), slow);
    devices.emulators.adopt();
    assert!(devices.emulators.is_running("Pixel_8"));

    // Simulate clean `adb emu kill` exit before any signal is needed.
    ops.times.lock().unwrap().remove(&4242);
    assert!(
        devices.emulators.end_owned("Pixel_8").await,
        "end_owned must reap adopted emulator exiting cleanly during stop_wait"
    );
    assert!(!devices.emulators.is_running("Pixel_8"));
    assert!(
        ops.signals().is_empty(),
        "clean stop_wait exit must not send SIGTERM/SIGKILL"
    );
}
