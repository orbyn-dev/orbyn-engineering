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
    Permission {
        detail: Option<String>,
    },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    NoWindow,
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    Region(RegionFailure),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Cancelled,
    CaptureError {
        detail: Option<String>,
    },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Excluded {
        app_name: String,
    },
}

/// Static reasons only. Never pass native errors or window details to the picker.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionFailure {
    Empty,
    Unverified,
    Display,
    Capture,
    Crop,
}

impl RegionFailure {
    fn reason(self) -> &'static str {
        match self {
            Self::Empty => "region_empty",
            Self::Unverified => "region_unverified",
            Self::Display => "region_display",
            Self::Capture => "region_capture",
            Self::Crop => "region_crop",
        }
    }
}

impl Failure {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn permission(detail: Option<String>) -> Self {
        Self::Permission { detail }
    }

    pub fn capture_error(detail: impl Into<String>) -> Self {
        let message = detail.into();
        Self::CaptureError {
            detail: (!message.trim().is_empty()).then_some(message),
        }
    }
}

pub struct Captured {
    pub selection: Option<super::selection::Selection>,
    pub png: Vec<u8>,
    pub app_name: String,
    pub window_title: String,
    pub app_id: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub accessible_text: Option<String>,
}

pub trait Capturer: Send + Sync {
    fn capture_frontmost(
        &self,
        is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure>;

    /// Optional timeout override for interactive selection overlays (e.g. macOS Point & Chat),
    /// honored only when `Flow` uses the default `CAPTURE_LIMIT`.
    fn timeout_override(&self) -> Option<Duration> {
        None
    }

    /// Asks the capturer to give up and return soon. The default does nothing: the stub and the
    /// Windows capturer have no long platform read to stop. The macOS capturer dismisses any live
    /// selection overlay and stops any AX walk so a cancelled capture cannot linger on screen.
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
        let effective_limit = if self.limit == CAPTURE_LIMIT {
            capturer.timeout_override().unwrap_or(self.limit)
        } else {
            self.limit
        };
        let deadline = Instant::now() + effective_limit;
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
                // outlive the capture limit.
                capturer.cancel();
                self.fail(&id, "timeout", None);
                return;
            }
            match receiver.recv_timeout((deadline - now).min(Duration::from_millis(10))) {
                Ok(Ok(captured)) => {
                    let stored = id.clone();
                    self.gate.settle(&id, move || self.store(&stored, captured));
                    return;
                }
                Ok(Err(failure)) => {
                    match failure {
                        Failure::Cancelled => {
                            let event_id = id.clone();
                            self.gate.settle(&id, move || {
                                self.events
                                    .emit("snapshot://cancelled", json!({ "id": event_id }))
                            });
                        }
                        Failure::Excluded { app_name } => {
                            let event_id = id.clone();
                            self.gate.settle(&id, move || {
                                self.events.emit(
                                    "snapshot://excluded",
                                    json!({ "id": event_id, "app_name": app_name }),
                                )
                            });
                        }
                        Failure::Permission { detail } => {
                            self.warn_and_fail(&id, "permission", detail.as_deref());
                        }
                        Failure::Region(stage) => self.fail(&id, stage.reason(), None),
                        Failure::NoWindow => self.fail(&id, "no_window", None),
                        Failure::CaptureError { detail } => {
                            self.warn_and_fail(&id, "capture_error", detail.as_deref());
                        }
                    }
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.fail(
                        &id,
                        "capture_error",
                        Some("Capture worker disconnected before returning a result."),
                    );
                    return;
                }
            }
        }
    }

    fn warn_and_fail(&self, id: &str, reason: &str, detail: Option<&str>) {
        if let Some(message) = detail {
            tracing::warn!(
                target: "snapshot::flow",
                capture_id = %id,
                reason,
                message = %message,
                "Snap Shot capture failed"
            );
        }
        self.fail(id, reason, detail);
    }

    fn fail(&self, id: &str, reason: &str, detail: Option<&str>) {
        self.gate.settle(id, || {
            let payload = match detail.map(str::trim).filter(|msg| !msg.is_empty()) {
                Some(message) => json!({ "id": id, "reason": reason, "message": message }),
                None => json!({ "id": id, "reason": reason }),
            };
            self.events.emit("snapshot://failed", payload)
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
        let mut capture = Capture::new(
            captured.png,
            captured.app_name,
            captured.window_title,
            captured.app_id,
            pending::captured_at_now(),
        )
        .with_dimensions(captured.width, captured.height)
        .with_accessible_text(captured.accessible_text);
        capture.selection = captured.selection;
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
