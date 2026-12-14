use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use orbyn_contracts::{
    Device, DeviceActionType, DeviceOrientation, DevicePlatform, DeviceState, PlatformStatus,
};

use super::*;
use crate::error::{CoreError, Result};
use crate::host::process::resolve;

#[derive(Default)]
pub(in crate::devices) struct WriterQueue {
    pub(in crate::devices) count: usize,
    pub(in crate::devices) gate: std::sync::Arc<tokio::sync::Mutex<()>>,
}

/// One tools write's place in its queue; dropping it leaves the queue.
pub(in crate::devices) struct WriterTurn<'a> {
    pub(in crate::devices) writers: &'a Mutex<HashMap<String, WriterQueue>>,
    pub(in crate::devices) id: String,
    pub(in crate::devices) gate: Option<tokio::sync::OwnedMutexGuard<()>>,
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
pub(in crate::devices) struct WriteSlot<'a> {
    // Held for its Drop.
    pub(in crate::devices) _busy: BusyGuard<'a>,
    pub(in crate::devices) _turn: WriterTurn<'a>,
}

pub(in crate::devices) struct BusyGuard<'a> {
    pub(in crate::devices) busy: &'a Mutex<HashSet<String>>,
    pub(in crate::devices) id: String,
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
pub(in crate::devices) struct ScreenshotDir(pub(in crate::devices) PathBuf);

impl Drop for ScreenshotDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::devices) struct Timeouts {
    pub(in crate::devices) list: Duration,
    pub(in crate::devices) action: Duration,
    pub(in crate::devices) screenshot: Duration,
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
pub(in crate::devices) struct Tool {
    pub(in crate::devices) program: PathBuf,
    pub(in crate::devices) prefix: Vec<OsString>,
}

#[derive(Clone, Debug)]
pub(in crate::devices) enum ToolSource {
    Named(&'static str),
    #[cfg(test)]
    Fixed(Tool),
}

impl ToolSource {
    pub(in crate::devices) fn get(&self) -> Option<Tool> {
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
pub(in crate::devices) struct Tools {
    pub(in crate::devices) adb: ToolSource,
    pub(in crate::devices) emulator: ToolSource,
    pub(in crate::devices) xcrun: ToolSource,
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
    pub(in crate::devices) fn any_platform(&self) -> bool {
        let adb = self.adb.get().is_some();
        let emulator = self.emulator.get().is_some();
        let xcrun = self.xcrun.get().is_some();
        (adb && emulator) || xcrun
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::devices) enum PlatformFailure {
    Missing,
    Failed,
}

#[derive(Clone, Debug)]
pub(in crate::devices) struct DeviceRef {
    pub(in crate::devices) id: String,
    pub(in crate::devices) platform: DevicePlatform,
}

impl DeviceRef {
    pub(in crate::devices) fn parse(id: &str) -> Option<Self> {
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

pub(in crate::devices) struct RunOutput {
    pub(in crate::devices) status: std::process::ExitStatus,
    pub(in crate::devices) stdout: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::devices) enum RunError {
    Missing,
    Timeout,
    TooLarge,
    Io,
}

pub(in crate::devices) fn owned(argv: &[&str]) -> Vec<String> {
    argv.iter().map(|part| (*part).to_owned()).collect()
}

pub(in crate::devices) fn unavailable_error(
    platforms: &[PlatformStatus],
    platform: DevicePlatform,
) -> Option<CoreError> {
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
pub(in crate::devices) struct Screen {
    width: u32,
    height: u32,
}

impl Screen {
    pub(in crate::devices) fn new(
        width: u32,
        height: u32,
        orientation: Option<DeviceOrientation>,
    ) -> Self {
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
    pub(in crate::devices) fn point(self, x: f64, y: f64) -> (u32, u32) {
        (pixel(x, self.width), pixel(y, self.height))
    }
}

pub(in crate::devices) fn pixel(fraction: f64, dimension: u32) -> u32 {
    let maximum = dimension.saturating_sub(1);
    let value = (fraction * f64::from(maximum)).round();
    value.clamp(0.0, f64::from(maximum)) as u32
}

pub(in crate::devices) fn actions_for(device: &Device) -> Vec<DeviceActionType> {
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

pub(in crate::devices) fn png(bytes: Vec<u8>) -> Result<Vec<u8>> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(bytes)
    } else {
        Err(tool_failed())
    }
}

pub(in crate::devices) fn action_error(error: RunError, platform: DevicePlatform) -> CoreError {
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
pub(in crate::devices) struct ActionLog<'a> {
    action: &'a str,
    device: &'a str,
    exit: Option<i32>,
    duration_ms: u64,
}

impl<'a> ActionLog<'a> {
    pub(in crate::devices) fn new(
        action: &'a str,
        device: &'a str,
        exit: Option<i32>,
        duration: Duration,
    ) -> Self {
        Self {
            action,
            device,
            exit,
            duration_ms: duration.as_millis() as u64,
        }
    }

    pub(in crate::devices) fn fields(&self) -> (&'a str, &'a str, Option<i32>, u64) {
        (self.action, self.device, self.exit, self.duration_ms)
    }
}

pub(in crate::devices) fn log_action(
    action: &str,
    device: &str,
    exit: Option<i32>,
    duration: Duration,
) {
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

pub(in crate::devices) fn refusal(status: u16, code: &'static str, message: &str) -> CoreError {
    CoreError::Refused {
        status,
        code,
        message: message.to_owned(),
        detail: serde_json::Value::Null,
    }
}

pub(in crate::devices) fn invalid_action() -> CoreError {
    refusal(400, "invalid_action", INVALID_ACTION_MESSAGE)
}

pub(in crate::devices) fn device_not_found() -> CoreError {
    refusal(404, "device_not_found", DEVICE_NOT_FOUND_MESSAGE)
}

pub(in crate::devices) fn tool_missing(platform: DevicePlatform) -> CoreError {
    refusal(409, "tool_missing", tool_missing_message(platform))
}

pub(in crate::devices) fn device_not_booted() -> CoreError {
    refusal(409, "device_not_booted", DEVICE_NOT_BOOTED_MESSAGE)
}

pub(in crate::devices) fn device_busy() -> CoreError {
    refusal(409, "device_busy", DEVICE_BUSY_MESSAGE)
}

pub(in crate::devices) fn not_foldable() -> CoreError {
    refusal(422, "not_foldable", NOT_FOLDABLE_MESSAGE)
}

pub(in crate::devices) fn action_unsupported() -> CoreError {
    refusal(422, "action_unsupported", ACTION_UNSUPPORTED_MESSAGE)
}

pub(in crate::devices) fn tool_failed() -> CoreError {
    refusal(502, "tool_failed", TOOL_FAILED_MESSAGE)
}

pub(in crate::devices) fn tool_timeout() -> CoreError {
    refusal(504, "tool_timeout", TOOL_TIMEOUT_MESSAGE)
}

pub(in crate::devices) fn tool_output_too_large() -> CoreError {
    refusal(413, "tool_output_too_large", TOOL_OUTPUT_TOO_LARGE_MESSAGE)
}

/// Where Xcode keeps its developer folder on a Mac. `xcrun simctl` fails when `xcode-select` points at the
/// command-line tools instead; the service then retries with this folder, if it exists.
pub(in crate::devices) fn default_avd_home() -> Option<PathBuf> {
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
