//! What the shell remembers itself. The window's size and place are the window state
//! plugin's; this holds the zoom, which that plugin doesn't keep.

use crate::menu::Zoom;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::{AppHandle, Manager};

#[derive(Default, Deserialize, Serialize)]
struct Saved {
    zoom: Option<f64>,
}

struct SaveCoordinator {
    write_lock: Mutex<()>,
    latest_seq: AtomicU64,
}

impl SaveCoordinator {
    const fn new() -> Self {
        Self {
            write_lock: Mutex::new(()),
            latest_seq: AtomicU64::new(0),
        }
    }

    fn next_seq(&self) -> u64 {
        self.latest_seq.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn save_versioned(&self, path: &Path, zoom: f64, seq: u64) {
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if seq < self.latest_seq.load(Ordering::Acquire) {
            return;
        }
        save_sync_atomic(path, zoom, seq);
    }
}

static SAVER: SaveCoordinator = SaveCoordinator::new();

fn path(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_config_dir().ok()?.join("shell-state.json"))
}

/// A missing or damaged file is the same as a first launch.
pub fn load(app: &AppHandle) {
    let saved = path(app)
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok())
        .unwrap_or_default();
    *app.state::<Zoom>().0.lock().expect("zoom") = saved.zoom.unwrap_or(1.0);
}

fn save_sync_atomic(path: &Path, zoom: f64, seq: u64) {
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let Ok(bytes) = serde_json::to_vec(&Saved { zoom: Some(zoom) }) else {
        return;
    };
    let tmp = path.with_extension(format!("json.{seq}.tmp"));
    if std::fs::write(&tmp, &bytes).is_err() || std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::write(path, &bytes);
    }
}

pub fn save(app: &AppHandle) {
    let Some(path) = path(app) else { return };
    let (zoom, seq) = {
        let zoom_state = app.state::<Zoom>();
        let guard = zoom_state.0.lock().expect("zoom");
        (*guard, SAVER.next_seq())
    };
    tauri::async_runtime::spawn_blocking(move || SAVER.save_versioned(&path, zoom, seq));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn save_sync_writes_zoom_to_disk() {
        let dir = TempDir::new("shell-state");
        let file = dir.path().join("nested").join("shell-state.json");
        save_sync_atomic(&file, 1.25, 1);
        let bytes = std::fs::read(&file).expect("saved state");
        let saved: Saved = serde_json::from_slice(&bytes).expect("valid json");
        assert_eq!(saved.zoom, Some(1.25));
    }

    #[test]
    fn stale_zoom_save_cannot_overwrite_newer_sequence() {
        let dir = TempDir::new("shell-state-order");
        let file = dir.path().join("shell-state.json");
        let coord = SaveCoordinator::new();
        let seq1 = coord.next_seq();
        let seq2 = coord.next_seq();

        // Newer write completes first, then older write runs out of order.
        coord.save_versioned(&file, 1.5, seq2);
        coord.save_versioned(&file, 1.1, seq1);

        let bytes = std::fs::read(&file).expect("saved state");
        let saved: Saved = serde_json::from_slice(&bytes).expect("valid json");
        assert_eq!(saved.zoom, Some(1.5));
    }
}
