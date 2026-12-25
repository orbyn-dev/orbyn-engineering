//! Versioned NDJSON wire protocol between `orbynd` / `HelperDesktopDriver` and the
//! privileged `orbyn-computer-use` helper binary.

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncBufRead, AsyncBufReadExt};

use crate::normalize::DEFAULT_MAX_DEPTH;
use crate::stream::{CapturedFrame, StreamConfig};
use crate::types::{
    AxAction, AxElement, ComputerError, KeyAction, NativeApp, NativeDisplay, NativeWindow,
    ObserveOptions, PasteOptions, PasteResult, PermissionDiagnostics, PointerAction,
    WindowObservation, WindowScreenshot,
};

/// Wire protocol version negotiated on the initial `Hello` frame.
pub const HELPER_PROTOCOL_VERSION: u32 = 1;

/// Maximum serialized NDJSON line size accepted on the helper socket (24 MiB for high-res PNGs).
pub const MAX_HELPER_FRAME_BYTES: usize = 24 * 1024 * 1024;

fn default_observe_max_depth() -> usize {
    DEFAULT_MAX_DEPTH
}

/// Privacy panes that the helper can inspect or open in OS settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperPermissionPane {
    Accessibility,
    ScreenRecording,
    Microphone,
}

impl HelperPermissionPane {
    pub const ALL: [Self; 3] = [Self::Accessibility, Self::ScreenRecording, Self::Microphone];

    /// Deep-link URL opening the matching macOS System Settings privacy pane.
    pub const fn settings_url(self) -> &'static str {
        match self {
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            Self::ScreenRecording => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
            Self::Microphone => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
            }
        }
    }
}

/// Client-to-helper request envelope sent as one NDJSON line.
///
/// Connections must authenticate with [`HelperRequest::Hello`] before issuing any other RPC;
/// subsequent requests on that authenticated connection omit `auth_token`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelperRequestEnvelope {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_token: Option<String>,
    pub request: HelperRequest,
}

impl HelperRequestEnvelope {
    pub fn new(id: u64, request: HelperRequest) -> Self {
        Self {
            id,
            auth_token: None,
            request,
        }
    }
}

/// RPC requests handled by the `orbyn-computer-use` helper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum HelperRequest {
    Hello {
        protocol_version: u32,
        token: String,
    },
    Health,
    Shutdown,
    PermissionsStatus,
    PermissionsOpenPane {
        pane: HelperPermissionPane,
    },
    DriverPermissions,
    ListApps,
    ListWindows {
        #[serde(default)]
        app_id: Option<String>,
    },
    ResolveWindow {
        window_id: u64,
    },
    ListDisplays,
    CaptureDisplay {
        #[serde(default)]
        display_id: Option<u32>,
    },
    ObserveWindow {
        window_id: u64,
        max_elements: usize,
        #[serde(default = "default_observe_max_depth")]
        max_depth: usize,
        include_screenshot: bool,
        #[serde(default)]
        include_ocr: bool,
    },
    CaptureWindow {
        window_id: u64,
    },
    FocusedElement {
        #[serde(default)]
        window_id: Option<u64>,
    },
    ActivateWindow {
        window_id: u64,
    },
    Pointer {
        window_id: u64,
        action: PointerAction,
    },
    Key {
        window_id: u64,
        action: KeyAction,
    },
    Paste {
        window_id: u64,
        text: String,
        #[serde(default)]
        options: PasteOptions,
    },
    AxAction {
        window_id: u64,
        snapshot_id: String,
        element_id: String,
        action: AxAction,
    },
    LaunchApp {
        bundle_or_name: String,
    },
    CloseApp {
        app_id: String,
    },
    StreamStart {
        #[serde(default)]
        display_id: Option<u32>,
        #[serde(default)]
        config: StreamConfig,
    },
    StreamStop,
    StreamLatest {
        #[serde(default)]
        since_seq: Option<u64>,
    },
    SafetyStart {
        pointer_pause: bool,
        double_esc_abort: bool,
        #[serde(default)]
        initial_anchor: Option<(f64, f64)>,
    },
    SafetyConfigure {
        #[serde(default)]
        pointer_pause: Option<bool>,
        #[serde(default)]
        double_esc_abort: Option<bool>,
    },
    SafetyStop,
    SafetyPanicStop,
    SafetyStatus,
}

impl HelperRequest {
    /// Builds an [`ObserveWindow`](Self::ObserveWindow) request from [`ObserveOptions`].
    pub fn observe_window(window_id: u64, options: ObserveOptions) -> Self {
        Self::ObserveWindow {
            window_id,
            max_elements: options.max_elements,
            max_depth: options.max_depth,
            include_screenshot: options.include_screenshot,
            include_ocr: options.include_ocr,
        }
    }
}

/// Health metadata reported by [`HelperRequest::Health`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperHealth {
    pub protocol_version: u32,
    pub pid: u32,
    pub platform: String,
}

/// Aggregated TCC / platform permission status reported by the helper process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperPermissionsStatus {
    pub platform: String,
    pub accessibility: bool,
    pub screen_recording: bool,
    pub microphone: bool,
    pub all_granted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_recording_requires_relaunch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ad_hoc_signed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable_path: Option<String>,
    pub helper_pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Current state of the helper's physical human-input safety monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperSafetyStatus {
    pub active: bool,
    pub paused_by_human: bool,
    pub aborted_by_esc: bool,
    pub pointer_pause: bool,
    pub double_esc_abort: bool,
}

/// Asynchronous server-pushed events delivered to authenticated helper clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum HelperEvent {
    PausedByHuman {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta_px: Option<f64>,
    },
    AbortedByEsc,
    SafetyStatusChanged(HelperSafetyStatus),
    PermissionsUpdated(HelperPermissionsStatus),
}

/// Typed success payloads for [`HelperResult::Ok`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum HelperPayload {
    Ack,
    Hello {
        protocol_version: u32,
        helper_pid: u32,
    },
    Health(HelperHealth),
    PermissionsStatus(HelperPermissionsStatus),
    DriverPermissions(PermissionDiagnostics),
    Apps(Vec<NativeApp>),
    Windows(Vec<NativeWindow>),
    Window(NativeWindow),
    Displays(Vec<NativeDisplay>),
    Observation(WindowObservation),
    Screenshot(WindowScreenshot),
    FocusedElement(Option<AxElement>),
    PasteResult(PasteResult),
    App(NativeApp),
    StreamStarted {
        display_id: u32,
    },
    StreamFrame(Option<CapturedFrame>),
    SafetyStatus(HelperSafetyStatus),
}

/// Coarse protocol error classification for mapping errors across the IPC boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperErrorKind {
    PermissionDenied,
    NotFound,
    InvalidInput,
    Unavailable,
    Unauthorized,
    ProtocolMismatch,
    Internal,
}

/// Structured [`ComputerError`] metadata preserving exact variant fidelity across IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "variant", rename_all = "snake_case")]
pub enum ComputerErrorDetail {
    UnsupportedPlatform,
    PermissionDenied {
        permission: String,
    },
    AppNotFound {
        app_id: String,
    },
    WindowNotFound {
        window_id: u64,
    },
    ElementNotFound {
        snapshot_id: String,
        element_id: String,
    },
    StaleSnapshot {
        window_id: u64,
        expected: String,
        actual: String,
    },
    InvalidCoordinates,
    InvalidInput,
    ImageError,
    ClipboardError,
    PlatformError,
}

/// Result carried inside a [`HelperResponseEnvelope::Response`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum HelperResult {
    Ok {
        payload: HelperPayload,
    },
    Err {
        kind: HelperErrorKind,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<ComputerErrorDetail>,
    },
}

impl HelperResult {
    pub fn ok(payload: HelperPayload) -> Self {
        Self::Ok { payload }
    }

    pub fn err(kind: HelperErrorKind, message: impl Into<String>) -> Self {
        Self::Err {
            kind,
            message: message.into(),
            detail: None,
        }
    }

    /// Converts a [`ComputerError`] into a wire [`HelperResult::Err`] without losing variant detail.
    pub fn from_computer_error(err: ComputerError) -> Self {
        match err {
            ComputerError::UnsupportedPlatform(message) => Self::Err {
                kind: HelperErrorKind::Unavailable,
                message,
                detail: Some(ComputerErrorDetail::UnsupportedPlatform),
            },
            ComputerError::PermissionDenied { permission, detail } => Self::Err {
                kind: HelperErrorKind::PermissionDenied,
                message: detail,
                detail: Some(ComputerErrorDetail::PermissionDenied { permission }),
            },
            ComputerError::AppNotFound(app_id) => Self::Err {
                kind: HelperErrorKind::NotFound,
                message: format!("app not found: {app_id}"),
                detail: Some(ComputerErrorDetail::AppNotFound { app_id }),
            },
            ComputerError::WindowNotFound(window_id) => Self::Err {
                kind: HelperErrorKind::NotFound,
                message: format!("window not found: {window_id}"),
                detail: Some(ComputerErrorDetail::WindowNotFound { window_id }),
            },
            ComputerError::ElementNotFound {
                snapshot_id,
                element_id,
            } => Self::Err {
                kind: HelperErrorKind::NotFound,
                message: format!("element {element_id} not found in snapshot {snapshot_id}"),
                detail: Some(ComputerErrorDetail::ElementNotFound {
                    snapshot_id,
                    element_id,
                }),
            },
            ComputerError::StaleSnapshot {
                window_id,
                expected,
                actual,
            } => Self::Err {
                kind: HelperErrorKind::InvalidInput,
                message: format!(
                    "stale snapshot for window {window_id}: expected {expected}, got {actual}"
                ),
                detail: Some(ComputerErrorDetail::StaleSnapshot {
                    window_id,
                    expected,
                    actual,
                }),
            },
            ComputerError::InvalidCoordinates(message) => Self::Err {
                kind: HelperErrorKind::InvalidInput,
                message,
                detail: Some(ComputerErrorDetail::InvalidCoordinates),
            },
            ComputerError::InvalidInput(message) => Self::Err {
                kind: HelperErrorKind::InvalidInput,
                message,
                detail: Some(ComputerErrorDetail::InvalidInput),
            },
            ComputerError::ImageError(message) => Self::Err {
                kind: HelperErrorKind::Internal,
                message,
                detail: Some(ComputerErrorDetail::ImageError),
            },
            ComputerError::ClipboardError(message) => Self::Err {
                kind: HelperErrorKind::Internal,
                message,
                detail: Some(ComputerErrorDetail::ClipboardError),
            },
            ComputerError::PlatformError(message) => Self::Err {
                kind: HelperErrorKind::Internal,
                message,
                detail: Some(ComputerErrorDetail::PlatformError),
            },
        }
    }

    /// Maps an error classification and optional structured detail back to a [`ComputerError`].
    pub fn into_computer_error(
        kind: HelperErrorKind,
        message: String,
        detail: Option<ComputerErrorDetail>,
    ) -> ComputerError {
        if let Some(detail) = detail {
            return match detail {
                ComputerErrorDetail::UnsupportedPlatform => {
                    ComputerError::UnsupportedPlatform(message)
                }
                ComputerErrorDetail::PermissionDenied { permission } => {
                    ComputerError::PermissionDenied {
                        permission,
                        detail: message,
                    }
                }
                ComputerErrorDetail::AppNotFound { app_id } => ComputerError::AppNotFound(app_id),
                ComputerErrorDetail::WindowNotFound { window_id } => {
                    ComputerError::WindowNotFound(window_id)
                }
                ComputerErrorDetail::ElementNotFound {
                    snapshot_id,
                    element_id,
                } => ComputerError::ElementNotFound {
                    snapshot_id,
                    element_id,
                },
                ComputerErrorDetail::StaleSnapshot {
                    window_id,
                    expected,
                    actual,
                } => ComputerError::StaleSnapshot {
                    window_id,
                    expected,
                    actual,
                },
                ComputerErrorDetail::InvalidCoordinates => {
                    ComputerError::InvalidCoordinates(message)
                }
                ComputerErrorDetail::InvalidInput => ComputerError::InvalidInput(message),
                ComputerErrorDetail::ImageError => ComputerError::ImageError(message),
                ComputerErrorDetail::ClipboardError => ComputerError::ClipboardError(message),
                ComputerErrorDetail::PlatformError => ComputerError::PlatformError(message),
            };
        }
        match kind {
            HelperErrorKind::PermissionDenied => ComputerError::PermissionDenied {
                permission: "helper".to_string(),
                detail: message,
            },
            HelperErrorKind::NotFound => ComputerError::PlatformError(message),
            HelperErrorKind::InvalidInput => ComputerError::InvalidInput(message),
            HelperErrorKind::Unavailable => ComputerError::UnsupportedPlatform(message),
            HelperErrorKind::Unauthorized
            | HelperErrorKind::ProtocolMismatch
            | HelperErrorKind::Internal => ComputerError::PlatformError(message),
        }
    }
}

/// Server-to-client NDJSON envelope carrying either a correlated RPC response or a live event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HelperResponseEnvelope {
    Response { id: u64, result: HelperResult },
    Event { event: HelperEvent },
}

/// Unified wire message enum for logging, testing, or generic frame codecs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HelperWireMessage {
    Request(HelperRequestEnvelope),
    Response(HelperResponseEnvelope),
}

/// Constant-time byte-slice equality check for bearer token authentication.
///
/// Compares fixed-size SHA-256 digests so timing does not leak either content bytes or input length.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    use sha2::{Digest, Sha256};

    let digest_a = Sha256::digest(a);
    let digest_b = Sha256::digest(b);
    let mut diff = 0u8;
    for (&lhs, &rhs) in digest_a.iter().zip(digest_b.iter()) {
        diff |= std::hint::black_box(lhs ^ rhs);
    }
    std::hint::black_box(diff) == 0
}

/// Serializes `value` as a single newline-terminated NDJSON frame and validates `max_bytes`.
pub fn encode_ndjson_line<T: Serialize>(value: &T, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut encoded = serde_json::to_vec(value).map_err(|err| err.to_string())?;
    if encoded.len() > max_bytes {
        return Err(format!(
            "encoded helper frame ({} bytes) exceeds limit ({max_bytes} bytes)",
            encoded.len()
        ));
    }
    encoded.push(b'\n');
    Ok(encoded)
}

/// Errors returned by [`read_bounded_line`].
#[derive(Debug, Error)]
pub enum FrameReadError {
    #[error("I/O error reading helper frame: {0}")]
    Io(#[from] std::io::Error),
    #[error("helper frame exceeded maximum size of {max_bytes} bytes")]
    FrameTooLarge { max_bytes: usize },
    #[error("helper frame is not valid UTF-8: {0}")]
    InvalidUtf8(#[from] std::string::FromUtf8Error),
}

/// Reads a single `\n`-delimited UTF-8 line without allocating more than `max_bytes`.
///
/// Returns `Ok(None)` on clean EOF with zero buffered bytes. Immediately returns
/// [`FrameReadError::FrameTooLarge`] once a line exceeds `max_bytes`, preventing OOM on
/// hostile or corrupted frames.
///
/// **Framing contract:** Callers MUST close and discard the underlying stream after receiving
/// [`FrameReadError::FrameTooLarge`], because trailing bytes from the rejected oversized frame
/// remain unconsumed in the stream.
pub async fn read_bounded_line<R>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, FrameReadError>
where
    R: AsyncBufRead + Unpin,
{
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(Some(String::from_utf8(buf)?));
        }

        if let Some(newline_pos) = available.iter().position(|&byte| byte == b'\n') {
            if buf.len().saturating_add(newline_pos) > max_bytes {
                reader.consume(newline_pos + 1);
                return Err(FrameReadError::FrameTooLarge { max_bytes });
            }
            buf.extend_from_slice(&available[..newline_pos]);
            reader.consume(newline_pos + 1);
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(Some(String::from_utf8(buf)?));
        }

        if buf.len().saturating_add(available.len()) > max_bytes {
            let len = available.len();
            reader.consume(len);
            return Err(FrameReadError::FrameTooLarge { max_bytes });
        }
        buf.extend_from_slice(available);
        let len = available.len();
        reader.consume(len);
    }
}

#[cfg(test)]
#[path = "helper_protocol_tests.rs"]
mod tests;
