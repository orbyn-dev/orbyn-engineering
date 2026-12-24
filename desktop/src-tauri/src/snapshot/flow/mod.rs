//! The platform-independent capture flow: one id, `started`, then `ready`, `excluded` or `failed`, within ten
//! seconds and cancelled by its id. A second start is ignored.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::exclusion;
use super::pending::{self, Capture, Pending};
use super::settings::Settings;

pub const MAX_PNG_BYTES: usize = 40 * 1024 * 1024;
const CAPTURE_LIMIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    // Only the macOS capturer refuses for permission; the test covers this reason on every OS.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Permission,
    NoWindow,
    CaptureError,
    Excluded {
        app_name: String,
    },
}

pub struct Captured {
    pub png: Vec<u8>,
    pub app_name: String,
    pub window_title: String,
    pub app_id: String,
    pub accessible_text: Option<String>,
}

pub trait Capturer: Send + Sync {
    fn capture_frontmost(
        &self,
        is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure>;

    /// Asks the capturer to give up and return soon. The default does nothing: the stub and the
    /// Windows capturer have no long platform read to stop. The macOS capturer checks it before
    /// the AX read and the AX walk checks it on every node, so a capture the flow has given up on
    /// cannot keep reading another app's window.
    fn cancel(&self) {}
}

pub trait Events: Send + Sync {
    fn emit(&self, name: &str, payload: Value);
}

type Active = (String, Arc<AtomicBool>);

#[derive(Default)]
pub struct Gate {
    active: Mutex<Option<Active>>,
}

impl Gate {
    pub fn cancel(&self, id: &str) -> bool {
        let Ok(mut active) = self.active.lock() else {
            return false;
        };
        let cancelled = match active.as_ref() {
            Some((current, cancelled)) if current == id => Some(cancelled.clone()),
            _ => None,
        };
        let Some(cancelled) = cancelled else {
            return false;
        };
        cancelled.store(true, Ordering::SeqCst);
        // Release the slot now, so a fresh start does not reuse the discarded id.
        *active = None;
        true
    }

    fn settle(&self, id: &str, action: impl FnOnce()) {
        let proceed = {
            let Ok(mut active) = self.active.lock() else {
                return;
            };
            let cancelled = match active.as_ref() {
                Some((current, cancelled)) if current == id => Some(cancelled.clone()),
                _ => None,
            };
            let Some(cancelled) = cancelled else {
                return;
            };
            let proceed = !cancelled.load(Ordering::SeqCst);
            *active = None;
            proceed
        };
        if proceed {
            action();
        }
    }
}

#[derive(Clone)]
pub struct Flow {
    pub(crate) pending: Arc<Mutex<Pending>>,
    pub(crate) gate: Arc<Gate>,
    events: Arc<dyn Events>,
    limit: Duration,
}

impl Flow {
    pub fn new(pending: Arc<Mutex<Pending>>, gate: Arc<Gate>, events: Arc<dyn Events>) -> Self {
        Self {
            pending,
            gate,
            events,
            limit: CAPTURE_LIMIT,
        }
    }

    pub fn begin(&self) -> Result<(String, Option<Arc<AtomicBool>>), ()> {
        let (id, cancelled) = {
            let mut active = self.gate.active.lock().map_err(|_| ())?;
            if let Some((current, _)) = active.as_ref() {
                return Ok((current.clone(), None));
            }
            let id = pending::new_id();
            let cancelled = Arc::new(AtomicBool::new(false));
            *active = Some((id.clone(), cancelled.clone()));
            (id, cancelled)
        };
        self.events.emit("snapshot://started", json!({ "id": id }));
        Ok((id, Some(cancelled)))
    }

    pub fn run(
        &self,
        id: String,
        cancelled: Arc<AtomicBool>,
        capturer: Box<dyn Capturer>,
        settings: Settings,
        own_bundle_id: String,
    ) {
        // One shared handle: the thread reads through it and the flow asks it to stop when the
        // capture is discarded or times out.
        let capturer: Arc<dyn Capturer> = Arc::from(capturer);
        if cancelled.load(Ordering::SeqCst) {
            capturer.cancel();
            self.gate.settle(&id, || {});
            return;
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        let reading = Arc::clone(&capturer);
        let _ = std::thread::spawn(move || {
            let excluded = |app_id: &str, app_name: &str| {
                exclusion::is_excluded(app_id, app_name, &own_bundle_id, &settings)
            };
            let _ = sender.send(reading.capture_frontmost(&excluded));
        });
        let deadline = Instant::now() + self.limit;
        loop {
            if cancelled.load(Ordering::SeqCst) {
                // The page discarded the capture: stop the read instead of leaving it running.
                capturer.cancel();
                self.gate.settle(&id, || {});
                return;
            }
            let now = Instant::now();
            if now >= deadline {
                // Ask the capture thread to stop, so a platform read that honours the flag cannot
                // outlive the ten-second capture limit.
                capturer.cancel();
                self.fail(&id, "timeout");
                return;
            }
            match receiver.recv_timeout((deadline - now).min(Duration::from_millis(10))) {
                Ok(Ok(captured)) => {
                    let stored = id.clone();
                    self.gate.settle(&id, move || self.store(&stored, captured));
                    return;
                }
                Ok(Err(Failure::Excluded { app_name })) => {
                    let event_id = id.clone();
                    self.gate.settle(&id, move || {
                        self.events.emit(
                            "snapshot://excluded",
                            json!({ "id": event_id, "app_name": app_name }),
                        )
                    });
                    return;
                }
                Ok(Err(failure)) => {
                    let reason = match failure {
                        Failure::Permission => "permission",
                        Failure::NoWindow => "no_window",
                        Failure::CaptureError => "capture_error",
                        Failure::Excluded { .. } => "excluded",
                    };
                    self.fail(&id, reason);
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.fail(&id, "capture_error");
                    return;
                }
            }
        }
    }

    fn fail(&self, id: &str, reason: &str) {
        self.gate.settle(id, || {
            self.events
                .emit("snapshot://failed", json!({ "id": id, "reason": reason }))
        });
    }

    fn store(&self, id: &str, captured: Captured) {
        if captured.png.len() > MAX_PNG_BYTES {
            self.events.emit(
                "snapshot://failed",
                json!({ "id": id, "reason": "too_large" }),
            );
            return;
        }
        let capture = Capture::new(
            captured.png,
            captured.app_name,
            captured.window_title,
            captured.app_id,
            pending::captured_at_now(),
        )
        .with_accessible_text(captured.accessible_text);
        let stored = match self.pending.lock() {
            Ok(mut pending) => {
                pending.insert_with_id(id.to_owned(), capture);
                true
            }
            Err(_) => false,
        };
        if stored {
            self.events.emit("snapshot://ready", json!({ "id": id }));
        } else {
            self.events.emit(
                "snapshot://failed",
                json!({ "id": id, "reason": "capture_error" }),
            );
        }
    }
}

#[cfg(test)]
mod tests;
