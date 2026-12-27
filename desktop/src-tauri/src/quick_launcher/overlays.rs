//! Overlay window lifecycle: hidden menubar and quick-launcher windows are destroyed
//! after an idle timeout so their renderer processes can be released. Opening either
//! overlay again builds a fresh window through the normal `get_webview_window` miss.

use super::{LAUNCHER_WINDOW, MENUBAR_WINDOW, QuickLauncher};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewWindow};

/// A hidden overlay WebView is destroyed after this long without being shown.
pub(super) const OVERLAY_IDLE_TIMEOUT: Duration = Duration::from_secs(12 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Overlay {
    Menubar,
    Launcher,
}

impl Overlay {
    pub(super) const ALL: [Self; 2] = [Self::Menubar, Self::Launcher];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Menubar => MENUBAR_WINDOW,
            Self::Launcher => LAUNCHER_WINDOW,
        }
    }

    pub(super) fn from_label(label: &str) -> Option<Self> {
        match label {
            MENUBAR_WINDOW => Some(Self::Menubar),
            LAUNCHER_WINDOW => Some(Self::Launcher),
            _ => None,
        }
    }

    fn index(self) -> usize {
        usize::from(self == Self::Launcher)
    }
}

/// Hidden-since instants for the two overlays, kept pure so eviction, recreation and
/// active-window rules are tested without a WebView.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct HiddenOverlays {
    since: [Option<Instant>; 2],
}

impl HiddenOverlays {
    pub(super) fn active(&mut self, overlay: Overlay) {
        self.since[overlay.index()] = None;
    }

    pub(super) fn hidden(&mut self, overlay: Overlay, now: Instant) {
        // A repeated hide (such as the blur that follows hiding) must not extend idle time.
        self.since[overlay.index()].get_or_insert(now);
    }

    pub(super) fn forget_all(&mut self) {
        self.since = [None; 2];
    }

    fn is_empty(&self) -> bool {
        self.since.iter().all(Option::is_none)
    }

    pub(super) fn next_deadline(&self, timeout: Duration) -> Option<Instant> {
        self.since.iter().flatten().map(|&at| at + timeout).min()
    }

    /// Overlays hidden for at least `timeout` at `now`, removed from the tracker.
    pub(super) fn take_due(&mut self, now: Instant, timeout: Duration) -> Vec<Overlay> {
        let mut due = Vec::new();
        for overlay in Overlay::ALL {
            if let Some(at) = self.since[overlay.index()]
                && now.saturating_duration_since(at) >= timeout
            {
                self.since[overlay.index()] = None;
                due.push(overlay);
            }
        }
        due
    }
}

struct Shared {
    hidden: HiddenOverlays,
    app: Option<AppHandle>,
    queued: bool,
    stop: bool,
    worker: Option<JoinHandle<()>>,
}

pub(super) struct OverlayIdle {
    sync: Arc<(Mutex<Shared>, Condvar)>,
}

fn locked(lock: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wait<'a>(cv: &Condvar, state: MutexGuard<'a, Shared>) -> MutexGuard<'a, Shared> {
    cv.wait(state).unwrap_or_else(PoisonError::into_inner)
}

fn wait_timeout<'a>(
    cv: &Condvar,
    state: MutexGuard<'a, Shared>,
    timeout: Duration,
) -> MutexGuard<'a, Shared> {
    cv.wait_timeout(state, timeout)
        .unwrap_or_else(PoisonError::into_inner)
        .0
}

impl Default for OverlayIdle {
    fn default() -> Self {
        Self {
            sync: Arc::new((
                Mutex::new(Shared {
                    hidden: HiddenOverlays::default(),
                    app: None,
                    queued: false,
                    stop: false,
                    worker: None,
                }),
                Condvar::new(),
            )),
        }
    }
}

impl OverlayIdle {
    fn spawn_worker(worker_sync: Arc<(Mutex<Shared>, Condvar)>) -> JoinHandle<()> {
        thread::spawn(move || {
            let (lock, cv) = &*worker_sync;
            let mut state = locked(lock);
            loop {
                if state.stop {
                    break;
                }
                if state.queued {
                    state = wait(cv, state);
                    continue;
                }
                let Some(deadline) = state.hidden.next_deadline(OVERLAY_IDLE_TIMEOUT) else {
                    state = wait(cv, state);
                    continue;
                };
                let now = Instant::now();
                if deadline > now {
                    state = wait_timeout(cv, state, deadline - now);
                    continue;
                }
                let Some(app) = state.app.clone() else {
                    state = wait(cv, state);
                    continue;
                };
                state.queued = true;
                drop(state);
                let handle = app.clone();
                let dispatched = app.run_on_main_thread(move || evict_due(&handle));
                state = locked(lock);
                if dispatched.is_err() {
                    state.queued = false;
                    state.stop = true;
                    cv.notify_all();
                    break;
                }
            }
        })
    }
}

impl Drop for OverlayIdle {
    fn drop(&mut self) {
        let (lock, cv) = &*self.sync;
        let mut state = locked(lock);
        state.stop = true;
        cv.notify_all();
        let worker = state.worker.take();
        drop(state);
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }
}

impl OverlayIdle {
    fn update(&self, change: impl FnOnce(&mut Shared)) {
        let (lock, cv) = &*self.sync;
        if let Ok(mut state) = lock.lock() {
            change(&mut state);
            cv.notify_all();
        }
    }

    fn mark_active(&self, overlay: Overlay) {
        self.update(|state| {
            state.hidden.active(overlay);
            if state.hidden.is_empty() {
                state.app = None;
            }
        });
    }

    fn mark_hidden(&self, app: &AppHandle, overlay: Overlay, now: Instant) {
        self.update(|state| {
            if !state.stop {
                state.app = Some(app.clone());
                state.hidden.hidden(overlay, now);
                if state.worker.is_none() {
                    state.worker = Some(Self::spawn_worker(Arc::clone(&self.sync)));
                }
            }
        });
    }

    pub(super) fn forget_all(&self) {
        self.update(|state| {
            state.hidden.forget_all();
            state.app = None;
        });
    }

    fn take_due(&self, now: Instant) -> Vec<Overlay> {
        let mut state = locked(&self.sync.0);
        state.hidden.take_due(now, OVERLAY_IDLE_TIMEOUT)
    }

    fn sweep_finished(&self) {
        self.update(|state| {
            state.queued = false;
            if state.hidden.is_empty() {
                state.app = None;
            }
        });
    }
}

/// Only a confirmed hidden window may be destroyed. Both failures need another sweep.
pub(super) fn evict_if_hidden<E>(
    visible: Result<bool, E>,
    destroy: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    if !visible? {
        destroy()?;
    }
    Ok(())
}

fn evict_due(app: &AppHandle) {
    let launcher = app.state::<QuickLauncher>();
    let due = launcher.idle.take_due(Instant::now());
    for overlay in due {
        let Some(window) = app.get_webview_window(overlay.label()) else {
            continue;
        };
        if evict_if_hidden(window.is_visible(), || window.destroy()).is_err() {
            launcher.idle.mark_hidden(app, overlay, Instant::now());
        }
    }
    launcher.idle.sweep_finished();
}

pub(super) fn show_window(app: &AppHandle, window: &WebviewWindow) -> bool {
    let Some(overlay) = Overlay::from_label(window.label()) else {
        return false;
    };
    let launcher = app.state::<QuickLauncher>();
    if window.show().is_err() {
        // New windows start hidden. A failed reopen must keep the original deadline.
        launcher.idle.mark_hidden(app, overlay, Instant::now());
        return false;
    }
    launcher.idle.mark_active(overlay);
    let _ = window.set_focus();
    true
}

pub(crate) fn hide_window(app: &AppHandle, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.hide();
        if let Some(overlay) = Overlay::from_label(label) {
            app.state::<QuickLauncher>()
                .idle
                .mark_hidden(app, overlay, Instant::now());
        }
    }
}

pub(crate) fn hide_overlays(app: &AppHandle) {
    hide_window(app, MENUBAR_WINDOW);
    hide_window(app, LAUNCHER_WINDOW);
}
