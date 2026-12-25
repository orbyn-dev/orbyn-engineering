use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::normalize::{DEFAULT_MAX_DEPTH, DEFAULT_MAX_ELEMENTS, DEFAULT_PASTE_READ_TIMEOUT_MS};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeApp {
    pub id: String,
    pub name: String,
    pub pid: u32,
    pub bundle_id: Option<String>,
    pub icon_png: Option<Vec<u8>>,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeWindow {
    pub id: u64,
    pub app_id: String,
    pub pid: u32,
    pub title: String,
    pub bounds: Rect,
    pub is_focused: bool,
    pub is_minimized: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeDisplay {
    pub id: u32,
    pub bounds: Rect,
    pub is_main: bool,
    pub scale_factor: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Window-relative coordinates normalized to the `0.0..=1000.0` top-left coordinate space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormalizedRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl NormalizedRect {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AxElement {
    pub element_id: String,
    pub role: String,
    pub subrole: Option<String>,
    pub title: Option<String>,
    pub label: Option<String>,
    pub value: Option<String>,
    pub bounds: Option<NormalizedRect>,
    pub enabled: bool,
    pub focused: bool,
    pub is_secure: bool,
    pub actions: Vec<String>,
    pub depth: usize,
    pub children: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AxTreeSnapshot {
    pub snapshot_id: String,
    pub window_id: u64,
    pub elements: Vec<AxElement>,
    pub truncated: bool,
    pub max_depth_reached: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrTextBox {
    pub text: String,
    pub bounds: NormalizedRect,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowScreenshot {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowObservation {
    pub window: NativeWindow,
    pub snapshot: AxTreeSnapshot,
    pub ocr: Vec<OcrTextBox>,
    pub screenshot: Option<WindowScreenshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserveOptions {
    pub max_elements: usize,
    pub max_depth: usize,
    pub include_screenshot: bool,
    pub include_ocr: bool,
}

impl Default for ObserveOptions {
    fn default() -> Self {
        Self {
            max_elements: DEFAULT_MAX_ELEMENTS,
            max_depth: DEFAULT_MAX_DEPTH,
            include_screenshot: true,
            include_ocr: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AxAction {
    Press,
    SetValue { value: String },
    Focus,
    Raise,
    ShowMenu,
    Increment,
    Decrement,
    ScrollToVisible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PointerAction {
    Move {
        x: f64,
        y: f64,
    },
    Click {
        x: f64,
        y: f64,
        button: PointerButton,
        click_count: u8,
    },
    Down {
        x: f64,
        y: f64,
        button: PointerButton,
    },
    Up {
        x: f64,
        y: f64,
        button: PointerButton,
    },
    Drag {
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
        button: PointerButton,
    },
    Scroll {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyModifier {
    Shift,
    Control,
    Alt,
    Meta,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KeyAction {
    Press {
        key: String,
        modifiers: Vec<KeyModifier>,
    },
    Down {
        key: String,
        modifiers: Vec<KeyModifier>,
    },
    Up {
        key: String,
        modifiers: Vec<KeyModifier>,
    },
    TypeText {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasteOptions {
    pub paste_read_timeout_ms: u64,
    pub restore_clipboard: bool,
}

/// Refusal shown when the previous clipboard cannot be restored safely.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(crate) const PASTE_RESTORE_REFUSED_MESSAGE: &str = "Cannot safely restore this clipboard. Paste cancelled. Pass restore_clipboard=false to overwrite the clipboard.";

impl Default for PasteOptions {
    fn default() -> Self {
        Self {
            paste_read_timeout_ms: DEFAULT_PASTE_READ_TIMEOUT_MS,
            restore_clipboard: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PasteResult {
    Consumed { restored: bool },
    PasteNotConsumed { restored: bool, reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionStatus {
    Granted,
    Denied,
    NotDetermined,
    NotApplicable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionDiagnostics {
    pub screen_recording: PermissionStatus,
    pub accessibility: PermissionStatus,
    pub input_monitoring: PermissionStatus,
    pub notes: Vec<String>,
}

#[derive(Debug, Error)]
pub enum ComputerError {
    #[error("unsupported platform: {0}")]
    UnsupportedPlatform(String),

    #[error("permission denied ({permission}): {detail}")]
    PermissionDenied { permission: String, detail: String },

    #[error("app not found: {0}")]
    AppNotFound(String),

    #[error("window not found: {0}")]
    WindowNotFound(u64),

    #[error("element {element_id} not found in snapshot {snapshot_id}")]
    ElementNotFound {
        snapshot_id: String,
        element_id: String,
    },

    #[error("stale snapshot for window {window_id}: expected {expected}, got {actual}")]
    StaleSnapshot {
        window_id: u64,
        expected: String,
        actual: String,
    },

    #[error("invalid coordinates: {0}")]
    InvalidCoordinates(String),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("image processing failed: {0}")]
    ImageError(String),

    #[error("clipboard operation failed: {0}")]
    ClipboardError(String),

    #[error("platform error: {0}")]
    PlatformError(String),
}
