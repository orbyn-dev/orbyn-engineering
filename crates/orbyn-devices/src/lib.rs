//! Local devices: the list of Android AVDs and iOS simulators, what each can do
//! now, and the one action route (docs/devices.md, H20-H25).
//!
//! Every command is an argv array from a fixed table in `tools` or
//! `tool_settings_table`; a device id is matched whole against the list this
//! service just built, and only the service's own stored id reaches a process. The
//! tool's output never reaches a client message: errors are fixed copy, and logs
//! carry only the action, device id, exit status and duration.

mod actions;
mod android;
mod ios;
mod shared;
mod types;

#[cfg(test)]
mod tests;

pub(crate) use android::emulator;
use android::start as android_start;
pub(crate) use ios::{command_line_tools_only, default_xcode_dir};
pub(crate) use shared::{agent_device, parse, start, state, tool_settings, tools};
#[cfg(any(test, feature = "test-support"))]
#[path = "tests/support.rs"]
pub mod test_support;
use types::*;
#[cfg(any(test, feature = "test-support"))]
pub use types::{Timeouts, Tool, ToolSource, Tools};

pub use agent_device::{
    AGENT_DEVICE_NEEDS_NODE_MESSAGE, INSTALL_BUSY_MESSAGE, INSTALL_FAILED_MESSAGE, INTEGRITY,
    InstallOutcome, PACKAGE, TARBALL_URL, VERSION,
};
pub use android_start::{EMULATOR_BOOTING_MESSAGE, EMULATOR_RUNNING_MESSAGE};
pub use start::START_RATE_LIMITED_MESSAGE;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use orbyn_contracts::{
    Device, DeviceButton, DeviceDetail, DeviceList, DevicePlatform, PlatformStatus,
};

use orbyn_util::error::Result;

pub(crate) const LIST_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const ACTION_TIMEOUT: Duration = Duration::from_secs(12);
pub(crate) const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a tools write waits for a frame or action already running before `device_busy`.
pub(crate) const WRITE_WAIT: Duration = Duration::from_secs(5);
pub(crate) const STDOUT_CAP: usize = 1024 * 1024;
pub(crate) const STDERR_CAP: usize = 1024 * 1024;
pub(crate) const SCREENSHOT_CAP: usize = 16 * 1024 * 1024;

pub const INVALID_ACTION_MESSAGE: &str = "That action is not valid.";
pub const DEVICE_NOT_FOUND_MESSAGE: &str = "That device is no longer there.";
pub const DEVICE_NOT_BOOTED_MESSAGE: &str = "Start the device first.";
pub const DEVICE_BUSY_MESSAGE: &str = "Another action is running on this device.";
pub const NOT_FOLDABLE_MESSAGE: &str = "This device does not fold.";
pub const ACTION_UNSUPPORTED_MESSAGE: &str = "This device cannot do that.";
pub const TOOL_FAILED_MESSAGE: &str = "The device tool could not do that. Try again.";
pub const TOOL_TIMEOUT_MESSAGE: &str = "The device did not answer in time.";
pub const TOOL_OUTPUT_TOO_LARGE_MESSAGE: &str = "The device sent more than Orbyn can read.";
pub const LIST_FAILED_MESSAGE: &str = "Couldn't read the devices. Try again.";

pub fn tool_missing_message(platform: DevicePlatform) -> &'static str {
    match platform {
        DevicePlatform::Android => {
            "Android tools were not found. Install Android platform-tools and the emulator."
        }
        DevicePlatform::Ios => "Xcode was not found. Install Xcode, then try again.",
    }
}

/// The device list and controls. Cheap to keep for the process: it stores no
/// device list, only the busy writer set and the last location it set.
pub struct Devices {
    pub(crate) tools: Tools,
    node: ToolSource,
    pub(crate) timeouts: Timeouts,
    pub(crate) avd_home: Option<PathBuf>,
    /// Where the optional `agent-device` tarball is unpacked: `<data_dir>/devices/agent-device`.
    pub(crate) data_dir: PathBuf,
    pub(crate) busy: Mutex<HashSet<String>>,
    /// The tools writes per tool id that are queued or running, so a person's write is
    /// never turned away by the live screen's frame poll (`write_slot`).
    pub(crate) writers: Mutex<HashMap<String, WriterQueue>>,
    /// How long a tools write waits for the busy slot before it answers `device_busy`.
    write_wait: Duration,
    /// The start and restart rate cap per device (`start`).
    starts: start::Starts,
    /// The Android emulators this service started, their sidecars and crashes (`emulator`).
    emulators: emulator::Emulators,
    /// When each listed emulator serial first stopped answering, until it answers again (`state`).
    silent: Mutex<HashMap<String, std::time::Instant>>,
    /// How long a serial stays silent before it reads as frozen.
    unresponsive_after: Duration,
    /// The last location this service set per device id. Neither platform reads a
    /// simulated location back, so the drawer's state comes from here.
    locations: Mutex<HashMap<String, tool_settings::RememberedLocation>>,
    /// The Xcode developer folder a `simctl` call retries with when the active developer folder is only the
    /// command-line tools. Fixed by the service, never taken from a client; `None` where there is no Xcode.
    xcode_dir: Option<PathBuf>,
    /// Set once that retry worked, so later calls pass the folder at once instead of failing first.
    xcode_dir_needed: AtomicBool,
    /// One `agent-device` install at a time; a second arrives before the first writes.
    installing: AtomicBool,
    /// Whether this machine has a platform's tools, read once: the tool list asks on every
    /// handshake and on every Code Mode search, and resolving a program walks PATH.
    tools_available: OnceLock<bool>,
    /// Tests serve a tarball they built, whose digest cannot be the registry's. Every other
    /// build compares with [`INTEGRITY`] only.
    #[cfg(test)]
    integrity: Option<String>,
    /// Debug builds only: a local listener a route test points the install at.
    #[cfg(debug_assertions)]
    install_base_url: Option<String>,
}

/// One row of the list with the id the platform tool itself uses. Android's wire
/// id is the AVD name, but `adb -s` needs the booted serial (for example
/// `emulator-5554`), so the two are kept apart until argv is built.
pub(crate) struct ListedDevice {
    pub(crate) device: Device,
    pub(crate) tool_id: String,
}

pub(crate) struct Listed {
    devices: Vec<ListedDevice>,
    platforms: Vec<PlatformStatus>,
}

fn default_data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ORBYN_DATA_DIR") {
        return Some(PathBuf::from(dir));
    }
    let home = || {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    };
    #[cfg(target_os = "macos")]
    let dir = home().map(|home| home.join("Library/Application Support/Orbyn"));
    #[cfg(windows)]
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(home)
        .map(|base| base.join("Orbyn"));
    #[cfg(not(any(target_os = "macos", windows)))]
    let dir = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(".local/share")))
        .map(|base| base.join("orbyn"));
    dir
}

impl Default for Devices {
    fn default() -> Self {
        Self::new(default_data_dir().unwrap_or(std::env::temp_dir().join("orbyn")))
    }
}

impl Devices {
    pub fn new(data_dir: PathBuf) -> Self {
        let emulators = emulator::Emulators::new(&data_dir);
        Self {
            tools: Tools::default(),
            node: ToolSource::Named("node"),
            timeouts: Timeouts::default(),
            avd_home: default_avd_home(),
            data_dir,
            busy: Mutex::new(HashSet::new()),
            writers: Mutex::new(HashMap::new()),
            write_wait: WRITE_WAIT,
            starts: start::Starts::new(start::START_CAP),
            emulators,
            silent: Mutex::new(HashMap::new()),
            unresponsive_after: state::UNRESPONSIVE_AFTER,
            locations: Mutex::new(HashMap::new()),
            xcode_dir: default_xcode_dir(),
            xcode_dir_needed: AtomicBool::new(false),
            installing: AtomicBool::new(false),
            tools_available: OnceLock::new(),
            #[cfg(test)]
            integrity: None,
            #[cfg(debug_assertions)]
            install_base_url: None,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn for_tests(
        tools: Tools,
        timeouts: Timeouts,
        avd_home: Option<PathBuf>,
        data_dir: PathBuf,
        node: Option<Tool>,
    ) -> Self {
        let emulators = emulator::Emulators::new(&data_dir);
        Self {
            tools,
            node: node.map_or(ToolSource::Named("node"), ToolSource::Fixed),
            timeouts,
            avd_home,
            data_dir,
            busy: Mutex::new(HashSet::new()),
            writers: Mutex::new(HashMap::new()),
            write_wait: Duration::from_millis(300),
            starts: start::Starts::new(Duration::ZERO),
            emulators,
            silent: Mutex::new(HashMap::new()),
            unresponsive_after: Duration::ZERO,
            locations: Mutex::new(HashMap::new()),
            xcode_dir: None,
            xcode_dir_needed: AtomicBool::new(false),
            installing: AtomicBool::new(false),
            tools_available: OnceLock::new(),
            #[cfg(test)]
            integrity: None,
            #[cfg(debug_assertions)]
            install_base_url: None,
        }
    }

    /// Whether this machine has at least one platform's tools, as the list decides it:
    /// Android needs both `adb` and the emulator, iOS needs `xcrun`. Read once per
    /// process; tools installed later are picked up by the next start.
    pub fn tools_available(&self) -> bool {
        *self
            .tools_available
            .get_or_init(|| self.tools.any_platform())
    }

    /// The list rebuilt from the platform tools. A missing or failing tool is a
    /// platform status, never an error for the other platform or for the route.
    pub async fn list(&self) -> DeviceList {
        let listed = self.listed().await;
        DeviceList {
            devices: listed
                .devices
                .into_iter()
                .map(|listed| listed.device)
                .collect(),
            platforms: listed.platforms,
        }
    }

    pub(crate) async fn listed(&self) -> Listed {
        let (android, ios) = tokio::join!(self.android_devices(), self.ios_devices());
        let mut devices = Vec::new();
        let mut platforms = Vec::new();
        for (platform, result) in [
            (DevicePlatform::Android, android),
            (DevicePlatform::Ios, ios),
        ] {
            match result {
                Ok(mut found) => {
                    devices.append(&mut found);
                    platforms.push(PlatformStatus {
                        platform,
                        available: true,
                        code: None,
                        message: None,
                    });
                }
                Err(PlatformFailure::Missing) => platforms.push(PlatformStatus {
                    platform,
                    available: false,
                    code: Some("tool_missing".to_owned()),
                    message: Some(tool_missing_message(platform).to_owned()),
                }),
                Err(PlatformFailure::Failed) => platforms.push(PlatformStatus {
                    platform,
                    available: false,
                    code: Some("tool_failed".to_owned()),
                    message: Some(LIST_FAILED_MESSAGE.to_owned()),
                }),
            }
        }
        Listed { devices, platforms }
    }

    /// One device and the actions it supports now.
    pub async fn detail(&self, id: &str) -> Result<DeviceDetail> {
        let reference = DeviceRef::parse(id).ok_or_else(device_not_found)?;
        let listed = self.listed().await;
        if let Some(error) = unavailable_error(&listed.platforms, reference.platform) {
            return Err(error);
        }
        let ListedDevice { device, .. } = listed
            .devices
            .into_iter()
            .find(|listed| listed.device.id == reference.id)
            .ok_or_else(device_not_found)?;
        let actions = actions_for(&device);
        Ok(DeviceDetail { device, actions })
    }
}
