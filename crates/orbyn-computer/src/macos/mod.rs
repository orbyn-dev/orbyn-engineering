//! Native macOS desktop automation driver implementing [`DesktopDriver`].
//! All CoreFoundation, AppKit, Accessibility, ScreenCaptureKit, CoreGraphics, and Vision FFI runs
//! inside `tokio::task::spawn_blocking`; no raw OS pointers cross `.await` points.

mod app_icons;
mod apps;
mod ax;
mod capture;
mod cf;
mod input;
pub mod keymap;
mod ocr;
mod paste;
pub mod stream;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::DesktopDriver;
use crate::normalize::make_snapshot_id;
use crate::stream::{CapturedFrame, StreamConfig};
use crate::types::{
    AxAction, AxElement, AxTreeSnapshot, ComputerError, KeyAction, NativeApp, NativeDisplay,
    NativeWindow, ObserveOptions, PasteOptions, PasteResult, PermissionDiagnostics, PointerAction,
    WindowObservation, WindowScreenshot,
};

#[derive(Debug, Clone)]
struct SnapshotEntry {
    snapshot_id: String,
    pid: u32,
    paths: HashMap<String, Vec<usize>>,
}

#[derive(Debug, Default)]
struct SnapshotCache {
    by_window: HashMap<u64, SnapshotEntry>,
}

/// Native macOS [`DesktopDriver`] backed by AppKit, CoreGraphics, Accessibility,
/// ScreenCaptureKit, and Apple Vision.
#[derive(Debug, Clone, Default)]
pub struct MacOsDriver {
    cache: Arc<Mutex<SnapshotCache>>,
    active_stream: Arc<Mutex<Option<stream::MacOsFrameStream>>>,
    stream_gen: Arc<AtomicU64>,
}

impl MacOsDriver {
    pub fn new() -> Self {
        Self::default()
    }
}

async fn run_blocking<F, T>(f: F) -> Result<T, ComputerError>
where
    F: FnOnce() -> Result<T, ComputerError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|err| ComputerError::PlatformError(format!("blocking task failed: {err}")))?
}

#[async_trait]
impl DesktopDriver for MacOsDriver {
    async fn permissions(&self) -> Result<PermissionDiagnostics, ComputerError> {
        run_blocking(|| Ok(cf::probe_permissions())).await
    }

    async fn list_apps(&self) -> Result<Vec<NativeApp>, ComputerError> {
        run_blocking(apps::list_running_apps).await
    }

    async fn list_windows(&self, app_id: &str) -> Result<Vec<NativeWindow>, ComputerError> {
        let app_id = app_id.to_string();
        run_blocking(move || apps::list_app_windows(&app_id)).await
    }

    async fn resolve_window(&self, window_id: u64) -> Result<NativeWindow, ComputerError> {
        run_blocking(move || apps::find_window_by_id(window_id)).await
    }

    async fn observe_window(
        &self,
        window_id: u64,
        options: ObserveOptions,
    ) -> Result<WindowObservation, ComputerError> {
        let cache = Arc::clone(&self.cache);
        run_blocking(move || {
            let window = apps::find_window_by_id(window_id)?;
            let (snapshot, paths) = if options.max_elements == 0 {
                (
                    AxTreeSnapshot {
                        snapshot_id: make_snapshot_id(),
                        window_id: window.id,
                        elements: Vec::new(),
                        truncated: false,
                        max_depth_reached: 0,
                    },
                    HashMap::new(),
                )
            } else {
                ax::observe_ax_tree(&window, options.max_elements, options.max_depth)?
            };

            let captured = if options.include_screenshot || options.include_ocr {
                Some(capture::capture_window_png(window_id)?)
            } else {
                None
            };

            let ocr_boxes = if options.include_ocr {
                if let Some(ref shot) = captured {
                    ocr::recognize_text_from_png(&shot.png_bytes)?
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

            let screenshot = if options.include_screenshot {
                captured
            } else {
                None
            };

            if options.max_elements > 0 {
                let mut guard = cache
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.by_window.insert(
                    window_id,
                    SnapshotEntry {
                        snapshot_id: snapshot.snapshot_id.clone(),
                        pid: window.pid,
                        paths,
                    },
                );
            }

            Ok(WindowObservation {
                window,
                snapshot,
                ocr: ocr_boxes,
                screenshot,
            })
        })
        .await
    }

    async fn ax_action(
        &self,
        window_id: u64,
        snapshot_id: &str,
        element_id: &str,
        action: AxAction,
    ) -> Result<(), ComputerError> {
        let (pid, path) =
            {
                let guard = self
                    .cache
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let entry = guard.by_window.get(&window_id).ok_or_else(|| {
                    ComputerError::StaleSnapshot {
                        window_id,
                        expected: "<none>".to_string(),
                        actual: snapshot_id.to_string(),
                    }
                })?;
                if entry.snapshot_id != snapshot_id {
                    return Err(ComputerError::StaleSnapshot {
                        window_id,
                        expected: entry.snapshot_id.clone(),
                        actual: snapshot_id.to_string(),
                    });
                }
                let path = entry.paths.get(element_id).cloned().ok_or_else(|| {
                    ComputerError::ElementNotFound {
                        snapshot_id: snapshot_id.to_string(),
                        element_id: element_id.to_string(),
                    }
                })?;
                (entry.pid, path)
            };

        run_blocking(move || ax::perform_ax_action(pid, window_id, &path, &action)).await
    }

    async fn pointer(&self, window_id: u64, action: PointerAction) -> Result<(), ComputerError> {
        run_blocking(move || {
            input::require_accessibility_permission()?;
            let window = apps::find_window_by_id(window_id)?;
            input::activate_window(&window)?;
            input::perform_pointer(&window, &action)
        })
        .await
    }

    async fn key(&self, window_id: u64, action: KeyAction) -> Result<(), ComputerError> {
        run_blocking(move || {
            input::require_accessibility_permission()?;
            let window = apps::find_window_by_id(window_id)?;
            input::activate_window(&window)?;
            input::perform_key(&action)
        })
        .await
    }

    async fn paste(
        &self,
        window_id: u64,
        text: &str,
        options: PasteOptions,
    ) -> Result<PasteResult, ComputerError> {
        let text = text.to_string();
        run_blocking(move || {
            input::require_accessibility_permission()?;
            let window = apps::find_window_by_id(window_id)?;
            input::activate_window(&window)?;
            paste::safe_paste(&window, &text, &options)
        })
        .await
    }

    async fn activate_window(&self, window_id: u64) -> Result<(), ComputerError> {
        run_blocking(move || {
            let window = apps::find_window_by_id(window_id)?;
            input::activate_window(&window)
        })
        .await
    }

    async fn launch_app(&self, app_ref: &str) -> Result<NativeApp, ComputerError> {
        let app_ref = app_ref.to_string();
        run_blocking(move || apps::launch_app(&app_ref)).await
    }

    async fn close_app(&self, app_id: &str) -> Result<(), ComputerError> {
        let app_id = app_id.to_string();
        run_blocking(move || apps::close_app(&app_id)).await
    }

    async fn list_displays(&self) -> Result<Vec<NativeDisplay>, ComputerError> {
        run_blocking(capture::list_displays).await
    }

    async fn capture_display(
        &self,
        display_id: Option<u32>,
    ) -> Result<WindowScreenshot, ComputerError> {
        run_blocking(move || capture::capture_display_png(display_id)).await
    }

    async fn capture_window(&self, window_id: u64) -> Result<WindowScreenshot, ComputerError> {
        run_blocking(move || capture::capture_window_png(window_id)).await
    }

    async fn focused_element(
        &self,
        window_id: Option<u64>,
    ) -> Result<Option<AxElement>, ComputerError> {
        run_blocking(move || {
            let pid = match window_id {
                Some(wid) => Some(apps::find_window_by_id(wid)?.pid),
                None => None,
            };
            ax::focused_element_metadata(pid)
        })
        .await
    }

    async fn stream_start(
        &self,
        display_id: Option<u32>,
        config: StreamConfig,
    ) -> Result<u32, ComputerError> {
        let my_gen = self
            .stream_gen
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        let slot = Arc::clone(&self.active_stream);
        let gen_ref = Arc::clone(&self.stream_gen);
        run_blocking(move || {
            // Stop and drop any previously active stream strictly outside the mutex.
            let prev = slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(old) = prev {
                old.stop();
                drop(old);
            }
            if gen_ref.load(Ordering::SeqCst) != my_gen {
                return Err(ComputerError::PlatformError(
                    "stream start cancelled by a concurrent stop or newer start".to_string(),
                ));
            }
            let started = stream::MacOsFrameStream::start(display_id, config)?;
            let resolved_id = started.display_id();
            let displaced = {
                let mut guard = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if gen_ref.load(Ordering::SeqCst) != my_gen {
                    drop(guard);
                    started.stop();
                    drop(started);
                    return Err(ComputerError::PlatformError(
                        "stream start cancelled by a concurrent stop or newer start".to_string(),
                    ));
                }
                guard.replace(started)
            };
            if let Some(old) = displaced {
                old.stop();
                drop(old);
            }
            Ok(resolved_id)
        })
        .await
    }

    async fn stream_stop(&self) -> Result<(), ComputerError> {
        self.stream_gen.fetch_add(1, Ordering::SeqCst);
        let slot = Arc::clone(&self.active_stream);
        run_blocking(move || {
            let prev = slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(old) = prev {
                old.stop();
                drop(old);
            }
            Ok(())
        })
        .await
    }

    fn stop_stream_sync(&self) {
        self.stream_gen.fetch_add(1, Ordering::SeqCst);
        let prev = self
            .active_stream
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(old) = prev {
            old.stop();
            drop(old);
        }
    }

    async fn stream_latest(
        &self,
        since_seq: Option<u64>,
    ) -> Result<Option<CapturedFrame>, ComputerError> {
        let guard = self
            .active_stream
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(active) = guard.as_ref() else {
            return Ok(None);
        };
        Ok(match since_seq {
            Some(seq) => active.latest_since(seq),
            None => active.latest(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn permissions_runs_without_prompting() {
        let driver = MacOsDriver::new();
        let diag = driver.permissions().await.expect("probe macOS permissions");
        assert!(diag.notes.iter().any(|n| n == "platform: macos"));
    }

    #[tokio::test]
    async fn stop_bumps_stream_generation_to_invalidate_in_flight_starts() {
        let driver = MacOsDriver::new();
        assert_eq!(driver.stream_gen.load(Ordering::SeqCst), 0);
        driver.stop_stream_sync();
        assert_eq!(driver.stream_gen.load(Ordering::SeqCst), 1);
        driver.stream_stop().await.expect("stream stop");
        assert_eq!(driver.stream_gen.load(Ordering::SeqCst), 2);
    }
}
