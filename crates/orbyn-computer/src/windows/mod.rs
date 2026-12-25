#![cfg(windows)]

mod apps;
mod capture;
mod input;
mod uia;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::DesktopDriver;
use crate::stream::{CapturedFrame, StreamConfig};
use crate::types::{
    AxAction, ComputerError, KeyAction, NativeApp, NativeDisplay, NativeWindow, ObserveOptions,
    PasteOptions, PasteResult, PermissionDiagnostics, PermissionStatus, PointerAction,
    WindowObservation, WindowScreenshot,
};

#[derive(Debug, Default)]
struct SnapshotCache {
    by_window: HashMap<u64, CachedSnapshot>,
}

#[derive(Debug)]
struct CachedSnapshot {
    snapshot_id: String,
    paths: HashMap<String, Vec<usize>>,
}

/// Native Windows desktop automation driver backed by Win32, UI Automation, and WinRT OCR.
#[derive(Debug, Default)]
pub struct WindowsDriver {
    cache: Arc<Mutex<SnapshotCache>>,
}

impl WindowsDriver {
    pub fn new() -> Self {
        Self {
            cache: Arc::new(Mutex::new(SnapshotCache::default())),
        }
    }
}

async fn run_blocking<T, F>(f: F) -> Result<T, ComputerError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ComputerError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|err| ComputerError::PlatformError(format!("blocking task failed: {err}")))?
}

#[async_trait]
impl DesktopDriver for WindowsDriver {
    async fn permissions(&self) -> Result<PermissionDiagnostics, ComputerError> {
        Ok(PermissionDiagnostics {
            screen_recording: PermissionStatus::Granted,
            accessibility: PermissionStatus::Granted,
            input_monitoring: PermissionStatus::Granted,
            notes: vec!["platform: windows".to_string()],
        })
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
            let (snapshot, paths) = uia::snapshot_window_tree(
                window_id,
                window.bounds,
                options.max_elements,
                options.max_depth,
            )?;

            let captured = if options.include_screenshot || options.include_ocr {
                Some(capture::capture_window_png(window_id)?)
            } else {
                None
            };

            let ocr = if options.include_ocr {
                if let Some(shot) = captured.as_ref() {
                    capture::recognize_text_from_png(&shot.png_bytes)?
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

            let mut guard = cache
                .lock()
                .map_err(|_| ComputerError::PlatformError("snapshot cache poisoned".to_string()))?;
            guard.by_window.insert(
                window_id,
                CachedSnapshot {
                    snapshot_id: snapshot.snapshot_id.clone(),
                    paths,
                },
            );

            Ok(WindowObservation {
                window,
                snapshot,
                ocr,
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
        let path = {
            let guard = self
                .cache
                .lock()
                .map_err(|_| ComputerError::PlatformError("snapshot cache poisoned".to_string()))?;
            let Some(entry) = guard.by_window.get(&window_id) else {
                return Err(ComputerError::StaleSnapshot {
                    window_id,
                    expected: "<none>".to_string(),
                    actual: snapshot_id.to_string(),
                });
            };
            if entry.snapshot_id != snapshot_id {
                return Err(ComputerError::StaleSnapshot {
                    window_id,
                    expected: entry.snapshot_id.clone(),
                    actual: snapshot_id.to_string(),
                });
            }
            let Some(path) = entry.paths.get(element_id) else {
                return Err(ComputerError::ElementNotFound {
                    snapshot_id: snapshot_id.to_string(),
                    element_id: element_id.to_string(),
                });
            };
            path.clone()
        };

        run_blocking(move || {
            let _ = apps::find_window_by_id(window_id)?;
            uia::perform_uia_action(window_id, &path, &action)
        })
        .await
    }

    async fn pointer(&self, window_id: u64, action: PointerAction) -> Result<(), ComputerError> {
        run_blocking(move || {
            let window = apps::find_window_by_id(window_id)?;
            input::perform_pointer(&window, &action)
        })
        .await
    }

    async fn key(&self, window_id: u64, action: KeyAction) -> Result<(), ComputerError> {
        run_blocking(move || {
            let window = apps::find_window_by_id(window_id)?;
            input::activate_window(&window)?;
            input::perform_key(&window, &action)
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
            let window = apps::find_window_by_id(window_id)?;
            input::safe_paste(&window, &text, &options)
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

    async fn launch_app(&self, _app_ref: &str) -> Result<NativeApp, ComputerError> {
        Err(ComputerError::UnsupportedPlatform(
            "launch_app is not yet implemented on windows".to_string(),
        ))
    }

    async fn list_displays(&self) -> Result<Vec<NativeDisplay>, ComputerError> {
        Err(ComputerError::UnsupportedPlatform(
            "list_displays is not yet implemented on windows".to_string(),
        ))
    }

    async fn capture_display(
        &self,
        _display_id: Option<u32>,
    ) -> Result<WindowScreenshot, ComputerError> {
        Err(ComputerError::UnsupportedPlatform(
            "capture_display is not yet implemented on windows".to_string(),
        ))
    }

    async fn stream_start(
        &self,
        _display_id: Option<u32>,
        _config: StreamConfig,
    ) -> Result<u32, ComputerError> {
        Err(ComputerError::UnsupportedPlatform(
            "stream_start is not yet implemented on windows".to_string(),
        ))
    }

    async fn stream_stop(&self) -> Result<(), ComputerError> {
        Ok(())
    }

    async fn stream_latest(
        &self,
        _since_seq: Option<u64>,
    ) -> Result<Option<CapturedFrame>, ComputerError> {
        Ok(None)
    }
}
