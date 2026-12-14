use std::process::Stdio;
use std::time::{Duration, Instant};

use base64::Engine as _;
use orbyn_contracts::{Device, DeviceActionInput, DeviceActionOutput, DevicePlatform, DeviceState};
use tokio::process::Command;

use super::*;
use crate::error::{CoreError, Result};
use crate::host::process::{CappedOutputError, ManagedChild};

impl Devices {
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

    pub(in crate::devices) fn try_busy_unless_writing<'a>(
        &'a self,
        id: &str,
        yields: bool,
    ) -> Result<BusyGuard<'a>> {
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
    pub(in crate::devices) async fn write_slot<'a>(&'a self, id: &str) -> Result<WriteSlot<'a>> {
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

    pub(in crate::devices) fn try_busy<'a>(&'a self, id: &str) -> Result<BusyGuard<'a>> {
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

    pub(in crate::devices) async fn read_back(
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

    pub(in crate::devices) async fn execute(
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

    pub(in crate::devices) async fn run_tool(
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

    pub(in crate::devices) async fn required(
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

    pub(in crate::devices) async fn text(&self, tool: &Tool, argv: &[&str]) -> Option<String> {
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
}
