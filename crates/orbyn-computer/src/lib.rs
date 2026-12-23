use async_trait::async_trait;

pub mod fake;
pub mod helper_protocol;
pub mod normalize;
pub mod screenshot;
pub mod stream;
pub mod types;

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(windows)]
pub mod windows;

pub use fake::{FakeDesktopDriver, FakeState, RecordedAction};
pub use helper_protocol::{
    ComputerErrorDetail, FrameReadError, HELPER_PROTOCOL_VERSION, HelperErrorKind, HelperEvent,
    HelperHealth, HelperPayload, HelperPermissionPane, HelperPermissionsStatus, HelperRequest,
    HelperRequestEnvelope, HelperResponseEnvelope, HelperResult, HelperSafetyStatus,
    HelperWireMessage, MAX_HELPER_FRAME_BYTES, constant_time_eq, encode_ndjson_line,
    read_bounded_line,
};
pub use stream::{
    CapturedFrame, FrameGate, FrameRing, StreamConfig, StreamStats, is_excluded_overlay_window,
    is_excluded_stream_app, is_protected_stream_app,
};
pub use types::{
    AxAction, AxElement, AxTreeSnapshot, ComputerError, KeyAction, KeyModifier, NativeApp,
    NativeDisplay, NativeWindow, NormalizedRect, ObserveOptions, OcrTextBox, PasteOptions,
    PasteResult, PermissionDiagnostics, PermissionStatus, PointerAction, PointerButton, Rect,
    WindowObservation, WindowScreenshot,
};

#[async_trait]
pub trait DesktopDriver: Send + Sync {
    async fn permissions(&self) -> Result<PermissionDiagnostics, ComputerError>;
    async fn list_apps(&self) -> Result<Vec<NativeApp>, ComputerError>;
    async fn list_windows(&self, app_id: &str) -> Result<Vec<NativeWindow>, ComputerError>;
    async fn resolve_window(&self, window_id: u64) -> Result<NativeWindow, ComputerError>;
    async fn observe_window(
        &self,
        window_id: u64,
        options: ObserveOptions,
    ) -> Result<WindowObservation, ComputerError>;
    async fn ax_action(
        &self,
        window_id: u64,
        snapshot_id: &str,
        element_id: &str,
        action: AxAction,
    ) -> Result<(), ComputerError>;
    async fn pointer(&self, window_id: u64, action: PointerAction) -> Result<(), ComputerError>;
    async fn key(&self, window_id: u64, action: KeyAction) -> Result<(), ComputerError>;
    async fn paste(
        &self,
        window_id: u64,
        text: &str,
        options: PasteOptions,
    ) -> Result<PasteResult, ComputerError>;
    async fn activate_window(&self, window_id: u64) -> Result<(), ComputerError>;
    async fn launch_app(&self, app_ref: &str) -> Result<NativeApp, ComputerError>;

    /// Requests graceful termination of a running application identified by `app_id`.
    async fn close_app(&self, app_id: &str) -> Result<(), ComputerError> {
        let _ = app_id;
        Err(ComputerError::UnsupportedPlatform(
            "close_app is not supported by this driver".to_string(),
        ))
    }

    async fn list_displays(&self) -> Result<Vec<NativeDisplay>, ComputerError>;
    async fn capture_display(
        &self,
        display_id: Option<u32>,
    ) -> Result<WindowScreenshot, ComputerError>;

    /// Captures a single window's screenshot without requiring an accessibility tree walk.
    async fn capture_window(&self, window_id: u64) -> Result<WindowScreenshot, ComputerError> {
        let obs = self
            .observe_window(
                window_id,
                ObserveOptions {
                    max_elements: 0,
                    max_depth: 0,
                    include_screenshot: true,
                    include_ocr: false,
                },
            )
            .await?;
        obs.screenshot.ok_or_else(|| {
            ComputerError::PlatformError(format!("no screenshot captured for window {window_id}"))
        })
    }

    /// Inspects the currently focused UI element's accessibility metadata (`role`, `subrole`,
    /// `title`, `label`) without reading `AXValue`, for pre-action risk/secure-field checks.
    async fn focused_element(
        &self,
        _window_id: Option<u64>,
    ) -> Result<Option<AxElement>, ComputerError> {
        Ok(None)
    }

    /// Starts a bounded, change-gated continuous display capture stream and returns the resolved display ID.
    async fn stream_start(
        &self,
        display_id: Option<u32>,
        config: StreamConfig,
    ) -> Result<u32, ComputerError> {
        let _ = (display_id, config);
        Err(ComputerError::UnsupportedPlatform(
            "continuous display streaming is not supported by this driver".to_string(),
        ))
    }

    /// Immediately stops any active continuous display capture stream.
    async fn stream_stop(&self) -> Result<(), ComputerError> {
        self.stop_stream_sync();
        Ok(())
    }

    /// Synchronous best-effort hook to immediately halt any active capture stream
    /// from non-async teardown / mode-disable paths.
    fn stop_stream_sync(&self) {}

    /// Returns the latest change-gated frame from the active capture stream, optionally
    /// returning `None` when no frame newer than `since_seq` has been captured.
    async fn stream_latest(
        &self,
        since_seq: Option<u64>,
    ) -> Result<Option<CapturedFrame>, ComputerError> {
        let _ = since_seq;
        Ok(None)
    }
}

/// Fallback driver used on platforms without a native desktop implementation.
#[derive(Debug, Clone)]
pub struct UnsupportedDriver {
    reason: String,
}

impl UnsupportedDriver {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }

    fn err<T>(&self) -> Result<T, ComputerError> {
        Err(ComputerError::UnsupportedPlatform(self.reason.clone()))
    }
}

#[async_trait]
impl DesktopDriver for UnsupportedDriver {
    async fn permissions(&self) -> Result<PermissionDiagnostics, ComputerError> {
        self.err()
    }

    async fn list_apps(&self) -> Result<Vec<NativeApp>, ComputerError> {
        self.err()
    }

    async fn list_windows(&self, _app_id: &str) -> Result<Vec<NativeWindow>, ComputerError> {
        self.err()
    }

    async fn resolve_window(&self, _window_id: u64) -> Result<NativeWindow, ComputerError> {
        self.err()
    }

    async fn observe_window(
        &self,
        _window_id: u64,
        _options: ObserveOptions,
    ) -> Result<WindowObservation, ComputerError> {
        self.err()
    }

    async fn ax_action(
        &self,
        _window_id: u64,
        _snapshot_id: &str,
        _element_id: &str,
        _action: AxAction,
    ) -> Result<(), ComputerError> {
        self.err()
    }

    async fn pointer(&self, _window_id: u64, _action: PointerAction) -> Result<(), ComputerError> {
        self.err()
    }

    async fn key(&self, _window_id: u64, _action: KeyAction) -> Result<(), ComputerError> {
        self.err()
    }

    async fn paste(
        &self,
        _window_id: u64,
        _text: &str,
        _options: PasteOptions,
    ) -> Result<PasteResult, ComputerError> {
        self.err()
    }

    async fn activate_window(&self, _window_id: u64) -> Result<(), ComputerError> {
        self.err()
    }

    async fn launch_app(&self, _app_ref: &str) -> Result<NativeApp, ComputerError> {
        self.err()
    }

    async fn list_displays(&self) -> Result<Vec<NativeDisplay>, ComputerError> {
        self.err()
    }

    async fn capture_display(
        &self,
        _display_id: Option<u32>,
    ) -> Result<WindowScreenshot, ComputerError> {
        self.err()
    }

    async fn stream_start(
        &self,
        _display_id: Option<u32>,
        _config: StreamConfig,
    ) -> Result<u32, ComputerError> {
        self.err()
    }

    async fn stream_stop(&self) -> Result<(), ComputerError> {
        self.err()
    }

    async fn stream_latest(
        &self,
        _since_seq: Option<u64>,
    ) -> Result<Option<CapturedFrame>, ComputerError> {
        self.err()
    }
}

/// Construct the platform-native [`DesktopDriver`] for the current operating system.
pub fn native_driver() -> Box<dyn DesktopDriver> {
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacOsDriver::new())
    }
    #[cfg(windows)]
    {
        Box::new(windows::WindowsDriver::new())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Box::new(UnsupportedDriver::new(format!(
            "native desktop driver is not supported on {}",
            std::env::consts::OS
        )))
    }
}
