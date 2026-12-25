//! Floating macOS System Settings permission guide and non-blocking `1000ms` polling loop.
//!
//! Deep-links directly to macOS Accessibility, Screen Recording, and Microphone privacy panes,
//! checks grant status per pane, and emits `"computer:permissions_updated"` until every requested
//! pane is granted or polling is cancelled.

use serde::{Deserialize, Serialize};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// Tauri event emitted when polled permission status updates.
pub const EVENT_PERMISSIONS_UPDATED: &str = "computer:permissions_updated";

/// Default non-blocking polling interval.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(1_000);

/// macOS System Settings privacy panes required for Computer Use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionPane {
    Accessibility,
    ScreenRecording,
    Microphone,
}

impl PermissionPane {
    pub const ALL: [Self; 3] = [Self::Accessibility, Self::ScreenRecording, Self::Microphone];

    /// Deep-link URL opening the exact macOS System Settings privacy pane.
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

/// Grant status for a single privacy pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionPaneStatus {
    pub pane: PermissionPane,
    pub granted: bool,
    pub settings_url: String,
}

/// Aggregated permission status returned by `computer_permissions_status` and poll events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionsGuideStatus {
    pub platform: &'static str,
    pub accessibility: bool,
    pub screen_recording: bool,
    pub microphone: bool,
    pub all_granted: bool,
    pub polling: bool,
    pub panes: Vec<PermissionPaneStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_recording_requires_relaunch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ad_hoc_signed: Option<bool>,
}

/// Platform seam for checking and opening OS privacy panes.
pub trait PermissionChecker: Send + Sync {
    fn is_granted(&self, pane: PermissionPane) -> bool;
    fn open_pane(&self, pane: PermissionPane) -> Result<(), String>;
}

/// Native OS permission checker.
pub struct PlatformPermissionChecker;

impl PermissionChecker for PlatformPermissionChecker {
    fn is_granted(&self, pane: PermissionPane) -> bool {
        platform::is_granted(pane)
    }

    fn open_pane(&self, pane: PermissionPane) -> Result<(), String> {
        platform::open_pane(pane)
    }
}

struct ActivePoll {
    signal: Arc<(Mutex<bool>, Condvar)>,
}

/// Manages permission status inspection and the non-blocking `1000ms` poll loop.
#[derive(Default)]
pub struct PermissionsGuide {
    active_poll: Mutex<Option<ActivePoll>>,
}

impl Drop for PermissionsGuide {
    fn drop(&mut self) {
        self.stop_poll();
    }
}

impl PermissionsGuide {
    pub fn is_polling(&self) -> bool {
        self.active_poll
            .lock()
            .map(|guard| {
                guard.as_ref().is_some_and(|poll| {
                    poll.signal
                        .0
                        .lock()
                        .map(|cancelled| !*cancelled)
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false)
    }

    /// Reads current grant status across all panes using the native platform checker.
    pub fn status(&self) -> PermissionsGuideStatus {
        self.status_with(&PlatformPermissionChecker, &PermissionPane::ALL)
    }

    /// Reads current grant status using an injectable `PermissionChecker`.
    pub fn status_with(
        &self,
        checker: &dyn PermissionChecker,
        requested: &[PermissionPane],
    ) -> PermissionsGuideStatus {
        let accessibility = checker.is_granted(PermissionPane::Accessibility);
        let screen_recording = checker.is_granted(PermissionPane::ScreenRecording);
        let microphone = checker.is_granted(PermissionPane::Microphone);
        let panes = PermissionPane::ALL
            .into_iter()
            .map(|pane| PermissionPaneStatus {
                pane,
                granted: match pane {
                    PermissionPane::Accessibility => accessibility,
                    PermissionPane::ScreenRecording => screen_recording,
                    PermissionPane::Microphone => microphone,
                },
                settings_url: pane.settings_url().to_owned(),
            })
            .collect();
        let target_panes = if requested.is_empty() {
            &PermissionPane::ALL[..]
        } else {
            requested
        };
        let all_granted = target_panes.iter().all(|pane| match pane {
            PermissionPane::Accessibility => accessibility,
            PermissionPane::ScreenRecording => screen_recording,
            PermissionPane::Microphone => microphone,
        });
        PermissionsGuideStatus {
            platform: current_platform(),
            accessibility,
            screen_recording,
            microphone,
            all_granted,
            polling: self.is_polling(),
            panes,
            screen_recording_requires_relaunch: platform::screen_recording_requires_relaunch(
                screen_recording,
            ),
            ad_hoc_signed: platform::ad_hoc_signed(),
        }
    }

    /// Opens the requested System Settings privacy pane.
    pub fn open_pane(pane: PermissionPane) -> Result<(), String> {
        PlatformPermissionChecker.open_pane(pane)
    }

    /// Starts non-blocking `1000ms` polling that emits `"computer:permissions_updated"` to
    /// the main window and stops automatically once all requested panes are granted.
    pub fn start_poll(&self, app: AppHandle, panes: Vec<PermissionPane>) -> PermissionsGuideStatus {
        let checker = Arc::new(PlatformPermissionChecker);
        self.start_poll_with(panes, DEFAULT_POLL_INTERVAL, checker, move |status| {
            let _ = app.emit_to("main", EVENT_PERMISSIONS_UPDATED, &status);
        })
    }

    /// Testable polling loop accepting a custom interval, checker, and emit callback.
    pub fn start_poll_with<F>(
        &self,
        panes: Vec<PermissionPane>,
        interval: Duration,
        checker: Arc<dyn PermissionChecker>,
        on_update: F,
    ) -> PermissionsGuideStatus
    where
        F: Fn(PermissionsGuideStatus) + Send + 'static,
    {
        self.stop_poll();

        let requested = if panes.is_empty() {
            PermissionPane::ALL.to_vec()
        } else {
            panes
        };
        let initial = build_status(checker.as_ref(), &requested, false);
        if initial.all_granted {
            on_update(initial.clone());
            return initial;
        }

        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        if let Ok(mut guard) = self.active_poll.lock() {
            *guard = Some(ActivePoll {
                signal: Arc::clone(&signal),
            });
        }

        let started = build_status(checker.as_ref(), &requested, true);
        let signal_worker = Arc::clone(&signal);
        std::thread::spawn(move || {
            let (lock, cvar) = &*signal_worker;
            loop {
                let guard = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let (mut cancelled, _) = cvar
                    .wait_timeout_while(guard, interval, |is_cancelled| !*is_cancelled)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if *cancelled {
                    break;
                }
                drop(cancelled);

                let mut status = build_status(checker.as_ref(), &requested, true);
                if status.all_granted {
                    cancelled = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    *cancelled = true;
                    drop(cancelled);
                    status.polling = false;
                    on_update(status);
                    break;
                }
                on_update(status);
            }
        });

        started
    }

    /// Stops any active polling loop cleanly and wakes the poll thread immediately.
    pub fn stop_poll(&self) {
        if let Ok(mut guard) = self.active_poll.lock()
            && let Some(active) = guard.take()
        {
            let (lock, cvar) = &*active.signal;
            let mut cancelled = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *cancelled = true;
            cvar.notify_all();
        }
    }
}

fn build_status(
    checker: &dyn PermissionChecker,
    requested: &[PermissionPane],
    polling: bool,
) -> PermissionsGuideStatus {
    let accessibility = checker.is_granted(PermissionPane::Accessibility);
    let screen_recording = checker.is_granted(PermissionPane::ScreenRecording);
    let microphone = checker.is_granted(PermissionPane::Microphone);
    let panes = PermissionPane::ALL
        .into_iter()
        .map(|pane| PermissionPaneStatus {
            pane,
            granted: match pane {
                PermissionPane::Accessibility => accessibility,
                PermissionPane::ScreenRecording => screen_recording,
                PermissionPane::Microphone => microphone,
            },
            settings_url: pane.settings_url().to_owned(),
        })
        .collect();
    let all_granted = requested.iter().all(|pane| match pane {
        PermissionPane::Accessibility => accessibility,
        PermissionPane::ScreenRecording => screen_recording,
        PermissionPane::Microphone => microphone,
    });
    PermissionsGuideStatus {
        platform: current_platform(),
        accessibility,
        screen_recording,
        microphone,
        all_granted,
        polling,
        panes,
        screen_recording_requires_relaunch: platform::screen_recording_requires_relaunch(
            screen_recording,
        ),
        ad_hoc_signed: platform::ad_hoc_signed(),
    }
}

const fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}

#[cfg(target_os = "macos")]
use super::permissions_macos as platform;

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::PermissionPane;

    pub fn is_granted(_pane: PermissionPane) -> bool {
        true
    }

    pub fn open_pane(_pane: PermissionPane) -> Result<(), String> {
        Ok(())
    }

    pub const fn screen_recording_requires_relaunch(_granted: bool) -> Option<bool> {
        None
    }

    pub const fn ad_hoc_signed() -> Option<bool> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::channel;

    struct FakeChecker {
        accessibility: AtomicBool,
        screen_recording: AtomicBool,
        microphone: AtomicBool,
    }

    impl FakeChecker {
        fn new(accessibility: bool, screen_recording: bool, microphone: bool) -> Self {
            Self {
                accessibility: AtomicBool::new(accessibility),
                screen_recording: AtomicBool::new(screen_recording),
                microphone: AtomicBool::new(microphone),
            }
        }
    }

    impl PermissionChecker for FakeChecker {
        fn is_granted(&self, pane: PermissionPane) -> bool {
            match pane {
                PermissionPane::Accessibility => self.accessibility.load(Ordering::SeqCst),
                PermissionPane::ScreenRecording => self.screen_recording.load(Ordering::SeqCst),
                PermissionPane::Microphone => self.microphone.load(Ordering::SeqCst),
            }
        }

        fn open_pane(&self, _pane: PermissionPane) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn settings_urls_match_macos_privacy_panes() {
        assert_eq!(
            PermissionPane::Accessibility.settings_url(),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        );
        assert_eq!(
            PermissionPane::ScreenRecording.settings_url(),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        );
        assert_eq!(
            PermissionPane::Microphone.settings_url(),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
        );
    }

    #[test]
    fn poll_emits_updates_and_stops_when_all_requested_panes_granted() {
        let guide = PermissionsGuide::default();
        let checker = Arc::new(FakeChecker::new(false, true, false));
        let (tx, rx) = channel();

        let started = guide.start_poll_with(
            vec![
                PermissionPane::Accessibility,
                PermissionPane::ScreenRecording,
            ],
            Duration::from_millis(10),
            Arc::clone(&checker) as Arc<dyn PermissionChecker>,
            move |status| {
                let _ = tx.send(status);
            },
        );
        assert!(started.polling);
        assert!(!started.all_granted);

        // First poll sees Accessibility still false.
        let first = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(!first.all_granted);
        assert!(first.polling);

        // Grant Accessibility; poll should emit all_granted=true, polling=false and exit.
        checker.accessibility.store(true, Ordering::SeqCst);
        let mut final_status = None;
        for _ in 0..20 {
            let next = rx.recv_timeout(Duration::from_secs(1)).unwrap();
            if next.all_granted {
                final_status = Some(next);
                break;
            }
        }
        let granted = final_status.expect("expected granted status from poll");
        assert!(granted.all_granted);
        assert!(!granted.polling);
        assert!(!guide.is_polling());
    }

    #[test]
    fn stop_poll_cancels_active_poll_cleanly() {
        let guide = PermissionsGuide::default();
        let checker = Arc::new(FakeChecker::new(false, false, false));
        let started = guide.start_poll_with(
            vec![PermissionPane::Accessibility],
            Duration::from_millis(20),
            checker,
            |_| {},
        );
        assert!(started.polling);
        assert!(guide.is_polling());

        guide.stop_poll();
        assert!(!guide.is_polling());
    }

    #[test]
    fn status_exposes_relaunch_hint_and_keeps_optional_fields_backwards_compatible() {
        let guide = PermissionsGuide::default();
        let ungranted = FakeChecker::new(true, false, true);
        let status = guide.status_with(&ungranted, &PermissionPane::ALL);
        #[cfg(target_os = "macos")]
        {
            assert_eq!(status.screen_recording_requires_relaunch, Some(true));
            assert!(status.ad_hoc_signed.is_some());
        }
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(status.screen_recording_requires_relaunch, None);
            assert_eq!(status.ad_hoc_signed, None);
        }

        let granted = FakeChecker::new(true, true, true);
        let granted_status = guide.status_with(&granted, &PermissionPane::ALL);
        #[cfg(target_os = "macos")]
        assert_eq!(
            granted_status.screen_recording_requires_relaunch,
            Some(false)
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(granted_status.screen_recording_requires_relaunch, None);

        // Legacy payload without optional fields still deserializes cleanly.
        let legacy_json = r#"{"platform":"macos","accessibility":true,"screen_recording":false,"microphone":false,"all_granted":false,"polling":false,"panes":[]}"#;
        let parsed: PermissionsGuideStatus = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.screen_recording_requires_relaunch, None);
        assert_eq!(parsed.ad_hoc_signed, None);
    }
}
