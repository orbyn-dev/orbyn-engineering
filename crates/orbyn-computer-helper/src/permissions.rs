//! Permission inspection and System Settings deep-link backend for `orbyn-computer-helper`.

use std::sync::Arc;

use async_trait::async_trait;
use orbyn_computer::{DesktopDriver, HelperPermissionPane, HelperPermissionsStatus};

#[cfg(not(target_os = "macos"))]
use orbyn_computer::PermissionStatus;

/// Platform/test seam for reading TCC permissions and opening OS privacy settings panes.
#[async_trait]
pub trait PermissionBackend: Send + Sync {
    async fn status(&self) -> HelperPermissionsStatus;
    async fn open_pane(&self, pane: HelperPermissionPane) -> Result<(), String>;
}

/// Production permission backend: native TCC checks on macOS, `DesktopDriver::permissions()`
/// fallback on other platforms.
pub struct PlatformPermissionBackend {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    driver: Arc<dyn DesktopDriver>,
}

impl PlatformPermissionBackend {
    pub fn new(driver: Arc<dyn DesktopDriver>) -> Self {
        Self { driver }
    }
}

pub fn current_platform_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}

fn current_executable_path() -> Option<String> {
    std::env::current_exe()
        .ok()
        .map(|path| path.display().to_string())
}

#[async_trait]
impl PermissionBackend for PlatformPermissionBackend {
    async fn status(&self) -> HelperPermissionsStatus {
        #[cfg(target_os = "macos")]
        {
            tokio::task::spawn_blocking(move || {
                let accessibility =
                    crate::permissions_macos::is_granted(HelperPermissionPane::Accessibility);
                let screen_recording =
                    crate::permissions_macos::is_granted(HelperPermissionPane::ScreenRecording);
                let microphone =
                    crate::permissions_macos::is_granted(HelperPermissionPane::Microphone);
                let (bundle_id, bundle_path) = crate::permissions_macos::bundle_info();
                HelperPermissionsStatus {
                    platform: current_platform_name().to_owned(),
                    accessibility,
                    screen_recording,
                    microphone,
                    all_granted: accessibility && screen_recording,
                    screen_recording_requires_relaunch:
                        crate::permissions_macos::screen_recording_requires_relaunch(
                            screen_recording,
                        ),
                    ad_hoc_signed: crate::permissions_macos::ad_hoc_signed(),
                    bundle_id,
                    bundle_path,
                    executable_path: current_executable_path(),
                    helper_pid: std::process::id(),
                    detail: None,
                }
            })
            .await
            .unwrap_or_else(|err| HelperPermissionsStatus {
                platform: current_platform_name().to_owned(),
                accessibility: false,
                screen_recording: false,
                microphone: false,
                all_granted: false,
                screen_recording_requires_relaunch: None,
                ad_hoc_signed: None,
                bundle_id: None,
                bundle_path: None,
                executable_path: current_executable_path(),
                helper_pid: std::process::id(),
                detail: Some(format!("permission probe task failed: {err}")),
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            match self.driver.permissions().await {
                Ok(diag) => {
                    let accessibility = diag.accessibility == PermissionStatus::Granted;
                    let screen_recording = diag.screen_recording == PermissionStatus::Granted;
                    let detail = (!diag.notes.is_empty()).then(|| diag.notes.join("; "));
                    HelperPermissionsStatus {
                        platform: current_platform_name().to_owned(),
                        accessibility,
                        screen_recording,
                        microphone: false,
                        all_granted: accessibility && screen_recording,
                        screen_recording_requires_relaunch: None,
                        ad_hoc_signed: None,
                        bundle_id: None,
                        bundle_path: None,
                        executable_path: current_executable_path(),
                        helper_pid: std::process::id(),
                        detail,
                    }
                }
                Err(err) => HelperPermissionsStatus {
                    platform: current_platform_name().to_owned(),
                    accessibility: false,
                    screen_recording: false,
                    microphone: false,
                    all_granted: false,
                    screen_recording_requires_relaunch: None,
                    ad_hoc_signed: None,
                    bundle_id: None,
                    bundle_path: None,
                    executable_path: current_executable_path(),
                    helper_pid: std::process::id(),
                    detail: Some(err.to_string()),
                },
            }
        }
    }

    async fn open_pane(&self, pane: HelperPermissionPane) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            tokio::task::spawn_blocking(move || crate::permissions_macos::open_pane(pane))
                .await
                .map_err(|err| format!("open_pane task failed: {err}"))?
        }

        #[cfg(not(target_os = "macos"))]
        {
            Err(format!(
                "opening OS permission pane `{pane:?}` is not supported on {}",
                current_platform_name()
            ))
        }
    }
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::*;
    use orbyn_computer::FakeDesktopDriver;

    #[tokio::test]
    async fn open_pane_reports_unsupported_error_on_non_macos() {
        let backend = PlatformPermissionBackend::new(Arc::new(FakeDesktopDriver::new()));
        let err = backend
            .open_pane(HelperPermissionPane::Accessibility)
            .await
            .unwrap_err();
        assert!(
            err.contains("not supported"),
            "expected unsupported error, got: {err}"
        );
    }
}
