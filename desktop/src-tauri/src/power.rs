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
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "macos")]
use std::sync::{Arc, Condvar, Mutex, PoisonError};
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
static CORE_READY: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

/// Wakes any startup power sync waiting for `Core` to publish its loopback URL.
pub(crate) fn notify_core_ready() {
    #[cfg(target_os = "macos")]
    {
        *CORE_READY.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        CORE_READY.1.notify_all();
    }
}

#[cfg(target_os = "macos")]
fn wait_core_ready(
    sig: &(Mutex<u64>, Condvar),
    seen: u64,
    stopped: &AtomicBool,
    max: Duration,
    ready: impl Fn() -> bool,
) -> bool {
    let deadline = Instant::now() + max;
    let mut g = sig.0.lock().unwrap_or_else(PoisonError::into_inner);
    while !stopped.load(Ordering::Acquire) {
        if *g != seen || ready() {
            return true;
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return false;
        }
        g = sig
            .1
            .wait_timeout(g, rem)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    false
}

#[cfg(target_os = "macos")]
struct StartupSync(Arc<AtomicBool>, Option<JoinHandle<()>>);

#[cfg(target_os = "macos")]
impl StartupSync {
    fn spawn(app: AppHandle, latest: Arc<Mutex<PowerSnapshot>>) -> Self {
        let stopped = Arc::new(AtomicBool::new(false));
        let ws = Arc::clone(&stopped);
        let seen = *CORE_READY.0.lock().unwrap_or_else(PoisonError::into_inner);
        let thread = std::thread::Builder::new()
            .name("orbyn-power-initial-sync".into())
            .spawn(move || {
                if wait_core_ready(&CORE_READY, seen, &ws, Duration::from_secs(10), || {
                    crate::core_app_url(&app).is_some()
                }) {
                    crate::tell_core(
                        &app,
                        (*latest.lock().unwrap_or_else(PoisonError::into_inner)).to_json(),
                    );
                }
            })
            .ok();
        Self(stopped, thread)
    }

    fn stop(mut self) {
        self.0.store(true, Ordering::Release);
        drop(CORE_READY.0.lock().unwrap_or_else(PoisonError::into_inner));
        CORE_READY.1.notify_all();
        if let Some(h) = self.1.take() {
            let _ = h.join();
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

    #[cfg(target_os = "macos")]
    #[test]
    fn startup_sync_wakes_on_condvar_and_stops_cleanly() {
        let sig = Arc::new((Mutex::new(0u64), Condvar::new()));
        let stop = Arc::new(AtomicBool::new(false));
        for notify in [true, false] {
            let (s, st, seen) = (Arc::clone(&sig), Arc::clone(&stop), *sig.0.lock().unwrap());
            let h = std::thread::spawn(move || {
                wait_core_ready(&s, seen, &st, Duration::from_secs(10), || false)
            });
            let t0 = Instant::now();
            if notify {
                *sig.0.lock().unwrap() += 1;
            } else {
                stop.store(true, Ordering::Release);
                drop(sig.0.lock().unwrap());
            }
            sig.1.notify_all();
            assert_eq!(h.join().unwrap(), notify);
            assert!(t0.elapsed() < Duration::from_secs(2));
        }
    }
}
