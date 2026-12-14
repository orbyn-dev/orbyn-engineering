//! Starting and restarting a device from the person's click (docs/devices.md). Only an iOS simulator is built:
//! `xcrun simctl boot <udid>`, and for a restart `xcrun simctl shutdown <udid>` first. The id must be in the list this
//! call builds, one call runs per device at a time, and one start or restart per device is allowed in each cap window.
//! Android spawns and owns the emulator child (`android_start.rs`, `emulator.rs`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use orbyn_contracts::{Device, DevicePlatform, DeviceState};

use crate::devices::{
    DeviceRef, Devices, ListedDevice, STDOUT_CAP, action_error, device_not_booted,
    device_not_found, log_action, refusal, tool_failed, tool_missing, tool_timeout, tools,
    unavailable_error,
};
use crate::error::Result;

/// The shortest time between two start or restart calls for one device.
pub(in crate::devices) const START_CAP: Duration = Duration::from_secs(10);
/// `simctl` answers 149 when the device is already in the state asked for.
const ALREADY_IN_STATE: i32 = 149;

pub const NOT_SHUTDOWN_MESSAGE: &str = "Only a shut down device can be started.";
pub const START_RATE_LIMITED_MESSAGE: &str = "That device was just started. Wait a few seconds.";

/// When each device last had a start or restart accepted, kept in memory only.
pub(in crate::devices) struct Starts {
    cap: Duration,
    last: Mutex<HashMap<String, Instant>>,
}

impl Starts {
    pub(in crate::devices) fn new(cap: Duration) -> Self {
        Self {
            cap,
            last: Mutex::new(HashMap::new()),
        }
    }

    /// Accepts the call and stamps it, or refuses it inside the cap.
    fn accept(&self, id: &str) -> Result<()> {
        let mut last = self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        if let Some(before) = last.get(id)
            && now.saturating_duration_since(*before) < self.cap
        {
            return Err(refusal(
                429,
                "device_start_rate_limited",
                START_RATE_LIMITED_MESSAGE,
            ));
        }
        last.insert(id.to_owned(), now);
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::devices) fn set_cap(&mut self, cap: Duration) {
        self.cap = cap;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::devices) enum Kind {
    Start,
    Restart,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Restart => "restart",
        }
    }
}

impl Devices {
    /// Test seam for callers outside this module: the same service with a real start cap.
    #[cfg(test)]
    pub(crate) fn with_start_cap(mut self, cap: Duration) -> Self {
        self.starts.set_cap(cap);
        self
    }

    /// Boots a simulator and answers its row after the call.
    pub async fn start(&self, id: &str) -> Result<Device> {
        self.bring_up(id, Kind::Start).await
    }

    /// The agent tool's start: boots only a listed device that is shut down, and answers the row
    /// as it is when the device is already booted or booting. The same guards as [`Self::start`].
    pub async fn open(&self, id: &str) -> Result<Device> {
        self.bring_up_with(id, Kind::Start, true).await
    }

    /// Shuts a simulator down, boots it again and answers its row.
    pub async fn restart(&self, id: &str) -> Result<Device> {
        self.bring_up(id, Kind::Restart).await
    }

    /// Shuts a booted device down and answers its row after the call.
    pub async fn shutdown(&self, id: &str) -> Result<Device> {
        let started = Instant::now();
        let reference = DeviceRef::parse(id).ok_or_else(device_not_found)?;
        let listed = self.listed().await;
        if let Some(error) = unavailable_error(&listed.platforms, reference.platform) {
            return Err(error);
        }
        let ListedDevice { device, tool_id } = listed
            .devices
            .into_iter()
            .find(|listed| listed.device.id == reference.id)
            .ok_or_else(device_not_found)?;
        if device.state != DeviceState::Booted {
            return Err(device_not_booted());
        }
        let busy = self.try_busy(&tool_id)?;
        let mut exit = None;
        let result = self.shutdown_listed(&device, &tool_id, &mut exit).await;
        log_action("shutdown", &reference.id, exit, started.elapsed());
        drop(busy);
        result?;
        self.read_back(&reference, &device, true).await
    }

    pub(in crate::devices) async fn shutdown_listed(
        &self,
        device: &Device,
        tool_id: &str,
        exit: &mut Option<i32>,
    ) -> Result<()> {
        if device.platform == DevicePlatform::Android {
            let adb = self
                .tools
                .adb
                .get()
                .ok_or_else(|| tool_missing(DevicePlatform::Android))?;
            self.stop_android(
                &adb,
                device,
                tool_id,
                &device.name,
                Instant::now() + self.timeouts.action,
                exit,
            )
            .await
        } else {
            self.run_simctl_steps(&[tools::simulator_shutdown_command(tool_id)], exit)
                .await
        }
    }

    async fn bring_up(&self, id: &str, kind: Kind) -> Result<Device> {
        self.bring_up_with(id, kind, false).await
    }

    /// `only_shutdown` is the agent tool's rule, checked on the same listing the boot is chosen from, so a device that came up in
    /// between is never booted a second time: booted or booting answers its row, anything else is refused.
    async fn bring_up_with(&self, id: &str, kind: Kind, only_shutdown: bool) -> Result<Device> {
        let started = Instant::now();
        let name = kind.name();
        let reference = DeviceRef::parse(id).ok_or_else(device_not_found)?;
        let listed = self.listed().await;
        if let Some(error) = unavailable_error(&listed.platforms, reference.platform) {
            return Err(error);
        }
        // What every Android row said when this call read the list, for the one-emulator-booting guard.
        let android_states: Vec<(String, DeviceState)> = listed
            .devices
            .iter()
            .filter(|listed| listed.device.platform == DevicePlatform::Android)
            .map(|listed| (listed.device.name.clone(), listed.device.state))
            .collect();
        let ListedDevice { device, tool_id } = listed
            .devices
            .into_iter()
            .find(|listed| listed.device.id == reference.id)
            .ok_or_else(device_not_found)?;
        if only_shutdown {
            match device.state {
                DeviceState::Shutdown => {}
                DeviceState::Booted | DeviceState::Booting => return Ok(device),
                _ => return Err(refusal(409, "device_not_shutdown", NOT_SHUTDOWN_MESSAGE)),
            }
        }
        let busy = self.try_busy(&tool_id)?;
        self.starts.accept(&reference.id)?;
        let mut exit = None;
        let result = if device.platform == DevicePlatform::Android {
            self.boot_android(kind, &device, &tool_id, &android_states, &mut exit)
                .await
        } else {
            self.boot_ios(kind, &tool_id, &mut exit).await
        };
        log_action(name, &reference.id, exit, started.elapsed());
        drop(busy);
        result?;
        self.read_back(&reference, &device, false).await
    }

    async fn boot_ios(&self, kind: Kind, udid: &str, exit: &mut Option<i32>) -> Result<()> {
        let mut steps = Vec::new();
        if kind == Kind::Restart {
            steps.push(tools::simulator_shutdown_command(udid));
        }
        steps.push(tools::simulator_boot_command(udid));
        self.run_simctl_steps(&steps, exit).await
    }

    async fn run_simctl_steps(&self, steps: &[Vec<String>], exit: &mut Option<i32>) -> Result<()> {
        let tool = self
            .tools
            .xcrun
            .get()
            .ok_or_else(|| tool_missing(DevicePlatform::Ios))?;
        let deadline = Instant::now() + self.timeouts.action;
        for argv in steps {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(tool_timeout());
            }
            let output = self
                .run_tool(&tool, argv, remaining, STDOUT_CAP)
                .await
                .map_err(|error| action_error(error, DevicePlatform::Ios))?;
            *exit = output.status.code();
            if !output.status.success() && *exit != Some(ALREADY_IN_STATE) {
                return Err(tool_failed());
            }
        }
        Ok(())
    }
}
