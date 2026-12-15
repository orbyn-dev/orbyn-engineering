//! The machine's power state, observed natively by the macOS shell. The service
//! pauses background work from it: every profile while the screen is locked, and
//! Saver also on battery power or in Low Power Mode.
//!
//! On macOS, state is read once natively on startup and updated via IOKit,
//! CoreFoundation distributed notifications, and `NSNotificationCenter` on a
//! dedicated `CFRunLoop`, with zero periodic polling and zero subprocess forks.

#[cfg(target_os = "macos")]
mod ffi;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
use std::sync::{Arc, Condvar, Mutex};
#[cfg(target_os = "macos")]
use std::thread::JoinHandle;
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

use tauri::AppHandle;

/// A point-in-time snapshot of the host power and screen-lock state sent to `orbynd`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PowerSnapshot {
    pub locked: bool,
    pub on_battery: bool,
    pub low_power: bool,
}

impl PowerSnapshot {
    /// Serializes the snapshot to the JSON line format consumed by `orbynd`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn to_json(self) -> serde_json::Value {
        serde_json::json!({
            "type": "power",
            "locked": self.locked,
            "on_battery": self.on_battery,
            "low_power": self.low_power,
        })
    }
}

/// Tracks the latest power state and deduplicates unchanged snapshots.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Default)]
pub(crate) struct PowerStateTracker {
    current: PowerSnapshot,
    last_sent: Option<PowerSnapshot>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl PowerStateTracker {
    pub(crate) fn new(initial: PowerSnapshot) -> Self {
        Self {
            current: initial,
            last_sent: None,
        }
    }

    /// Returns the initial snapshot once, marking it as sent.
    pub(crate) fn take_initial(&mut self) -> Option<PowerSnapshot> {
        if self.last_sent.is_some() {
            return None;
        }
        self.last_sent = Some(self.current);
        Some(self.current)
    }

    pub(crate) fn set_locked(&mut self, locked: bool) -> Option<PowerSnapshot> {
        self.current.locked = locked;
        self.take_if_changed()
    }

    pub(crate) fn set_on_battery(&mut self, on_battery: bool) -> Option<PowerSnapshot> {
        self.current.on_battery = on_battery;
        self.take_if_changed()
    }

    pub(crate) fn set_low_power(&mut self, low_power: bool) -> Option<PowerSnapshot> {
        self.current.low_power = low_power;
        self.take_if_changed()
    }

    fn take_if_changed(&mut self) -> Option<PowerSnapshot> {
        if self.last_sent == Some(self.current) {
            return None;
        }
        self.last_sent = Some(self.current);
        Some(self.current)
    }
}

/// Handle to a running power monitor. Dropping or calling [`Self::stop`] stops
/// the observer thread and unregisters all native macOS observers cleanly.
pub struct PowerMonitorHandle {
    #[cfg(target_os = "macos")]
    inner: Option<macos::MacosMonitor>,
    #[cfg(target_os = "macos")]
    startup_sync: Option<StartupSync>,
}

impl PowerMonitorHandle {
    /// Stops the power monitor and waits for its observer thread to exit.
    #[allow(dead_code)]
    pub fn stop(mut self) {
        self.stop_in_place();
    }

    fn stop_in_place(&mut self) {
        #[cfg(target_os = "macos")]
        {
            if let Some(sync) = self.startup_sync.take() {
                sync.stop();
            }
            if let Some(mut inner) = self.inner.take() {
                inner.stop();
            }
        }
    }
}

impl Drop for PowerMonitorHandle {
    fn drop(&mut self) {
        self.stop_in_place();
    }
}

#[cfg(target_os = "macos")]
struct StartupSync {
    stop_signal: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

#[cfg(target_os = "macos")]
impl StartupSync {
    /// `power::start` is called right before `launch_core`, so `Core` may still be `None` for
    /// a few hundred milliseconds on startup. This one-shot helper waits until `Core` is ready
    /// (bounded to 10s, interruptible on shutdown), delivers the latest snapshot once, and exits.
    fn spawn(app: AppHandle, latest: Arc<Mutex<PowerSnapshot>>) -> Self {
        let stop_signal = Arc::new((Mutex::new(false), Condvar::new()));
        let worker_signal = Arc::clone(&stop_signal);
        let thread = std::thread::Builder::new()
            .name("orbyn-power-initial-sync".into())
            .spawn(move || {
                const CHECK_INTERVAL: Duration = Duration::from_millis(250);
                const MAX_WAIT: Duration = Duration::from_secs(10);
                let deadline = Instant::now() + MAX_WAIT;
                let (lock, cvar) = &*worker_signal;
                let mut stopped = match lock.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                while !*stopped && Instant::now() < deadline {
                    if crate::core_app_url(&app).is_some() {
                        let snapshot = match latest.lock() {
                            Ok(guard) => *guard,
                            Err(poisoned) => *poisoned.into_inner(),
                        };
                        crate::tell_core(&app, snapshot.to_json());
                        break;
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    let wait = remaining.min(CHECK_INTERVAL);
                    stopped = match cvar.wait_timeout(stopped, wait) {
                        Ok((guard, _)) => guard,
                        Err(poisoned) => poisoned.into_inner().0,
                    };
                }
            })
            .ok();
        Self {
            stop_signal,
            thread,
        }
    }

    fn stop(mut self) {
        let (lock, cvar) = &*self.stop_signal;
        {
            let mut stopped = match lock.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            *stopped = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(target_os = "macos")]
static ACTIVE_MONITOR: Mutex<Option<PowerMonitorHandle>> = Mutex::new(None);

/// Starts the native macOS power observer and keeps it running for the app lifetime.
#[cfg(target_os = "macos")]
pub fn start(app: &AppHandle) {
    let handle = start_monitor(app);
    let mut slot = match ACTIVE_MONITOR.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    *slot = Some(handle);
}

/// Starts a native macOS power observer and returns a handle that stops it on [`PowerMonitorHandle::stop`] or drop.
#[cfg(target_os = "macos")]
pub fn start_monitor(app: &AppHandle) -> PowerMonitorHandle {
    let latest = Arc::new(Mutex::new(macos::read_snapshot()));
    let latest_for_sink = Arc::clone(&latest);
    let app_for_sink = app.clone();
    let sink = Arc::new(move |snapshot: PowerSnapshot| {
        match latest_for_sink.lock() {
            Ok(mut guard) => *guard = snapshot,
            Err(poisoned) => *poisoned.into_inner() = snapshot,
        }
        crate::tell_core(&app_for_sink, snapshot.to_json());
    });
    let inner = macos::MacosMonitor::start(sink);
    let startup_sync = if crate::core_app_url(app).is_none() {
        Some(StartupSync::spawn(app.clone(), latest))
    } else {
        None
    };
    PowerMonitorHandle {
        inner: Some(inner),
        startup_sync,
    }
}

/// Non-macOS targets report no power state yet, so nothing pauses there.
#[cfg(not(target_os = "macos"))]
pub fn start(_app: &AppHandle) {}

/// Non-macOS targets return a no-op monitor handle.
#[cfg(not(target_os = "macos"))]
#[allow(dead_code)]
pub fn start_monitor(_app: &AppHandle) -> PowerMonitorHandle {
    PowerMonitorHandle {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_serializes_expected_protocol_fields() {
        let json = PowerSnapshot {
            locked: true,
            on_battery: false,
            low_power: true,
        }
        .to_json();
        assert_eq!(
            json,
            serde_json::json!({
                "type": "power",
                "locked": true,
                "on_battery": false,
                "low_power": true,
            })
        );
    }

    #[test]
    fn tracker_emits_initial_once_and_deduplicates_unchanged_updates() {
        let initial = PowerSnapshot {
            locked: false,
            on_battery: true,
            low_power: false,
        };
        let mut tracker = PowerStateTracker::new(initial);

        assert_eq!(tracker.take_initial(), Some(initial));
        assert_eq!(tracker.take_initial(), None);

        // Unchanged field updates produce no duplicate emission.
        assert_eq!(tracker.set_locked(false), None);
        assert_eq!(tracker.set_on_battery(true), None);
        assert_eq!(tracker.set_low_power(false), None);

        // Each real transition emits the updated full snapshot once.
        let locked = tracker.set_locked(true);
        assert_eq!(
            locked,
            Some(PowerSnapshot {
                locked: true,
                on_battery: true,
                low_power: false,
            })
        );
        assert_eq!(tracker.set_locked(true), None);

        let ac = tracker.set_on_battery(false);
        assert_eq!(
            ac,
            Some(PowerSnapshot {
                locked: true,
                on_battery: false,
                low_power: false,
            })
        );
        assert_eq!(tracker.set_on_battery(false), None);

        let lpm = tracker.set_low_power(true);
        assert_eq!(
            lpm,
            Some(PowerSnapshot {
                locked: true,
                on_battery: false,
                low_power: true,
            })
        );
        assert_eq!(tracker.set_low_power(true), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_native_readers_return_without_panicking() {
        let snapshot = macos::read_snapshot();
        // Verify JSON conversion produces the exact expected shape.
        let json = snapshot.to_json();
        assert_eq!(json["type"], "power");
        assert!(json["locked"].is_boolean());
        assert!(json["on_battery"].is_boolean());
        assert!(json["low_power"].is_boolean());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_monitor_emits_initial_snapshot_and_stops_cleanly() {
        use std::sync::mpsc;

        let (tx, rx) = mpsc::channel();
        let monitor = macos::MacosMonitor::start(Arc::new(move |snapshot| {
            let _ = tx.send(snapshot);
        }));

        let initial = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("initial snapshot should arrive immediately");
        assert_eq!(initial.to_json()["type"], "power");

        // Explicit clean shutdown must return promptly without hanging.
        let mut monitor = monitor;
        let before_stop = Instant::now();
        monitor.stop();
        assert!(
            before_stop.elapsed() < Duration::from_secs(2),
            "CFRunLoop shutdown took too long: {:?}",
            before_stop.elapsed()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_monitor_immediate_drop_is_race_free() {
        // Repeatedly start and immediately stop/drop to verify no CFRunLoopStop startup race.
        for _ in 0..5 {
            let monitor = macos::MacosMonitor::start(Arc::new(|_| {}));
            drop(monitor);
        }
    }
}
