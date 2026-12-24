//! Windows and Linux build the shell state without support. Windows keeps the real capturer
//! compiled and returns it from `capturer`, but `supported` stays false, so the flow never
//! constructs it; Linux always answers a capture error. The page hides Snap Shot either way.

#![cfg(not(target_os = "macos"))]

use super::flow::Capturer;
#[cfg(not(windows))]
use super::flow::{Captured, Failure};
use super::setup::SetupPlatform;
use super::state::{Permissions, PlatformFacts};

pub fn facts() -> PlatformFacts {
    PlatformFacts {
        supported: false,
        platform: if cfg!(windows) { "windows" } else { "linux" },
        message: None,
        permissions: Permissions {
            screen_recording: false,
            accessibility: false,
        },
    }
}

pub fn setup_platform() -> impl SetupPlatform {
    StubSetup
}

struct StubSetup;

impl SetupPlatform for StubSetup {
    fn screen_recording_granted(&self) -> bool {
        false
    }

    fn request_screen_recording(&self) {}

    fn open_screen_recording_settings(&self) {}
}

#[cfg(windows)]
pub fn capturer(
    app: tauri::AppHandle,
    own_bundle_id: &str,
    include_accessibility: bool,
    excluded_apps: Vec<String>,
) -> Box<dyn Capturer> {
    super::windows::capturer(app, own_bundle_id, include_accessibility, excluded_apps)
}

#[cfg(not(windows))]
pub fn capturer(
    _app: tauri::AppHandle,
    _own_bundle_id: &str,
    _include_accessibility: bool,
    _excluded_apps: Vec<String>,
) -> Box<dyn Capturer> {
    Box::new(StubCapturer)
}

#[cfg(not(windows))]
struct StubCapturer;

#[cfg(not(windows))]
impl Capturer for StubCapturer {
    fn capture_frontmost(
        &self,
        _is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure> {
        Err(Failure::capture_error(
            "Snap Shot capture is not supported on this platform.",
        ))
    }
}
