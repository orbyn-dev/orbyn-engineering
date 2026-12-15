//! Local devices and the actions a person can take on them (docs/devices.md).
//!
//! The service lists Android AVDs and iOS simulators from the platform tools and
//! never stores the list. An action is typed and carries no device id: the path
//! names the device.
//!
//! The Device tools drawer's read, typed change and iOS push are contracted
//! below, and their routes are built and tested: the read is Local, the change
//! and the push are Person-only. Not verified: no real `adb` or `simctl` run
//! backs any of it.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// The platform tools that own a device.
pub enum DevicePlatform {
    Android,
    Ios,
}
}

wire_enum! {
/// The state of a device. `Booted` and `Shutdown` come straight from the platform tool. `Booting` is a device the tool
/// lists as starting up (iOS `Booting`) or an Android emulator that answers but has not finished starting. `Frozen` is an
/// Android emulator `adb` lists that has not answered a read for some seconds (`unresponsive_secs` says how many). `Crashed`
/// is an Android emulator the service started that ended with a failure it was not asked to cause (`exit_code` and
/// `ended_secs_ago` when known); iOS never sends it. T3 has `booted: boolean`.
pub enum DeviceState {
    Booted,
    Shutdown,
    Booting,
    Frozen,
    Crashed,
}
}

wire_enum! {
/// How a foldable is folded, as the tool names it. `flipped` and `tent` are read
/// only; this contract never sets them.
pub enum FoldPosture {
    Closed,
    HalfOpened,
    Opened,
    Flipped,
    Tent,
}
}

wire_enum! {
/// The display's current rotation.
pub enum DeviceOrientation {
    Portrait,
    LandscapeLeft,
    PortraitUpsideDown,
    LandscapeRight,
}
}

wire! {
/// A foldable's posture and hinge angle. Present only when the device is foldable
/// and booted; a field is `null` when the tool reports no value.
#[serde(deny_unknown_fields)]
pub struct DeviceFold {
    pub posture: Option<FoldPosture>,
    pub hinge_angle: Option<f64>,
}
}

wire! {
/// One local AVD or simulator. Ids are the service's own: `android:<avd>` or
/// `ios:<udid>`. The list is rebuilt from the platform tools on every read.
#[serde(deny_unknown_fields)]
pub struct Device {
    /// At most 256 characters; never comes from the client.
    pub id: String,
    pub name: String,
    pub platform: DevicePlatform,
    pub state: DeviceState,
    /// The OS version, empty when the tool does not report it.
    pub version: String,
    /// Proved from the tool, never from the device's display name.
    pub foldable: bool,
    /// Only when `foldable` and `state` is `booted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub fold: Option<DeviceFold>,
    /// The current orientation, when the device is booted and the tool reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub orientation: Option<DeviceOrientation>,
    /// `Frozen` only: whole seconds the device has not answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unresponsive_secs: Option<u32>,
    /// `Crashed` only, when the tool reported it: the process's exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub exit_code: Option<i32>,
    /// `Crashed` only, when known: whole seconds since it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ended_secs_ago: Option<u32>,
}
}

wire! {
/// Whether a platform's tools exist and the list could be read.
#[serde(deny_unknown_fields)]
pub struct PlatformStatus {
    pub platform: DevicePlatform,
    pub available: bool,
    /// `tool_missing` or `tool_failed` when `available` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub code: Option<String>,
    /// Fixed copy for the code, never raw tool output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub message: Option<String>,
}
}

wire! {
/// `GET /api/devices`.
#[serde(deny_unknown_fields)]
pub struct DeviceList {
    pub devices: Vec<Device>,
    pub platforms: Vec<PlatformStatus>,
}
}

wire! {
/// `GET /api/devices/{id}`: the device's own fields, flat, plus the actions it
/// supports right now. The web reads `detail.id` and `detail.actions`.
pub struct DeviceDetail {
    #[serde(flatten)]
    #[ts(flatten)]
    pub device: Device,
    pub actions: Vec<DeviceActionType>,
}
}

wire! {
/// The answer to every action. `image` is a base64 PNG, present only for a
/// `screenshot` or `frame` and capped at 16 MiB before encoding.
#[serde(deny_unknown_fields)]
pub struct DeviceActionOutput {
    pub ok: bool,
    pub device: Device,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub image: Option<String>,
}
}

mod actions;
mod agent;
#[cfg(test)]
mod tests;
mod tools;

pub use actions::*;
pub use agent::*;
pub use tools::*;
