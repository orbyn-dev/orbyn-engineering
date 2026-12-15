//! Device tools drawer state, typed changes, and iOS push contracts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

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
