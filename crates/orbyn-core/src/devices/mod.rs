//! Local devices: the list of Android AVDs and iOS simulators, what each can do
//! now, and the one action route (docs/devices.md, H20-H25).
//!
//! Every command is an argv array from a fixed table in `tools` or
//! `tool_settings_table`; a device id is matched whole against the list this
//! service just built, and only the service's own stored id reaches a process. The
//! tool's output never reaches a client message: errors are fixed copy, and logs
//! carry only the action, device id, exit status and duration.

mod agent_access;
mod agent_device;
mod agent_requests;
mod android_start;
mod elements;
mod emulator;
mod parse;
mod start;
mod state;
#[cfg(test)]
pub(crate) mod test_support;
mod tool_settings;
#[cfg(test)]
mod tool_settings_tests;
mod tools;
mod versions;

#[cfg(test)]
mod android_start_tests;
#[cfg(test)]
mod elements_tests;
#[cfg(test)]
mod start_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod tests;

pub use agent_device::{
    AGENT_DEVICE_NEEDS_NODE_MESSAGE, INSTALL_BUSY_MESSAGE, INSTALL_FAILED_MESSAGE, INTEGRITY,
    InstallOutcome, PACKAGE, TARBALL_URL, VERSION,
};
pub use agent_requests::LONG_POLL;
pub use android_start::{EMULATOR_BOOTING_MESSAGE, EMULATOR_RUNNING_MESSAGE};
pub use start::START_RATE_LIMITED_MESSAGE;

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use orbyn_contracts::{
    Device, DeviceActionInput, DeviceActionOutput, DeviceActionType, DeviceButton, DeviceDetail,
    DeviceList, DeviceOrientation, DevicePlatform, DeviceState, PlatformStatus,
};
use tokio::process::Command;

use crate::error::{CoreError, Result};
use crate::host::process::{CappedOutputError, ManagedChild, resolve};

const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const ACTION_TIMEOUT: Duration = Duration::from_secs(12);
const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a tools write waits for a frame or action already running before `device_busy`.
const WRITE_WAIT: Duration = Duration::from_secs(5);
const STDOUT_CAP: usize = 1024 * 1024;
const STDERR_CAP: usize = 1024 * 1024;
const SCREENSHOT_CAP: usize = 16 * 1024 * 1024;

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
    tools: Tools,
    node: ToolSource,
    timeouts: Timeouts,
    avd_home: Option<PathBuf>,
    /// Where the optional `agent-device` tarball is unpacked: `<data_dir>/devices/agent-device`.
    data_dir: PathBuf,
    busy: Mutex<HashSet<String>>,
    /// The tools writes per tool id that are queued or running, so a person's write is
    /// never turned away by the live screen's frame poll (`write_slot`).
    writers: Mutex<HashMap<String, WriterQueue>>,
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
struct ListedDevice {
    device: Device,
    tool_id: String,
}

struct Listed {
    devices: Vec<ListedDevice>,
    platforms: Vec<PlatformStatus>,
}

impl Default for Devices {
    fn default() -> Self {
        Self::new(crate::app::default_data_dir().unwrap_or(std::env::temp_dir().join("orbyn")))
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

    #[cfg(test)]
    fn for_tests(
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

    async fn listed(&self) -> Listed {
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

    /// One action. The device id must be in the list this call builds; the only
    /// tool id that reaches argv is the adb serial or UDID the tool just reported.
    pub async fn act(&self, id: &str, input: DeviceActionInput) -> Result<DeviceActionOutput> {
        let started = Instant::now();
        let action = input.action_type();
        let reference = DeviceRef::parse(id);
        if !input.is_valid() {
            log_action(
                action.as_str(),
                reference
                    .as_ref()
                    .map_or("invalid", |reference| reference.id.as_str()),
                None,
                started.elapsed(),
            );
            return Err(invalid_action());
        }
        let Some(reference) = reference else {
            log_action(action.as_str(), "invalid", None, started.elapsed());
            return Err(device_not_found());
        };
        let listed = self.listed().await;
        if let Some(error) = unavailable_error(&listed.platforms, reference.platform) {
            log_action(action.as_str(), &reference.id, None, started.elapsed());
            return Err(error);
        }
        let ListedDevice { device, tool_id } = match listed
            .devices
            .into_iter()
            .find(|listed| listed.device.id == reference.id)
        {
            Some(listed) => listed,
            None => {
                log_action(action.as_str(), &reference.id, None, started.elapsed());
                return Err(device_not_found());
            }
        };
        // One writer per tool id: a changing AVD name must not let a second
        // action through for the same emulator.
        // The frame poll yields to a person's tools write: it skips this frame, and the
        // next poll takes the slot once the write is done.
        let busy = match self
            .try_busy_unless_writing(&tool_id, matches!(input, DeviceActionInput::Frame { .. }))
        {
            Ok(busy) => busy,
            Err(error) => {
                log_action(action.as_str(), &reference.id, None, started.elapsed());
                return Err(error);
            }
        };
        let mut exit = None;
        let result = self
            .act_device(&reference, device, &tool_id, &input, &mut exit)
            .await;
        log_action(action.as_str(), &reference.id, exit, started.elapsed());
        drop(busy);
        result
    }

    fn try_busy_unless_writing<'a>(&'a self, id: &str, yields: bool) -> Result<BusyGuard<'a>> {
        if yields {
            let writers = self
                .writers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if writers.contains_key(id) {
                return Err(device_busy());
            }
            // Keep the guard until the slot is taken: a write that registers in
            // between would otherwise find a frame already holding it. `try_busy`
            // is synchronous and takes only the busy lock, so nothing awaits here.
            return self.try_busy(id);
        }
        self.try_busy(id)
    }

    /// A tools write's turn: queue behind earlier writes for this tool id (first come,
    /// first served), then take the busy slot, waiting up to `write_wait` for a frame or
    /// action already in flight. New frames skip while a write is queued, so the wait is
    /// one capture at most.
    async fn write_slot<'a>(&'a self, id: &str) -> Result<WriteSlot<'a>> {
        let deadline = tokio::time::Instant::now() + self.write_wait;
        let gate = {
            let mut writers = self
                .writers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let queue = writers.entry(id.to_owned()).or_default();
            queue.count += 1;
            queue.gate.clone()
        };
        let mut turn = WriterTurn {
            writers: &self.writers,
            id: id.to_owned(),
            gate: None,
        };
        match tokio::time::timeout_at(deadline, gate.lock_owned()).await {
            Ok(held) => turn.gate = Some(held),
            Err(_) => return Err(device_busy()),
        }
        loop {
            match self.try_busy(id) {
                Ok(busy) => {
                    return Ok(WriteSlot {
                        _busy: busy,
                        _turn: turn,
                    });
                }
                Err(error) => {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(error);
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        }
    }

    fn try_busy<'a>(&'a self, id: &str) -> Result<BusyGuard<'a>> {
        let mut busy = self
            .busy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !busy.insert(id.to_owned()) {
            return Err(device_busy());
        }
        Ok(BusyGuard {
            busy: &self.busy,
            id: id.to_owned(),
        })
    }

    async fn act_device(
        &self,
        reference: &DeviceRef,
        device: Device,
        tool_id: &str,
        input: &DeviceActionInput,
        exit: &mut Option<i32>,
    ) -> Result<DeviceActionOutput> {
        if device.state != DeviceState::Booted {
            return Err(device_not_booted());
        }
        if matches!(
            (reference.platform, input),
            (
                DevicePlatform::Ios,
                DeviceActionInput::Rotate { .. }
                    | DeviceActionInput::Tap { .. }
                    | DeviceActionInput::Swipe { .. }
                    | DeviceActionInput::TypeText { .. }
                    | DeviceActionInput::Button {
                        value: DeviceButton::Back | DeviceButton::Recents
                    }
            )
        ) {
            return Err(action_unsupported());
        }
        let folds = matches!(
            input,
            DeviceActionInput::Fold { .. }
                | DeviceActionInput::Unfold { .. }
                | DeviceActionInput::Hinge { .. }
                | DeviceActionInput::HingePreset { .. }
        );
        if folds && !device.foldable {
            return Err(not_foldable());
        }

        let tool = match device.platform {
            DevicePlatform::Android => self.tools.adb.get(),
            DevicePlatform::Ios => self.tools.xcrun.get(),
        }
        .ok_or_else(|| tool_missing(device.platform))?;

        if matches!(input, DeviceActionInput::PowerOff { .. }) {
            self.shutdown_listed(&device, tool_id, exit).await?;
            let device = self.read_back(reference, &device, true).await?;
            return Ok(DeviceActionOutput {
                ok: true,
                device,
                image: None,
            });
        }

        if matches!(
            input,
            DeviceActionInput::Screenshot { .. } | DeviceActionInput::Frame { .. }
        ) {
            let bytes = self
                .capture_screenshot(&tool, &device, tool_id, input, exit)
                .await?;
            let image = base64::engine::general_purpose::STANDARD.encode(&bytes);
            // A frame answers the device row this call already listed. The live screen
            // polls it, so a second list read would double the cost of every poll.
            if matches!(input, DeviceActionInput::Frame { .. }) {
                return Ok(DeviceActionOutput {
                    ok: true,
                    device,
                    image: Some(image),
                });
            }
            let device = self.read_back(reference, &device, false).await?;
            return Ok(DeviceActionOutput {
                ok: true,
                device,
                image: Some(image),
            });
        }

        // A pointer action reads the screen size once, before its input command; the
        // read and the input share the one action timeout. Type text needs no size.
        let mut deadline = None;
        let screen = if matches!(
            input,
            DeviceActionInput::Tap { .. } | DeviceActionInput::Swipe { .. }
        ) {
            let action_deadline = Instant::now() + self.timeouts.action;
            let (width, height) = self
                .read_screen_size(&tool, tool_id, self.timeouts.action, exit)
                .await?;
            deadline = Some(action_deadline);
            Some(Screen::new(width, height, device.orientation))
        } else {
            None
        };
        let commands = tools::action_commands(device.platform, input, tool_id, None, screen)
            .ok_or_else(action_unsupported)?;
        let timeout = deadline.map_or(self.timeouts.action, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        if timeout.is_zero() {
            return Err(tool_timeout());
        }
        self.execute(
            &tool,
            device.platform,
            &commands.argv,
            timeout,
            STDOUT_CAP,
            exit,
        )
        .await?;
        let device = self.read_back(reference, &device, false).await?;
        Ok(DeviceActionOutput {
            ok: true,
            device,
            image: None,
        })
    }

    async fn read_back(
        &self,
        reference: &DeviceRef,
        before: &Device,
        power_off: bool,
    ) -> Result<Device> {
        let listed = self.listed().await;
        if let Some(error) = unavailable_error(&listed.platforms, reference.platform) {
            return Err(error);
        }
        if let Some(device) = listed
            .devices
            .into_iter()
            .find(|listed| listed.device.id == reference.id)
        {
            return Ok(device.device);
        }
        if power_off {
            let mut device = before.clone();
            device.state = DeviceState::Shutdown;
            device.fold = None;
            device.orientation = None;
            return Ok(device);
        }
        Err(device_not_found())
    }

    /// The device's current display size from `wm size`, under the action timeout.
    /// A failed or unparsable read is `tool_failed`; a hang is `tool_timeout`.
    async fn read_screen_size(
        &self,
        tool: &Tool,
        tool_id: &str,
        timeout: Duration,
        exit: &mut Option<i32>,
    ) -> Result<(u32, u32)> {
        let argv = tools::screen_size_command(tool_id);
        let output = self
            .run_tool(tool, &argv, timeout, STDOUT_CAP)
            .await
            .map_err(|error| action_error(error, DevicePlatform::Android))?;
        *exit = output.status.code();
        if !output.status.success() {
            return Err(tool_failed());
        }
        parse::wm_size(&String::from_utf8_lossy(&output.stdout)).ok_or_else(tool_failed)
    }

    async fn capture_screenshot(
        &self,
        tool: &Tool,
        device: &Device,
        tool_id: &str,
        action: &DeviceActionInput,
        exit: &mut Option<i32>,
    ) -> Result<Vec<u8>> {
        if device.platform == DevicePlatform::Android {
            let commands = tools::action_commands(device.platform, action, tool_id, None, None)
                .ok_or_else(action_unsupported)?;
            let bytes = self
                .execute(
                    tool,
                    device.platform,
                    &commands.argv,
                    self.timeouts.screenshot,
                    SCREENSHOT_CAP,
                    exit,
                )
                .await?;
            return png(bytes);
        }

        // `simctl io` writes a file, so the service creates a private directory
        // (0700 on Unix) and removes the whole directory on every exit path.
        let directory =
            std::env::temp_dir().join(format!("orbyn-device-{}", crate::util::new_id()));
        let path = directory.join("screenshot.png");
        if path.to_str().is_none() {
            return Err(tool_failed());
        }
        // Only the unix branch sets a mode, so the binding is immutable on Windows.
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory).map_err(|_| tool_failed())?;
        let _cleanup = ScreenshotDir(directory.clone());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // The create mode is subject to the umask; pin it after creation too.
            std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))
                .map_err(|_| tool_failed())?;
        }
        let commands = tools::action_commands(device.platform, action, tool_id, Some(&path), None)
            .ok_or_else(action_unsupported)?;
        self.execute(
            tool,
            device.platform,
            &commands.argv,
            self.timeouts.screenshot,
            STDOUT_CAP,
            exit,
        )
        .await?;
        // Check the path itself, not what a symlink points at. The directory is
        // private, so only a collaborating tool can plant one here.
        let metadata = std::fs::symlink_metadata(&path).map_err(|_| tool_failed())?;
        if !metadata.file_type().is_file() {
            return Err(tool_failed());
        }
        if metadata.len() > SCREENSHOT_CAP as u64 {
            return Err(tool_output_too_large());
        }
        if metadata.len() == 0 {
            return Err(tool_failed());
        }
        let bytes = std::fs::read(&path).map_err(|_| tool_failed())?;
        png(bytes)
    }

    async fn execute(
        &self,
        tool: &Tool,
        platform: DevicePlatform,
        commands: &[Vec<String>],
        timeout: Duration,
        stdout_cap: usize,
        exit: &mut Option<i32>,
    ) -> Result<Vec<u8>> {
        let deadline = Instant::now() + timeout;
        let mut last = Vec::new();
        for argv in commands {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(tool_timeout());
            }
            let output = self
                .run_tool(tool, argv, remaining, stdout_cap)
                .await
                .map_err(|error| action_error(error, platform))?;
            *exit = output.status.code();
            if !output.status.success() {
                return Err(tool_failed());
            }
            last = output.stdout;
        }
        Ok(last)
    }

    async fn run_tool(
        &self,
        tool: &Tool,
        argv: &[String],
        timeout: Duration,
        stdout_cap: usize,
    ) -> std::result::Result<RunOutput, RunError> {
        // Only a `simctl` call (and the version probe) can need the Xcode folder, and only when the folder
        // the service itself named exists. The folder is never a client value.
        let folder = self
            .xcode_dir
            .as_deref()
            .filter(|dir| dir.is_dir())
            .filter(|_| {
                matches!(
                    argv.first().map(String::as_str),
                    Some("simctl" | "--version")
                ) && std::env::var_os("DEVELOPER_DIR").is_none()
            });
        if let Some(folder) = folder
            && self
                .xcode_dir_needed
                .load(std::sync::atomic::Ordering::Relaxed)
        {
            return self
                .run_tool_once(tool, argv, timeout, stdout_cap, Some(folder))
                .await
                .map(|(output, _)| output);
        }
        let (output, stderr) = self
            .run_tool_once(tool, argv, timeout, stdout_cap, None)
            .await?;
        if let Some(folder) = folder
            && !output.status.success()
            && command_line_tools_only(&stderr)
        {
            let retried = self
                .run_tool_once(tool, argv, timeout, stdout_cap, Some(folder))
                .await
                .map(|(output, _)| output)?;
            if retried.status.success() {
                self.xcode_dir_needed
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            return Ok(retried);
        }
        Ok(output)
    }

    async fn run_tool_once(
        &self,
        tool: &Tool,
        argv: &[String],
        timeout: Duration,
        stdout_cap: usize,
        developer_dir: Option<&Path>,
    ) -> std::result::Result<(RunOutput, Vec<u8>), RunError> {
        let mut command = Command::new(&tool.program);
        command
            .args(&tool.prefix)
            .args(argv)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        crate::host::child_env::for_tool(command.as_std_mut());
        if let Some(dir) = developer_dir {
            command.env("DEVELOPER_DIR", dir);
        }
        let child = match ManagedChild::spawn(command) {
            Ok(child) => child,
            Err(CoreError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(RunError::Missing);
            }
            Err(_) => return Err(RunError::Io),
        };
        match tokio::time::timeout(timeout, child.output_capped(stdout_cap, STDERR_CAP)).await {
            Ok(Ok(output)) => Ok((
                RunOutput {
                    status: output.status,
                    stdout: output.stdout,
                },
                output.stderr,
            )),
            Ok(Err(CappedOutputError::TooLarge)) => Err(RunError::TooLarge),
            Ok(Err(CappedOutputError::Io(_))) => Err(RunError::Io),
            Err(_) => Err(RunError::Timeout),
        }
    }

    async fn android_devices(&self) -> std::result::Result<Vec<ListedDevice>, PlatformFailure> {
        let Some(adb) = self.tools.adb.get() else {
            return Err(PlatformFailure::Missing);
        };
        let Some(emulator) = self.tools.emulator.get() else {
            return Err(PlatformFailure::Missing);
        };
        match tokio::time::timeout(
            self.timeouts.list,
            self.android_devices_inner(&adb, &emulator),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(PlatformFailure::Failed),
        }
    }

    async fn android_devices_inner(
        &self,
        adb: &Tool,
        emulator: &Tool,
    ) -> std::result::Result<Vec<ListedDevice>, PlatformFailure> {
        let attached = self.required(adb, &["devices"]).await?;
        let listed = self.required(emulator, &["-list-avds"]).await?;
        let avds = parse::avd_names(&listed);
        let serials = parse::adb_emulator_serials(&attached);
        let mut named: Vec<(String, Option<String>)> = Vec::new();
        for serial in serials {
            let name = self
                .text(adb, &["-s", &serial, "emu", "avd", "name"])
                .await
                .and_then(|text| parse::first_line(&text))
                .filter(|name| parse::valid_id(&format!("android:{name}")));
            named.push((serial, name));
        }
        // The AVD list cannot be matched to a running emulator whose name the tool
        // will not report. Showing the shutdown list then would draw the same
        // emulator twice, so the booted serial rows are the whole list instead.
        let unnamed = named.iter().any(|(_, name)| name.is_none());
        let mut devices: Vec<ListedDevice> = Vec::new();
        let mut positions: HashMap<String, usize> = HashMap::new();
        if !unnamed {
            for name in avds {
                let id = format!("android:{name}");
                if !parse::valid_id(&id) {
                    continue;
                }
                positions.insert(name.clone(), devices.len());
                devices.push(ListedDevice {
                    device: Device {
                        id,
                        name: name.clone(),
                        platform: DevicePlatform::Android,
                        state: DeviceState::Shutdown,
                        version: String::new(),
                        foldable: self.avd_foldable(&name),
                        fold: None,
                        orientation: None,
                        unresponsive_secs: None,
                        exit_code: None,
                        ended_secs_ago: None,
                    },
                    // Unused while shutdown; the booted row replaces it with the serial.
                    tool_id: name.clone(),
                });
            }
        }

        for (serial, name) in named {
            let name = name.unwrap_or_else(|| serial.clone());
            let id = format!("android:{name}");
            if !parse::valid_id(&id) {
                continue;
            }
            let probe = self.boot_probe(adb, &serial).await;
            if probe != state::Probe::Ready {
                // A device that is starting or silent answers none of the reads below, so the row says only that.
                let (state, unresponsive_secs) = match probe {
                    state::Probe::Frozen { secs } => (DeviceState::Frozen, Some(secs)),
                    _ => (DeviceState::Booting, None),
                };
                let row = ListedDevice {
                    device: Device {
                        id,
                        name: name.clone(),
                        platform: DevicePlatform::Android,
                        state,
                        version: String::new(),
                        foldable: self.avd_foldable(&name),
                        fold: None,
                        orientation: None,
                        unresponsive_secs,
                        exit_code: None,
                        ended_secs_ago: None,
                    },
                    tool_id: serial.clone(),
                };
                match positions.get(&name).copied() {
                    Some(index) => devices[index] = row,
                    None => {
                        positions.insert(name, devices.len());
                        devices.push(row);
                    }
                }
                continue;
            }
            let version = self
                .text(
                    adb,
                    &[
                        "-s",
                        &serial,
                        "shell",
                        "getprop",
                        "ro.build.version.release",
                    ],
                )
                .await
                .and_then(|text| parse::first_line(&text))
                .unwrap_or_default();
            let orientation = self
                .text(adb, &["-s", &serial, "shell", "dumpsys", "input"])
                .await
                .and_then(|text| parse::surface_orientation(&text));
            let (foldable, fold) = self.android_fold(adb, &serial).await;
            let device = ListedDevice {
                device: Device {
                    id,
                    name: name.clone(),
                    platform: DevicePlatform::Android,
                    state: DeviceState::Booted,
                    version,
                    foldable,
                    fold,
                    orientation,
                    unresponsive_secs: None,
                    exit_code: None,
                    ended_secs_ago: None,
                },
                tool_id: serial.clone(),
            };
            if let Some(index) = positions.get(&name).copied() {
                devices[index] = device;
            } else {
                positions.insert(name, devices.len());
                devices.push(device);
            }
        }
        // Rows `adb` does not list: an emulator we started that is coming up, or one that ended on its own.
        self.emulators.adopt();
        self.emulators.overlay(&mut devices);
        Ok(devices)
    }

    async fn android_fold(
        &self,
        adb: &Tool,
        serial: &str,
    ) -> (bool, Option<orbyn_contracts::DeviceFold>) {
        let Some(states) = self
            .text(
                adb,
                &["-s", serial, "shell", "cmd", "device_state", "print-states"],
            )
            .await
            .map(|text| parse::device_states(&text))
        else {
            return (false, None);
        };
        if !parse::supports_fold(&states) {
            return (false, None);
        }
        let current = self
            .text(
                adb,
                &["-s", serial, "shell", "cmd", "device_state", "print-state"],
            )
            .await
            .and_then(|text| parse::current_state_id(&text));
        let angle = self
            .text(adb, &["-s", serial, "emu", "sensor", "get", "hinge-angle0"])
            .await
            .and_then(|text| parse::hinge_angle(&text));
        (true, parse::fold_from_states(&states, current, angle))
    }

    async fn ios_devices(&self) -> std::result::Result<Vec<ListedDevice>, PlatformFailure> {
        let Some(xcrun) = self.tools.xcrun.get() else {
            return Err(PlatformFailure::Missing);
        };
        match tokio::time::timeout(self.timeouts.list, async {
            let text = self
                .required(&xcrun, &["simctl", "list", "devices", "--json"])
                .await?;
            parse::simctl_devices(&text)
                .ok_or(PlatformFailure::Failed)
                .map(|devices| {
                    devices
                        .into_iter()
                        .map(|device| {
                            let tool_id = device
                                .id
                                .split_once(':')
                                .map_or_else(|| device.id.clone(), |(_, raw)| raw.to_owned());
                            ListedDevice { device, tool_id }
                        })
                        .collect()
                })
        })
        .await
        {
            Ok(result) => result,
            Err(_) => Err(PlatformFailure::Failed),
        }
    }

    async fn required(
        &self,
        tool: &Tool,
        argv: &[&str],
    ) -> std::result::Result<String, PlatformFailure> {
        let argv = owned(argv);
        match self
            .run_tool(tool, &argv, self.timeouts.list, STDOUT_CAP)
            .await
        {
            Ok(output) if output.status.success() => {
                Ok(String::from_utf8_lossy(&output.stdout).into_owned())
            }
            Ok(_) | Err(RunError::Timeout | RunError::TooLarge | RunError::Io) => {
                Err(PlatformFailure::Failed)
            }
            Err(RunError::Missing) => Err(PlatformFailure::Missing),
        }
    }

    async fn text(&self, tool: &Tool, argv: &[&str]) -> Option<String> {
        let argv = owned(argv);
        match self
            .run_tool(tool, &argv, self.timeouts.list, STDOUT_CAP)
            .await
        {
            Ok(output) if output.status.success() => {
                Some(String::from_utf8_lossy(&output.stdout).into_owned())
            }
            _ => None,
        }
    }

    fn avd_foldable(&self, name: &str) -> bool {
        let Some(avd_home) = &self.avd_home else {
            return false;
        };
        let Some(path) = parse::avd_config_path(avd_home, name) else {
            return false;
        };
        std::fs::read_to_string(path)
            .map(|text| parse::config_declares_foldable(&text))
            .unwrap_or(false)
    }
}

/// The writes queued or running for one tool id, and the gate that orders them.
#[derive(Default)]
struct WriterQueue {
    count: usize,
    gate: std::sync::Arc<tokio::sync::Mutex<()>>,
}

/// One tools write's place in its queue; dropping it leaves the queue.
struct WriterTurn<'a> {
    writers: &'a Mutex<HashMap<String, WriterQueue>>,
    id: String,
    gate: Option<tokio::sync::OwnedMutexGuard<()>>,
}

impl Drop for WriterTurn<'_> {
    fn drop(&mut self) {
        drop(self.gate.take());
        let mut writers = self
            .writers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(queue) = writers.get_mut(&self.id) {
            queue.count -= 1;
            if queue.count == 0 {
                writers.remove(&self.id);
            }
        }
    }
}

/// The busy slot held by a tools write, with its place in the write queue.
struct WriteSlot<'a> {
    // Held for its Drop.
    _busy: BusyGuard<'a>,
    _turn: WriterTurn<'a>,
}

struct BusyGuard<'a> {
    busy: &'a Mutex<HashSet<String>>,
    id: String,
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        let mut busy = self
            .busy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        busy.remove(&self.id);
    }
}

/// Owns the per-screenshot temporary directory. Removing it removes the PNG and
/// anything the tool may have left beside it, including a planted symlink.
struct ScreenshotDir(PathBuf);

impl Drop for ScreenshotDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy, Debug)]
struct Timeouts {
    list: Duration,
    action: Duration,
    screenshot: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            list: LIST_TIMEOUT,
            action: ACTION_TIMEOUT,
            screenshot: SCREENSHOT_TIMEOUT,
        }
    }
}

#[derive(Clone, Debug)]
struct Tool {
    program: PathBuf,
    prefix: Vec<OsString>,
}

#[derive(Clone, Debug)]
enum ToolSource {
    Named(&'static str),
    #[cfg(test)]
    Fixed(Tool),
}

impl ToolSource {
    fn get(&self) -> Option<Tool> {
        match self {
            Self::Named(name) => resolve(name).map(|resolved| Tool {
                program: resolved.program,
                prefix: resolved.prefix,
            }),
            #[cfg(test)]
            Self::Fixed(tool) => Some(tool.clone()),
        }
    }
}

#[derive(Clone, Debug)]
struct Tools {
    adb: ToolSource,
    emulator: ToolSource,
    xcrun: ToolSource,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            adb: ToolSource::Named("adb"),
            emulator: ToolSource::Named("emulator"),
            xcrun: ToolSource::Named("xcrun"),
        }
    }
}

impl Tools {
    /// Whether one platform's tools are all here: Android needs `adb` and the emulator,
    /// iOS needs `xcrun`.
    fn any_platform(&self) -> bool {
        let adb = self.adb.get().is_some();
        let emulator = self.emulator.get().is_some();
        let xcrun = self.xcrun.get().is_some();
        (adb && emulator) || xcrun
    }
}

#[derive(Clone, Copy, Debug)]
enum PlatformFailure {
    Missing,
    Failed,
}

#[derive(Clone, Debug)]
struct DeviceRef {
    id: String,
    platform: DevicePlatform,
}

impl DeviceRef {
    fn parse(id: &str) -> Option<Self> {
        if !parse::valid_id(id) {
            return None;
        }
        let (prefix, _) = id.split_once(':')?;
        let platform = match prefix {
            "android" => DevicePlatform::Android,
            "ios" => DevicePlatform::Ios,
            _ => return None,
        };
        Some(Self {
            id: id.to_owned(),
            platform,
        })
    }
}

struct RunOutput {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
enum RunError {
    Missing,
    Timeout,
    TooLarge,
    Io,
}

fn owned(argv: &[&str]) -> Vec<String> {
    argv.iter().map(|part| (*part).to_owned()).collect()
}

fn unavailable_error(platforms: &[PlatformStatus], platform: DevicePlatform) -> Option<CoreError> {
    let status = platforms
        .iter()
        .find(|status| status.platform == platform)?;
    if status.available {
        return None;
    }
    if status.code.as_deref() == Some("tool_missing") {
        Some(tool_missing(platform))
    } else {
        Some(tool_failed())
    }
}

/// The screen a pointer action targets, in pixels. `wm size` reports the natural
/// portrait size, so a landscape device swaps the two dimensions.
#[derive(Clone, Copy, Debug)]
struct Screen {
    width: u32,
    height: u32,
}

impl Screen {
    fn new(width: u32, height: u32, orientation: Option<DeviceOrientation>) -> Self {
        if matches!(
            orientation,
            Some(DeviceOrientation::LandscapeLeft | DeviceOrientation::LandscapeRight)
        ) {
            Self {
                width: height,
                height: width,
            }
        } else {
            Self { width, height }
        }
    }

    /// A point from two fractions, rounded to the nearest pixel and clamped to the
    /// screen. The largest pixel coordinate is `dimension - 1`.
    fn point(self, x: f64, y: f64) -> (u32, u32) {
        (pixel(x, self.width), pixel(y, self.height))
    }
}

fn pixel(fraction: f64, dimension: u32) -> u32 {
    let maximum = dimension.saturating_sub(1);
    let value = (fraction * f64::from(maximum)).round();
    value.clamp(0.0, f64::from(maximum)) as u32
}

fn actions_for(device: &Device) -> Vec<DeviceActionType> {
    if device.state != DeviceState::Booted {
        return Vec::new();
    }
    match device.platform {
        DevicePlatform::Android => {
            let mut actions = vec![
                DeviceActionType::Screenshot,
                DeviceActionType::Frame,
                DeviceActionType::Tap,
                DeviceActionType::Swipe,
                DeviceActionType::TypeText,
                DeviceActionType::Rotate,
                DeviceActionType::Button,
                DeviceActionType::PowerOff,
            ];
            if device.foldable {
                actions.extend([
                    DeviceActionType::Fold,
                    DeviceActionType::Unfold,
                    DeviceActionType::Hinge,
                    DeviceActionType::HingePreset,
                ]);
            }
            actions
        }
        DevicePlatform::Ios => vec![
            DeviceActionType::Screenshot,
            DeviceActionType::Frame,
            DeviceActionType::Button,
            DeviceActionType::PowerOff,
        ],
    }
}

fn png(bytes: Vec<u8>) -> Result<Vec<u8>> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(bytes)
    } else {
        Err(tool_failed())
    }
}

fn action_error(error: RunError, platform: DevicePlatform) -> CoreError {
    match error {
        RunError::Missing => tool_missing(platform),
        RunError::Timeout => tool_timeout(),
        RunError::TooLarge => tool_output_too_large(),
        RunError::Io => tool_failed(),
    }
}

/// The whole log line for one action: no body, image, path or tool output has a
/// field here, so none can reach the log.
#[derive(Debug)]
struct ActionLog<'a> {
    action: &'a str,
    device: &'a str,
    exit: Option<i32>,
    duration_ms: u64,
}

impl<'a> ActionLog<'a> {
    fn new(action: &'a str, device: &'a str, exit: Option<i32>, duration: Duration) -> Self {
        Self {
            action,
            device,
            exit,
            duration_ms: duration.as_millis() as u64,
        }
    }

    fn fields(&self) -> (&'a str, &'a str, Option<i32>, u64) {
        (self.action, self.device, self.exit, self.duration_ms)
    }
}

fn log_action(action: &str, device: &str, exit: Option<i32>, duration: Duration) {
    let entry = ActionLog::new(action, device, exit, duration);
    let (action, device, exit, duration_ms) = entry.fields();
    tracing::info!(
        action,
        device,
        exit = ?exit,
        duration_ms,
        "device action"
    );
}

fn refusal(status: u16, code: &'static str, message: &str) -> CoreError {
    CoreError::Refused {
        status,
        code,
        message: message.to_owned(),
        detail: serde_json::Value::Null,
    }
}

fn invalid_action() -> CoreError {
    refusal(400, "invalid_action", INVALID_ACTION_MESSAGE)
}

fn device_not_found() -> CoreError {
    refusal(404, "device_not_found", DEVICE_NOT_FOUND_MESSAGE)
}

fn tool_missing(platform: DevicePlatform) -> CoreError {
    refusal(409, "tool_missing", tool_missing_message(platform))
}

fn device_not_booted() -> CoreError {
    refusal(409, "device_not_booted", DEVICE_NOT_BOOTED_MESSAGE)
}

fn device_busy() -> CoreError {
    refusal(409, "device_busy", DEVICE_BUSY_MESSAGE)
}

fn not_foldable() -> CoreError {
    refusal(422, "not_foldable", NOT_FOLDABLE_MESSAGE)
}

fn action_unsupported() -> CoreError {
    refusal(422, "action_unsupported", ACTION_UNSUPPORTED_MESSAGE)
}

fn tool_failed() -> CoreError {
    refusal(502, "tool_failed", TOOL_FAILED_MESSAGE)
}

fn tool_timeout() -> CoreError {
    refusal(504, "tool_timeout", TOOL_TIMEOUT_MESSAGE)
}

fn tool_output_too_large() -> CoreError {
    refusal(413, "tool_output_too_large", TOOL_OUTPUT_TOO_LARGE_MESSAGE)
}

/// Where Xcode keeps its developer folder on a Mac. `xcrun simctl` fails when `xcode-select` points at the
/// command-line tools instead; the service then retries with this folder, if it exists.
fn default_xcode_dir() -> Option<PathBuf> {
    cfg!(target_os = "macos").then(|| PathBuf::from("/Applications/Xcode.app/Contents/Developer"))
}

/// Whether a failed `xcrun` says the active developer folder is not Xcode (the command-line tools, or none), the
/// one failure the Xcode folder fixes. The text is read here and never shown.
fn command_line_tools_only(stderr: &[u8]) -> bool {
    let text = String::from_utf8_lossy(stderr);
    text.contains("requires Xcode")
        || text.contains("active developer directory")
        || text.contains("unable to find utility")
}

fn default_avd_home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ANDROID_AVD_HOME") {
        return Some(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::var_os("ANDROID_USER_HOME") {
        return Some(PathBuf::from(dir).join("avd"));
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        return Some(PathBuf::from(home).join(".android").join("avd"));
    }
    std::env::var_os("ANDROID_SDK_HOME")
        .map(|home| PathBuf::from(home).join(".android").join("avd"))
}
