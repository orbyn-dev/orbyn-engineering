//! Local device actions, input validation, and on-screen element inspection contracts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::DeviceOrientation;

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
