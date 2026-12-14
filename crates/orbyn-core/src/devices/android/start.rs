//! Starting and restarting an Android emulator from the person's click (docs/devices.md, "Android start and
//! restart"). Start spawns `emulator -avd <name> -no-snapshot-save` as a long-running child the service owns
//! (`emulator.rs`); restart is `adb -s <serial> emu kill`, a wait, and then the same start. The AVD name is never
//! client text: it is a line of the live `emulator -list-avds` that also matches `^[A-Za-z0-9_.-]{1,64}$`.

use std::process::Stdio;
use std::time::Instant;

use orbyn_contracts::{Device, DevicePlatform, DeviceState};
use tokio::process::Command;

use super::emulator::valid_avd_name;
use crate::devices::start::Kind;
use crate::devices::{
    Devices, STDOUT_CAP, Tool, action_error, device_not_found, parse, refusal, tool_failed,
    tool_missing, tool_timeout, tools,
};
use crate::error::Result;

pub const EMULATOR_RUNNING_MESSAGE: &str = "That emulator is already running.";
pub const EMULATOR_BOOTING_MESSAGE: &str =
    "Another emulator is still starting. Wait for it to finish.";

impl Devices {
    /// Stops (restart only) and then spawns one emulator. Answers nothing: the caller reads the row back.
    pub(in crate::devices) async fn boot_android(
        &self,
        kind: Kind,
        device: &Device,
        tool_id: &str,
        states: &[(String, DeviceState)],
        exit: &mut Option<i32>,
    ) -> Result<()> {
        let deadline = Instant::now() + self.timeouts.action;
        let adb = self
            .tools
            .adb
            .get()
            .ok_or_else(|| tool_missing(DevicePlatform::Android))?;
        let emulator = self
            .tools
            .emulator
            .get()
            .ok_or_else(|| tool_missing(DevicePlatform::Android))?;
        self.emulators.adopt();
        let name = device.name.as_str();
        // Checked before anything is stopped: an unlisted or odd name starts and kills nothing.
        let name = self.listed_avd(&emulator, name).await?;
        let running = self.emulators.is_running(&name)
            || matches!(
                device.state,
                DeviceState::Booted | DeviceState::Booting | DeviceState::Frozen
            );
        if kind == Kind::Start && running {
            return Err(refusal(
                409,
                "device_already_running",
                EMULATOR_RUNNING_MESSAGE,
            ));
        }
        if self.emulators.another_booting(&name, states) {
            return Err(refusal(
                409,
                "emulator_still_booting",
                EMULATOR_BOOTING_MESSAGE,
            ));
        }
        if running {
            self.stop_android(&adb, device, tool_id, &name, deadline, exit)
                .await?;
        }
        self.spawn_emulator(&emulator, &name)
    }

    /// The name, only when this very `emulator -list-avds` read lists it and it is a safe argv value.
    async fn listed_avd(&self, emulator: &Tool, name: &str) -> Result<String> {
        let text = self
            .required(emulator, &["-list-avds"])
            .await
            .map_err(|_| tool_failed())?;
        if !valid_avd_name(name) || !parse::avd_names(&text).iter().any(|avd| avd == name) {
            return Err(device_not_found());
        }
        Ok(name.to_owned())
    }

    /// `adb -s <serial> emu kill` and a bounded wait. An emulator we own that does not end is signalled by its own
    /// pid (only while its recorded start time still matches); one we do not own is never signalled.
    pub(in crate::devices) async fn stop_android(
        &self,
        adb: &Tool,
        device: &Device,
        tool_id: &str,
        name: &str,
        deadline: Instant,
        exit: &mut Option<i32>,
    ) -> Result<()> {
        let owned = self.emulators.is_running(name);
        if owned {
            // Before the stop is asked for, so the exit is never read as a crash.
            self.emulators.mark_expected_stop(name);
        }
        let serial = tool_id;
        let listed_serial = (serial != name || device.state == DeviceState::Booted)
            && is_emulator_serial(serial)
            && matches!(
                device.state,
                DeviceState::Booted | DeviceState::Booting | DeviceState::Frozen
            );
        if listed_serial {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(tool_timeout());
            }
            match self
                .run_tool(
                    adb,
                    &tools::emulator_kill_command(serial),
                    remaining,
                    STDOUT_CAP,
                )
                .await
            {
                Ok(output) => {
                    *exit = output.status.code();
                    if !output.status.success() && !owned {
                        return Err(tool_failed());
                    }
                }
                // A frozen emulator may not answer `emu kill`; our own child can still be signalled below.
                Err(error) if !owned => return Err(action_error(error, DevicePlatform::Android)),
                Err(_) => {}
            }
        }
        if owned {
            return if self.emulators.end_owned(name).await {
                Ok(())
            } else {
                Err(tool_timeout())
            };
        }
        if !listed_serial {
            return Ok(());
        }
        let wait = tokio::time::Instant::now() + self.emulators.timing().stop_wait;
        loop {
            let attached = self.text(adb, &["devices"]).await;
            let gone = attached.as_deref().is_some_and(|text| {
                !parse::adb_emulator_serials(text)
                    .iter()
                    .any(|s| s == serial)
            });
            if gone {
                return Ok(());
            }
            if tokio::time::Instant::now() >= wait {
                return Err(tool_timeout());
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    /// The one place an emulator process is spawned: a fixed argv, null stdin, stdout and stderr to the bounded log
    /// file, its own process group, and `kill_on_drop(false)` so a core restart leaves it running.
    fn spawn_emulator(&self, emulator: &Tool, avd: &str) -> Result<()> {
        let log = self.emulators.open_log(avd).map_err(|_| tool_failed())?;
        let errors = log.try_clone().map_err(|_| tool_failed())?;
        let mut command = Command::new(&emulator.program);
        command
            .args(&emulator.prefix)
            .args(tools::emulator_start_command(avd))
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(errors))
            .kill_on_drop(false);
        crate::host::child_env::for_tool(command.as_std_mut());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.as_std_mut().process_group(0);
        }
        let child = command.spawn().map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                tool_missing(DevicePlatform::Android)
            } else {
                tool_failed()
            }
        })?;
        let pid = child.id().ok_or_else(tool_failed)?;
        let owned = self
            .emulators
            .register(avd, pid, self.emulators.start_time(pid));
        self.emulators.watch_child(child, owned);
        Ok(())
    }
}

/// `emulator-<digits>`, the serial `adb devices` gives an emulator.
fn is_emulator_serial(serial: &str) -> bool {
    serial
        .strip_prefix("emulator-")
        .is_some_and(|port| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()))
}
