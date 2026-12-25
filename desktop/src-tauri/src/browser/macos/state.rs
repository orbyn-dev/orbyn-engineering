use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use tauri::{AppHandle, WebviewWindow, WindowEvent};

use super::super::policy::lock_unpoisoned;
use super::super::time_left;
use super::delegate::forget;

/// Names one job's delegate, counted from one so no job meets an earlier job's entry.
pub(super) static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

/// The windows whose destruction has been queued and not yet reported by the window system.
///
/// Tao names a window by the address of its `NSWindow`, and the Tauri runtime keeps that name in a
/// map that is never pruned. A window's `Destroyed` event is delivered after the window has closed,
/// so a job that builds its window straight after the previous job's teardown can be given the same
/// address; the late `Destroyed` then removes the new window from the runtime, every message for its
/// webview is dropped without an error, and the job waits for a page request that is never made. A
/// job therefore builds its window only once no earlier window is still being destroyed.
pub(super) struct Teardowns {
    pending: Mutex<usize>,
    done: Condvar,
}

pub(super) static TEARDOWNS: Teardowns = Teardowns {
    pending: Mutex::new(0),
    done: Condvar::new(),
};

impl Teardowns {
    pub(super) fn begin(&self) {
        *lock_unpoisoned(&self.pending) += 1;
    }

    pub(super) fn end(&self) {
        let mut pending = lock_unpoisoned(&self.pending);
        *pending = pending.saturating_sub(1);
        self.done.notify_all();
    }

    /// Waits until no window is being destroyed, or until the job's deadline. False means the
    /// deadline came first: the job answers with the timeout sentence and builds nothing.
    pub(super) fn settle(&self, deadline: Instant) -> bool {
        let mut pending = lock_unpoisoned(&self.pending);
        while *pending > 0 {
            let Some(left) = time_left(deadline) else {
                return false;
            };
            pending = self
                .done
                .wait_timeout(pending, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }
}

/// The job's window, gone however the job ends. The answer is published before this is dropped;
/// the drop queues the window's destruction on the main thread, and the webview's non-persistent
/// store is released with the webview that owns it.
pub(super) struct CheckWindow {
    app: AppHandle,
    job: u64,
    window: Option<WebviewWindow>,
    /// True from the moment the window's destruction is queued until the window system reports it.
    tearing: Arc<AtomicBool>,
}

impl CheckWindow {
    pub(super) fn new(app: &AppHandle, job: u64) -> Self {
        Self {
            app: app.clone(),
            job,
            window: None,
            tearing: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Keeps the window for teardown and gives the caller its own handle to the same window.
    pub(super) fn hold(&mut self, window: WebviewWindow) -> WebviewWindow {
        let client = window.clone();
        let tearing = self.tearing.clone();
        // The runtime calls this listener for the window's `Destroyed` event before it forgets the
        // window, and the next window's creation is queued behind that handler on the main thread.
        window.on_window_event(move |event| {
            if matches!(event, WindowEvent::Destroyed) && tearing.swap(false, Ordering::SeqCst) {
                TEARDOWNS.end();
            }
        });
        self.window = Some(window);
        client
    }
}

impl Drop for CheckWindow {
    fn drop(&mut self) {
        let Some(window) = self.window.take() else {
            // A job that failed before its window existed may still have installed a delegate.
            let app = self.app.clone();
            let job = self.job;
            let _ = app.run_on_main_thread(move || forget(job));
            return;
        };
        let app = self.app.clone();
        let job = self.job;
        let tearing = self.tearing.clone();
        tearing.store(true, Ordering::SeqCst);
        TEARDOWNS.begin();
        // This closure runs on the main thread. `destroy` posts the actual window close to the
        // event loop, which is also the main thread; the delegate is released here, after the close
        // is queued, so no later callback reaches a job that has already answered. The webview's
        // non-persistent store is released when the queued destruction runs. If the app is too far
        // into shutdown to take the message, the process exit is what releases them.
        let queued = app.run_on_main_thread(move || {
            if window.destroy().is_err() && tearing.swap(false, Ordering::SeqCst) {
                TEARDOWNS.end();
            }
            forget(job);
        });
        // No closure will run, so no `Destroyed` will come: the next job must not wait for one.
        if queued.is_err() && self.tearing.swap(false, Ordering::SeqCst) {
            TEARDOWNS.end();
        }
    }
}
