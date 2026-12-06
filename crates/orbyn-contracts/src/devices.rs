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

wire_enum! {
/// One action type. The list is closed: the body's `type` selects exactly one.
pub enum DeviceActionType {
    Screenshot,
    Frame,
    Tap,
    Swipe,
    TypeText,
    Rotate,
    Button,
    PowerOff,
    Fold,
    Unfold,
    Hinge,
    HingePreset,
}
}

wire_enum! {
/// A hardware button an action presses.
pub enum DeviceButton {
    Home,
    Back,
    Recents,
}
}

wire_enum! {
/// A named hinge position. The angle is the service's, never the client's.
pub enum HingePreset {
    Closed,
    HalfOpen,
    Open,
}
}

wire! {
/// The typed body of `POST /api/devices/{id}/actions`. The body never carries a
/// device id; unknown fields are refused. `hinge.angle` is an integer 1 to 179;
/// pointer coordinates are finite fractions of the screen in 0 to 1, and
/// `type_text.text` is 1 to 200 characters of the safe typing set.
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DeviceActionInput {
    Screenshot {},
    Frame {},
    Tap { x: f64, y: f64 },
    Swipe {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        duration_ms: i32,
    },
    TypeText { text: String },
    Rotate { value: DeviceOrientation },
    Button { value: DeviceButton },
    PowerOff {},
    Fold {},
    Unfold {},
    Hinge { angle: i32 },
    HingePreset { preset: HingePreset },
}
}

impl DeviceActionInput {
    pub fn action_type(&self) -> DeviceActionType {
        match self {
            Self::Screenshot { .. } => DeviceActionType::Screenshot,
            Self::Frame { .. } => DeviceActionType::Frame,
            Self::Tap { .. } => DeviceActionType::Tap,
            Self::Swipe { .. } => DeviceActionType::Swipe,
            Self::TypeText { .. } => DeviceActionType::TypeText,
            Self::Rotate { .. } => DeviceActionType::Rotate,
            Self::Button { .. } => DeviceActionType::Button,
            Self::PowerOff { .. } => DeviceActionType::PowerOff,
            Self::Fold { .. } => DeviceActionType::Fold,
            Self::Unfold { .. } => DeviceActionType::Unfold,
            Self::Hinge { .. } => DeviceActionType::Hinge,
            Self::HingePreset { .. } => DeviceActionType::HingePreset,
        }
    }

    /// The values the schema itself refuses before any process starts.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Tap { x, y } => fraction(*x) && fraction(*y),
            Self::Swipe {
                x1,
                y1,
                x2,
                y2,
                duration_ms,
            } => {
                fraction(*x1)
                    && fraction(*y1)
                    && fraction(*x2)
                    && fraction(*y2)
                    && (50..=2000).contains(duration_ms)
            }
            Self::TypeText { text } => {
                let length = text.chars().count();
                (1..=200).contains(&length) && text.chars().all(typing_character)
            }
            Self::Hinge { angle } => (1..=179).contains(angle),
            _ => true,
        }
    }
}

/// A pointer coordinate is a finite fraction of a screen dimension.
fn fraction(value: f64) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

/// The characters `adb shell input text` can carry without becoming shell syntax
/// when `adb` joins the argv into one device-shell string.
fn typing_character(character: char) -> bool {
    character.is_ascii_alphanumeric()
        || matches!(
            character,
            ' ' | '.' | ',' | '_' | '-' | '@' | ':' | '/' | '+' | '=' | '\n'
        )
}

impl DeviceActionType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Screenshot => "screenshot",
            Self::Frame => "frame",
            Self::Tap => "tap",
            Self::Swipe => "swipe",
            Self::TypeText => "type_text",
            Self::Rotate => "rotate",
            Self::Button => "button",
            Self::PowerOff => "power_off",
            Self::Fold => "fold",
            Self::Unfold => "unfold",
            Self::Hinge => "hinge",
            Self::HingePreset => "hinge_preset",
        }
    }
}

wire_enum! {
/// What one tool row's inspection found. `update` needs a tested-version pin, which
/// this contract does not have.
pub enum DeviceToolState {
    Ready,
    Missing,
    Update,
    Failed,
}
}

wire! {
/// One row of `GET /api/devices/tools`: a platform tool the device service already
/// inspects, or the optional `agent-device`. No field is a path or a command.
#[serde(deny_unknown_fields)]
pub struct DeviceToolRow {
    /// A fixed id from the service, never used as a command or a selector.
    pub id: String,
    pub name: String,
    /// Required tools are the platform's own; `agent-device` is optional.
    pub required: bool,
    pub state: DeviceToolState,
    /// The version the tool reports, or the pinned `agent-device` version; absent
    /// when a platform tool is missing or its version could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
    /// A plain sentence for a failed row, never raw tool output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}
}

wire! {
/// `GET /api/devices/tools`.
#[serde(deny_unknown_fields)]
pub struct DeviceToolList {
    pub tools: Vec<DeviceToolRow>,
    /// When the service read the tool rows, as an RFC 3339 UTC timestamp.
    pub checked_at: String,
}
}

wire_enum! {
/// `POST /api/devices/tools/agent-device/install`'s outcome. A failed install is a
/// normal answer: the files were refused or the download failed and nothing is installed.
pub enum DeviceToolInstallState {
    Done,
    Failed,
}
}

wire! {
/// The answer to the one install Orbyn runs. `error` is fixed copy, never raw
/// download or archive output; `version` is the pin that was attempted.
#[serde(deny_unknown_fields)]
pub struct DeviceToolInstallResult {
    pub state: DeviceToolInstallState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}
}

wire_enum! {
/// How long an agent's answer lasts. `once` covers one command; `thread` lasts
/// until the thread closes or the person revokes it.
pub enum AgentGrantScope {
    Once,
    Thread,
}
}

wire_enum! {
/// Who answered an agent's request: the person at the desktop, or the lead path.
pub enum AgentGrantBy {
    Person,
    Lead,
}
}

wire_enum! {
/// The state of one agent device request as the shim waits on it.
pub enum AgentDeviceStatus {
    Waiting,
    Once,
    Thread,
    Denied,
}
}

wire_enum! {
/// The person's answer to one request: this command only, this thread, or no.
pub enum AgentDeviceDecision {
    Once,
    Thread,
    Deny,
}
}

wire! {
/// `POST /api/devices/agent-access/requests`: the shim names the device and
/// agent; the thread comes from the per-run token, never the body.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceRequestInput {
    pub device: String,
    pub agent: String,
}
}

wire! {
/// The answer to opening a request. `waiting` means the shim should poll;
/// `once`, `thread` or `denied` means the request was already answered by an
/// existing grant or the lead path.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceOpened {
    pub id: String,
    pub status: AgentDeviceStatus,
}
}

wire! {
/// `GET /api/devices/agent-access/requests/{id}`: the answer, after a long poll.
/// A denial may carry the words the person gave; they are read once.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceState {
    pub status: AgentDeviceStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reply: Option<String>,
}
}

wire! {
/// `POST /api/devices/agent-access/requests/{id}/answer`: a person's decision
/// and, for a denial, the words the agent reads.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceAnswer {
    pub decision: AgentDeviceDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reply: Option<String>,
}
}

wire! {
/// `PUT /api/devices/agent-access`: the person's switch. A write that turns it
/// on is refused while agent device access stays unbuilt.
#[serde(deny_unknown_fields)]
pub struct AgentAccessSetting {
    pub enabled: bool,
}
}

wire! {
/// One waiting request for an agent to use a device.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceRequest {
    pub id: String,
    pub agent: String,
    pub device: String,
    pub thread: Option<String>,
}
}

wire! {
/// One answer that lets an agent use a device.
#[serde(deny_unknown_fields)]
pub struct AgentDeviceGrant {
    pub agent: String,
    pub device: String,
    pub scope: AgentGrantScope,
    pub thread: Option<String>,
    /// `lead` when the lead path answered; absent for a person's answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub by: Option<AgentGrantBy>,
    /// The mode the answer was made under, when the service records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mode: Option<String>,
    /// The person has taken the device over (frame device-agent-paused): the agent's requests are refused until they
    /// hand it back.
    #[serde(default)]
    pub paused: bool,
}
}

wire! {
/// `PUT /api/devices/agent-access/grant/paused`: take a device over from the agent that holds a grant for it, or hand
/// it back. The grant itself stays.
#[serde(deny_unknown_fields)]
pub struct AgentGrantPause {
    pub thread: String,
    pub device: String,
    pub paused: bool,
}
}

wire! {
/// `GET /api/devices/agent-access`: H27's one state. `enabled` is true only when
/// the setting is on and the optional agent-device CLI is ready.
#[serde(deny_unknown_fields)]
pub struct AgentAccessState {
    pub enabled: bool,
    pub request: Option<AgentDeviceRequest>,
    /// Every waiting device request, oldest first (Pass 515). Empty when none wait.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<AgentDeviceRequest>>")]
    pub requests: Vec<AgentDeviceRequest>,
    pub grant: Option<AgentDeviceGrant>,
    /// A plain sentence the service gives when access could be on but is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}
}

wire_enum! {
/// A control the Device tools drawer offers for a device. A platform that cannot
/// do a control leaves it out of `DeviceToolsState::controls`, so the row is
/// hidden, never disabled. Not verified: no real `adb` or `simctl` run backs
/// these controls.
pub enum ToolControl {
    Appearance,
    IncreaseContrast,
    ReduceMotion,
    TextSize,
    Bold,
    Location,
    Permissions,
    Push,
}
}

wire_enum! {
/// The device's light or dark appearance. Not verified: no real `adb` or
/// `simctl` run backs this setting.
pub enum AppearanceMode {
    Light,
    Dark,
}
}

wire_enum! {
/// What a permission change asks the platform to do: grant it, revoke it, or
/// reset it so the app asks again. Not verified: no real `adb` or `simctl` run
/// backs these changes.
pub enum PermissionDecision {
    Grant,
    Revoke,
    Reset,
}
}

wire! {
/// The appearance read from the device. A field the platform cannot read is
/// `None`, drawn as Unknown, never guessed. Not verified: no real `adb` or
/// `simctl` run backs these controls.
#[serde(deny_unknown_fields)]
pub struct ToolsAppearance {
    /// The device's mode, or `None` when it cannot be read.
    pub mode: Option<AppearanceMode>,
    /// The device's increase-contrast setting, or `None` when it cannot be read.
    pub increase_contrast: Option<bool>,
    /// The device's reduce-motion setting. `None` on iOS, whose row is hidden.
    pub reduce_motion: Option<bool>,
}
}

wire! {
/// The device's text size on the one 12-step scale both platforms share: step 1
/// is smallest, step 12 largest, and step 3 is Default. The service maps the
/// step to the platform's own value through fixed tables: Android's
/// `font_scale` values and iOS's content-size categories. Not verified: no real
/// `adb` or `simctl` run backs this control.
#[serde(deny_unknown_fields)]
pub struct ToolsText {
    /// The step, 1 to 12.
    pub step: u8,
    /// The service's fixed name for the step on the shared scale, such as `Large`.
    pub name: String,
    /// The device's bold setting. `None` where the platform has no bold control
    /// (iOS and Android today), so the row is hidden.
    pub bold: Option<bool>,
}
}

wire! {
/// The device's simulated location. `place` names a preset from the service's
/// own table; `latitude` and `longitude` are free coordinates, which the service
/// validates in -90..=90 and -180..=180. A field the platform cannot read is
/// `None`, drawn as Unknown, never guessed. Not verified: no real `adb` or
/// `simctl` run backs this control.
#[serde(deny_unknown_fields)]
pub struct ToolsLocation {
    /// The selected preset's name, or `None` when no preset is set.
    pub place: Option<String>,
    /// The free latitude, in -90..=90, or `None` when not set.
    pub latitude: Option<f64>,
    /// The free longitude, in -180..=180, or `None` when not set.
    pub longitude: Option<f64>,
    /// The preset names the service offers for this platform.
    pub places: Vec<String>,
}
}

wire! {
/// One row of a platform's fixed permission list. `id` and `name` come from the
/// service's list; `app` is an installed bundle or package id, never free text.
/// A field the platform cannot read is `None`, drawn as Unknown, never guessed.
/// Not verified: no real `adb` or `simctl` run backs these rows.
#[serde(deny_unknown_fields)]
pub struct ToolsPermission {
    /// A fixed permission id from the service, never used as free text.
    pub id: String,
    /// The service's fixed label for `id`.
    pub name: String,
    /// The installed bundle or package id this row applies to.
    pub app: String,
    /// Whether the app has asked at least once, or `None` when not readable.
    pub asked_once: Option<bool>,
    /// The device's current answer, or `None` when the platform cannot read it.
    pub decision: Option<PermissionDecision>,
}
}

wire! {
/// The push part of the tools state: the installed bundle ids the simulator
/// reports. Android answers an empty list and leaves `push` out of `controls`.
/// Not verified: no real `simctl` run backs this list.
#[serde(deny_unknown_fields)]
pub struct ToolsPush {
    /// The installed bundle ids the simulator reports.
    pub apps: Vec<String>,
}
}

wire! {
/// `GET /api/devices/{id}/tools`: the device's own tools settings, read back.
/// A Local read; the web drawer reads it. `controls` lists what the device
/// offers, so a row the platform cannot do is hidden, never disabled. A field
/// the platform cannot read is `None`, drawn as Unknown, never guessed. Not
/// verified: no real `adb` or `simctl` run backs these controls.
#[serde(deny_unknown_fields)]
pub struct DeviceToolsState {
    /// The controls this device offers. A control not listed is hidden.
    pub controls: Vec<ToolControl>,
    /// The device's appearance, with `None` where it cannot be read.
    pub appearance: ToolsAppearance,
    /// The device's text size and bold setting.
    pub text: ToolsText,
    /// The device's simulated location and the preset names it can use.
    pub location: ToolsLocation,
    /// The fixed permission rows for the device's platform.
    pub permissions: Vec<ToolsPermission>,
    /// The installed bundle ids for push; empty on Android.
    pub push: ToolsPush,
    // Show elements stays Planned on both platforms: no real tree read backs it,
    // so there is no accessibility state here. When one exists, add an
    // accessibility field after `text` and a `show_elements` change below.
}
}

wire! {
/// `PUT /api/devices/{id}/tools`: one typed change, after which the service
/// reads the state back. Person-only, and the web drawer sends each press here.
/// `location` names a preset or carries free coordinates; the service validates
/// the ranges in core, and Android answers `action_unsupported` for a clear.
/// `app` is an installed bundle or package id, so no client text reaches argv.
/// Not verified: no real `adb` or `simctl` run backs these changes.
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DeviceToolChange {
    Appearance { mode: AppearanceMode },
    IncreaseContrast { on: bool },
    ReduceMotion { on: bool },
    TextSize { step: u8 },
    /// Contracted and not implemented: neither platform offers a bold control,
    /// so no drawer sends this and core answers `action_unsupported`.
    Bold { on: bool },
    // Show elements stays Planned on both platforms. When a live accessibility
    // tree exists, add `ShowElements { on: bool }` here.
    Location {
        place: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        latitude: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        longitude: Option<f64>,
    },
    Permission {
        app: String,
        id: String,
        decision: PermissionDecision,
    },
}
}

wire! {
/// `POST /api/devices/{id}/push`: the body of the iOS-only push. Person-only,
/// and the web drawer sends it. `app` is an installed bundle id from the
/// state's push list, and `payload` is APNs JSON with an `aps` dictionary,
/// capped at 4000 characters in core. Not verified: no real `simctl` run backs
/// this request.
#[serde(deny_unknown_fields)]
pub struct PushRequest {
    /// An installed bundle id from `ToolsPush::apps`, never free text.
    pub app: String,
    /// APNs JSON with an `aps` dictionary, at most 4000 characters.
    pub payload: String,
}
}

wire! {
/// The answer to `POST /api/devices/{id}/push`: whether the simulator accepted
/// the notification. `reason` is the platform's fixed failure sentence, never
/// raw tool output, and it is absent when `ok` is true. Not verified: no real
/// `simctl` run backs this answer.
#[serde(deny_unknown_fields)]
pub struct PushOutcome {
    /// Whether the simulator accepted the notification.
    pub ok: bool,
    /// The platform's fixed failure sentence, absent when `ok`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}
}

wire! {
/// The pixel box of one on-screen element, in the device's own screen pixels.
/// Not verified: no real `adb` run backs this read.
#[serde(deny_unknown_fields)]
pub struct ElementBounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
}

wire! {
/// One element the device is showing: its label (the accessibility description,
/// else its text), its role (the widget class without its package) and its box.
/// The label is cut and has secrets hidden before it is sent. Not verified: no
/// real `adb` run backs this read.
#[serde(deny_unknown_fields)]
pub struct DeviceElement {
    pub label: String,
    pub role: String,
    pub bounds: ElementBounds,
}
}

wire! {
/// `GET /api/devices/{id}/elements`: the labelled elements on the Android
/// screen now (show elements, H26), at most 500 and in screen-tree order.
/// `truncated` is true when more were on screen than were sent. iOS has no read
/// and answers `action_unsupported`. A Local read. Not verified: no real `adb`
/// run backs this read.
#[serde(deny_unknown_fields)]
pub struct DeviceElements {
    pub elements: Vec<DeviceElement>,
    pub truncated: bool,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_action_is_tagged_and_unknown_fields_are_refused() {
        for body in [
            json!({ "type": "screenshot" }),
            json!({ "type": "frame" }),
            json!({ "type": "tap", "x": 0.5, "y": 0.25 }),
            json!({
                "type": "swipe",
                "x1": 0.1,
                "y1": 0.2,
                "x2": 0.8,
                "y2": 0.9,
                "duration_ms": 300
            }),
            json!({ "type": "type_text", "text": "hello world\n" }),
            json!({ "type": "rotate", "value": "landscape_left" }),
            json!({ "type": "button", "value": "recents" }),
            json!({ "type": "power_off" }),
            json!({ "type": "fold" }),
            json!({ "type": "unfold" }),
            json!({ "type": "hinge", "angle": 90 }),
            json!({ "type": "hinge_preset", "preset": "half_open" }),
        ] {
            serde_json::from_value::<DeviceActionInput>(body).unwrap();
        }
        assert!(serde_json::from_value::<DeviceActionInput>(json!({ "type": "scroll" })).is_err());
        assert!(serde_json::from_value::<DeviceActionInput>(json!({ "type": "tap" })).is_err());
        for body in [
            json!({ "type": "screenshot", "extra": true }),
            json!({ "type": "tap", "x": 0.5, "y": 0.5, "extra": true }),
            json!({
                "type": "swipe",
                "x1": 0.1,
                "y1": 0.2,
                "x2": 0.8,
                "y2": 0.9,
                "duration_ms": 300,
                "extra": true
            }),
            json!({ "type": "type_text", "text": "hello", "extra": true }),
            json!({ "type": "hinge", "angle": 90, "extra": true }),
        ] {
            assert!(serde_json::from_value::<DeviceActionInput>(body).is_err());
        }
    }

    #[test]
    fn a_device_detail_is_the_device_fields_plus_actions() {
        let detail = DeviceDetail {
            device: Device {
                id: "android:Pixel_8".into(),
                name: "Pixel 8".into(),
                platform: DevicePlatform::Android,
                state: DeviceState::Booted,
                version: "14".into(),
                foldable: false,
                fold: None,
                orientation: Some(DeviceOrientation::Portrait),
                unresponsive_secs: None,
                exit_code: None,
                ended_secs_ago: None,
            },
            actions: vec![DeviceActionType::Screenshot, DeviceActionType::Rotate],
        };
        let value = serde_json::to_value(detail).unwrap();
        assert_eq!(value["id"], "android:Pixel_8");
        assert_eq!(value["name"], "Pixel 8");
        assert_eq!(value["actions"], json!(["screenshot", "rotate"]));
        assert!(value.get("device").is_none(), "{value}");
    }

    #[test]
    fn an_action_serializes_as_its_tag_alone() {
        assert_eq!(
            serde_json::to_value(DeviceActionInput::Screenshot {}).unwrap(),
            json!({ "type": "screenshot" })
        );
        assert_eq!(
            serde_json::to_value(DeviceActionInput::Frame {}).unwrap(),
            json!({ "type": "frame" })
        );
        assert_eq!(
            serde_json::to_value(DeviceActionInput::Tap { x: 0.5, y: 0.25 }).unwrap(),
            json!({ "type": "tap", "x": 0.5, "y": 0.25 })
        );
        assert_eq!(
            serde_json::to_value(DeviceActionInput::TypeText {
                text: "hello world\n".into()
            })
            .unwrap(),
            json!({ "type": "type_text", "text": "hello world\n" })
        );
        assert_eq!(
            serde_json::to_value(DeviceActionInput::Hinge { angle: 90 }).unwrap(),
            json!({ "type": "hinge", "angle": 90 })
        );
        assert_eq!(
            serde_json::to_value(DeviceActionInput::Button {
                value: DeviceButton::Back
            })
            .unwrap(),
            json!({ "type": "button", "value": "back" })
        );
    }

    #[test]
    fn the_hinge_range_belongs_to_the_schema() {
        for angle in [1, 90, 179] {
            let input: DeviceActionInput =
                serde_json::from_value(json!({ "type": "hinge", "angle": angle })).unwrap();
            assert!(input.is_valid());
        }
        for angle in [0, 180, 1000, -1] {
            let input: DeviceActionInput =
                serde_json::from_value(json!({ "type": "hinge", "angle": angle })).unwrap();
            assert!(!input.is_valid(), "{angle}");
        }
    }

    #[test]
    fn pointer_fractions_and_durations_belong_to_the_schema() {
        for (x, y) in [(0.0, 0.0), (0.5, 0.25), (1.0, 1.0)] {
            let input = DeviceActionInput::Tap { x, y };
            assert!(input.is_valid(), "{x}, {y}");
        }
        for (x, y) in [
            (-0.01, 0.5),
            (1.01, 0.5),
            (0.5, -0.01),
            (0.5, 1.01),
            (f64::NAN, 0.5),
            (0.5, f64::INFINITY),
        ] {
            assert!(!DeviceActionInput::Tap { x, y }.is_valid(), "{x}, {y}");
        }

        for duration_ms in [50, 300, 2000] {
            assert!(
                DeviceActionInput::Swipe {
                    x1: 0.0,
                    y1: 0.0,
                    x2: 1.0,
                    y2: 1.0,
                    duration_ms,
                }
                .is_valid(),
                "{duration_ms}"
            );
        }
        for duration_ms in [-1, 0, 49, 2001] {
            assert!(
                !DeviceActionInput::Swipe {
                    x1: 0.0,
                    y1: 0.0,
                    x2: 1.0,
                    y2: 1.0,
                    duration_ms,
                }
                .is_valid(),
                "{duration_ms}"
            );
        }
        assert!(
            !DeviceActionInput::Swipe {
                x1: 0.0,
                y1: 0.0,
                x2: f64::NAN,
                y2: 1.0,
                duration_ms: 300,
            }
            .is_valid()
        );
    }

    #[test]
    fn typed_text_is_one_to_two_hundred_safe_characters() {
        for text in [
            "a".to_owned(),
            "hello world".to_owned(),
            "abcXYZ019 .,_-@:/+=".to_owned(),
            "hello\nworld\n".to_owned(),
            "\n".to_owned(),
            "a".repeat(200),
        ] {
            assert!(
                DeviceActionInput::TypeText { text: text.clone() }.is_valid(),
                "{text:?}"
            );
        }
        for text in [
            String::new(),
            "a".repeat(201),
            "semi;colon".to_owned(),
            "pipe|".to_owned(),
            "amp&".to_owned(),
            "dollar$".to_owned(),
            "back`tick".to_owned(),
            "single'quote".to_owned(),
            "double\"quote".to_owned(),
            "back\\slash".to_owned(),
            "paren(thesis)".to_owned(),
            "angle<less".to_owned(),
            "greater>than".to_owned(),
            "star*".to_owned(),
            "percent%".to_owned(),
            "tab\there".to_owned(),
            "carriage\rreturn".to_owned(),
            "non-ascii é".to_owned(),
        ] {
            assert!(
                !DeviceActionInput::TypeText { text: text.clone() }.is_valid(),
                "{text:?}"
            );
        }
    }

    #[test]
    fn an_absent_orientation_and_image_are_not_serialized() {
        let device = Device {
            id: "android:Pixel_8".into(),
            name: "Pixel 8".into(),
            platform: DevicePlatform::Android,
            state: DeviceState::Booted,
            version: "14".into(),
            foldable: false,
            fold: None,
            orientation: None,
            unresponsive_secs: None,
            exit_code: None,
            ended_secs_ago: None,
        };
        let value = serde_json::to_value(&device).unwrap();
        assert!(value.get("orientation").is_none());
        assert!(value.get("fold").is_none());
        let output = DeviceActionOutput {
            ok: true,
            device,
            image: None,
        };
        assert!(serde_json::to_value(output).unwrap().get("image").is_none());
    }

    #[test]
    fn a_fold_without_a_reading_keeps_its_two_null_fields() {
        let fold = DeviceFold {
            posture: None,
            hinge_angle: None,
        };
        assert_eq!(
            serde_json::to_value(fold).unwrap(),
            json!({ "posture": null, "hinge_angle": null })
        );
    }

    #[test]
    fn the_default_agent_access_state_keeps_its_request_and_grant_null() {
        let state = AgentAccessState {
            enabled: false,
            request: None,
            requests: Vec::new(),
            grant: None,
            reason: None,
        };
        assert_eq!(
            serde_json::to_value(state).unwrap(),
            json!({ "enabled": false, "request": null, "grant": null })
        );
    }

    #[test]
    fn agent_access_state_serializes_waiting_requests_and_defaults_missing_requests() {
        let legacy = json!({
            "enabled": true,
            "request": { "id": "req-1", "agent": "Claude Code", "device": "iPhone 16", "thread": "t-1" },
            "grant": null
        });
        let decoded: AgentAccessState = serde_json::from_value(legacy).unwrap();
        assert!(decoded.requests.is_empty());
        assert_eq!(
            decoded.request.as_ref().map(|r| r.id.as_str()),
            Some("req-1")
        );

        let first = AgentDeviceRequest {
            id: "req-1".into(),
            agent: "Claude Code".into(),
            device: "iPhone 16".into(),
            thread: Some("t-1".into()),
        };
        let second = AgentDeviceRequest {
            id: "req-2".into(),
            agent: "Claude Code".into(),
            device: "iPad Pro".into(),
            thread: Some("t-2".into()),
        };
        let multi = AgentAccessState {
            enabled: true,
            request: Some(second.clone()),
            requests: vec![first, second],
            grant: None,
            reason: None,
        };
        let encoded = serde_json::to_value(&multi).unwrap();
        assert_eq!(encoded["request"]["id"], "req-2");
        assert_eq!(encoded["requests"][0]["id"], "req-1");
        assert_eq!(encoded["requests"][1]["id"], "req-2");
    }

    #[test]
    fn an_agent_grant_omits_an_unset_answer_and_keeps_its_thread_null() {
        let grant = AgentDeviceGrant {
            agent: "claude".into(),
            device: "android:Pixel_8".into(),
            scope: AgentGrantScope::Once,
            thread: None,
            by: None,
            mode: None,
            paused: false,
        };
        let value = serde_json::to_value(grant).unwrap();
        assert_eq!(value["scope"], "once");
        assert!(value["thread"].is_null(), "{value}");
        assert!(value.get("by").is_none(), "{value}");
        assert!(value.get("mode").is_none(), "{value}");

        let grant = AgentDeviceGrant {
            agent: "claude".into(),
            device: "android:Pixel_8".into(),
            scope: AgentGrantScope::Thread,
            thread: Some("thread-1".into()),
            by: Some(AgentGrantBy::Lead),
            mode: Some("full_access".into()),
            paused: false,
        };
        let value = serde_json::to_value(grant).unwrap();
        assert_eq!(value["scope"], "thread");
        assert_eq!(value["thread"], "thread-1");
        assert_eq!(value["by"], "lead");
        assert_eq!(value["mode"], "full_access");
    }

    #[test]
    fn a_tools_state_round_trips_and_keeps_unreadable_fields_null() {
        let state = DeviceToolsState {
            controls: vec![
                ToolControl::Appearance,
                ToolControl::IncreaseContrast,
                ToolControl::ReduceMotion,
                ToolControl::TextSize,
                ToolControl::Bold,
                ToolControl::Location,
                ToolControl::Permissions,
                ToolControl::Push,
            ],
            appearance: ToolsAppearance {
                mode: Some(AppearanceMode::Dark),
                increase_contrast: Some(true),
                reduce_motion: None,
            },
            text: ToolsText {
                step: 3,
                name: "Default".into(),
                bold: None,
            },
            location: ToolsLocation {
                place: Some("Berlin".into()),
                latitude: None,
                longitude: None,
                places: vec!["Berlin".into(), "Tokyo".into()],
            },
            permissions: vec![ToolsPermission {
                id: "camera".into(),
                name: "Camera".into(),
                app: "com.example.app".into(),
                asked_once: None,
                decision: None,
            }],
            push: ToolsPush {
                apps: vec!["com.example.app".into()],
            },
        };
        let value = serde_json::to_value(&state).unwrap();
        assert_eq!(value["controls"][0], "appearance");
        assert_eq!(value["appearance"]["mode"], "dark");
        assert!(value["appearance"]["reduce_motion"].is_null(), "{value}");
        assert!(value["text"]["bold"].is_null(), "{value}");
        assert!(value["location"]["latitude"].is_null(), "{value}");
        assert!(value["permissions"][0]["decision"].is_null(), "{value}");
        assert_eq!(
            serde_json::from_value::<DeviceToolsState>(value).unwrap(),
            state
        );
    }

    #[test]
    fn tools_changes_are_tagged_and_refuse_unknown_fields() {
        for body in [
            json!({ "type": "appearance", "mode": "dark" }),
            json!({ "type": "increase_contrast", "on": true }),
            json!({ "type": "reduce_motion", "on": false }),
            json!({ "type": "text_size", "step": 3 }),
            json!({ "type": "bold", "on": true }),
            json!({ "type": "location", "place": null }),
            json!({ "type": "location", "place": "Berlin" }),
            json!({
                "type": "location",
                "place": null,
                "latitude": 52.52,
                "longitude": 13.405
            }),
            json!({
                "type": "permission",
                "app": "com.example.app",
                "id": "camera",
                "decision": "grant"
            }),
        ] {
            serde_json::from_value::<DeviceToolChange>(body.clone())
                .unwrap_or_else(|error| panic!("{body}: {error}"));
        }
        assert_eq!(
            serde_json::to_value(DeviceToolChange::Location {
                place: None,
                latitude: None,
                longitude: None,
            })
            .unwrap(),
            json!({ "type": "location", "place": null })
        );
        for body in [
            json!({ "type": "show_elements", "on": false }),
            json!({ "type": "appearance", "mode": "dark", "extra": true }),
            json!({ "type": "location", "place": null, "extra": true }),
            json!({
                "type": "permission",
                "app": "com.example.app",
                "id": "camera",
                "decision": "allow"
            }),
        ] {
            assert!(serde_json::from_value::<DeviceToolChange>(body).is_err());
        }
    }

    #[test]
    fn the_elements_answer_round_trips_and_refuses_unknown_fields() {
        let answer = DeviceElements {
            elements: vec![DeviceElement {
                label: "Sign in".into(),
                role: "Button".into(),
                bounds: ElementBounds {
                    left: 10,
                    top: 20,
                    right: 110,
                    bottom: 70,
                },
            }],
            truncated: false,
        };
        let value = serde_json::to_value(&answer).unwrap();
        assert_eq!(value["elements"][0]["bounds"]["right"], 110);
        assert_eq!(value["truncated"], false);
        assert_eq!(
            serde_json::from_value::<DeviceElements>(value.clone()).unwrap(),
            answer
        );
        let mut unknown = value;
        unknown["elements"][0]["id"] = json!("x");
        assert!(serde_json::from_value::<DeviceElements>(unknown).is_err());
    }

    #[test]
    fn a_push_request_and_outcome_round_trip_and_refuse_unknown_fields() {
        let request = PushRequest {
            app: "com.example.app".into(),
            payload: r#"{"aps":{"alert":"Order shipped"}}"#.into(),
        };
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(
            serde_json::from_value::<PushRequest>(value.clone()).unwrap(),
            request
        );
        let mut unknown = value;
        unknown["bundle"] = json!("com.example.other");
        assert!(serde_json::from_value::<PushRequest>(unknown).is_err());

        let outcome = PushOutcome {
            ok: false,
            reason: Some("The simulator was not running.".into()),
        };
        let value = serde_json::to_value(&outcome).unwrap();
        assert_eq!(value["ok"], json!(false));
        assert_eq!(value["reason"], "The simulator was not running.");
        let mut unknown = value.clone();
        unknown["request"] = json!("granted");
        assert!(serde_json::from_value::<PushOutcome>(unknown).is_err());
        assert_eq!(
            serde_json::from_value::<PushOutcome>(value).unwrap(),
            outcome
        );
        assert_eq!(
            serde_json::to_value(PushOutcome {
                ok: true,
                reason: None,
            })
            .unwrap(),
            json!({ "ok": true })
        );
    }
}
