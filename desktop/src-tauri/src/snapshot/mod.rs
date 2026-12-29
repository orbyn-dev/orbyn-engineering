//! Snap Shot's desktop shell: settings, the pending in-memory captures, one global shortcut and the six commands.

// The collector is pure and tested on every OS. Only the macOS reader wires it to a platform, so
// non-macOS builds keep the allow instead of reporting every item as unused.
#[cfg_attr(not(test), allow(dead_code))]
mod accessible;
#[cfg(target_os = "macos")]
mod ax;
mod commands;
mod exclusion;
mod flow;
#[cfg(target_os = "macos")]
mod macos;
mod overlay;
mod pending;
mod selection;
pub(crate) mod settings;
mod setup;
pub(crate) mod shortcut;
mod state;
#[cfg(not(target_os = "macos"))]
mod stub;
#[cfg(windows)]
mod windows;
// Shared plain code used by the Windows capturer; compiled and tested on every OS.
#[cfg_attr(not(windows), allow(dead_code))]
mod windows_png;

#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(target_os = "macos"))]
use stub as platform;

// `generate_handler!` resolves each command through these generated macros, so they must be
// reachable at this module's path as well as inside `commands`.
#[allow(unused_imports)]
pub use commands::{
    __cmd__snapshot_capture, __cmd__snapshot_configure, __cmd__snapshot_discard,
    __cmd__snapshot_setup, __cmd__snapshot_state, __cmd__snapshot_take,
    __tauri_command_name_snapshot_capture, __tauri_command_name_snapshot_configure,
    __tauri_command_name_snapshot_discard, __tauri_command_name_snapshot_setup,
    __tauri_command_name_snapshot_state, __tauri_command_name_snapshot_take, SetupAction,
    snapshot_capture, snapshot_configure, snapshot_discard, snapshot_setup, snapshot_state,
    snapshot_take,
};
pub use settings::Settings;
pub(crate) use settings::{Chord, ShortcutKind};
pub use state::SnapShotState;

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager};

use flow::{Events, Flow, Gate};
use pending::Pending;
use setup::{ScreenRecordingSetup, SetupPlatform};
use shortcut::Registration;
use state::PlatformFacts;

struct ReaperState {
    stop: bool,
    deadlines: VecDeque<Instant>,
    pending: Arc<Mutex<Pending>>,
    thread: Option<JoinHandle<()>>,
    #[cfg(test)]
    sweeps: Arc<(Mutex<u64>, Condvar)>,
}

fn schedule_reaper(sync: &Arc<(Mutex<ReaperState>, Condvar)>, at: Instant) {
    let (lock, cv) = &**sync;
    if let Ok(mut state) = lock.lock()
        && !state.stop
    {
        let pos = state
            .deadlines
            .iter()
            .position(|&existing| existing > at)
            .unwrap_or(state.deadlines.len());
        state.deadlines.insert(pos, at);
        while state.deadlines.len() > pending::MAX_PENDING {
            state.deadlines.pop_front();
        }
        if state.thread.is_none() {
            state.thread = Some(SnapShot::spawn_reaper(
                sync.clone(),
                state.pending.clone(),
                #[cfg(test)]
                state.sweeps.clone(),
            ));
        }
        cv.notify_one();
    }
}

pub struct SnapShot {
    settings: Mutex<Settings>,
    pub(crate) pending: Arc<Mutex<Pending>>,
    pub(crate) gate: Arc<Gate>,
    registration: Mutex<Registration>,
    /// Lightweight mirror of `(registered, message)` never held across OS global-shortcut calls,
    /// so main-thread `state()` reads stay deadlock-free and never fall back to `(false, None)`.
    registration_view: Mutex<(bool, Option<String>)>,
    screen_recording_setup: Mutex<ScreenRecordingSetup>,
    reaper_sync: Arc<(Mutex<ReaperState>, Condvar)>,
    #[cfg(test)]
    sweeps: Arc<(Mutex<u64>, Condvar)>,
}

impl Default for SnapShot {
    fn default() -> Self {
        let pending = Arc::new(Mutex::new(Pending::default()));
        #[cfg(test)]
        let sweeps = Arc::new((Mutex::new(0u64), Condvar::new()));
        Self {
            settings: Mutex::new(Settings::default()),
            pending: pending.clone(),
            gate: Arc::new(Gate::default()),
            registration: Mutex::new(Registration::default()),
            registration_view: Mutex::new((false, None)),
            screen_recording_setup: Mutex::new(ScreenRecordingSetup::default()),
            reaper_sync: Arc::new((
                Mutex::new(ReaperState {
                    stop: false,
                    deadlines: VecDeque::new(),
                    pending,
                    thread: None,
                    #[cfg(test)]
                    sweeps: sweeps.clone(),
                }),
                Condvar::new(),
            )),
            #[cfg(test)]
            sweeps,
        }
    }
}

impl SnapShot {
    fn spawn_reaper(
        sync_in_thread: Arc<(Mutex<ReaperState>, Condvar)>,
        watched: Arc<Mutex<Pending>>,
        #[cfg(test)] sweeps_in_thread: Arc<(Mutex<u64>, Condvar)>,
    ) -> JoinHandle<()> {
        thread::spawn(move || {
            let (lock, cv) = &*sync_in_thread;
            let mut state = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                if state.stop {
                    break;
                }
                let now = Instant::now();
                let mut due = false;
                while state.deadlines.front().is_some_and(|&at| at <= now) {
                    state.deadlines.pop_front();
                    due = true;
                }
                if due {
                    drop(state);
                    if let Ok(mut pending) = watched.lock() {
                        pending.sweep();
                    }
                    #[cfg(test)]
                    {
                        let (count, sweep_cv) = &*sweeps_in_thread;
                        if let Ok(mut guard) = count.lock() {
                            *guard += 1;
                            sweep_cv.notify_all();
                        }
                    }
                    state = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    continue;
                }
                state = if let Some(&next) = state.deadlines.front() {
                    let wait = next.saturating_duration_since(now);
                    cv.wait_timeout(state, wait)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0
                } else {
                    cv.wait(state)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                };
            }
        })
    }
}

impl Drop for SnapShot {
    fn drop(&mut self) {
        let (lock, cv) = &*self.reaper_sync;
        let mut state = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.stop = true;
        cv.notify_all();
        let reaper = state.thread.take();
        drop(state);
        if let Some(reaper) = reaper {
            let _ = reaper.join();
        }
    }
}

impl SnapShot {
    pub fn state(&self) -> SnapShotState {
        self.state_with(platform::facts())
    }

    fn state_with(&self, facts: PlatformFacts) -> SnapShotState {
        let settings = match self.settings.lock() {
            Ok(settings) => settings.clone(),
            Err(_) => Settings::default(),
        };
        let (registered, message) = self
            .registration_view
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        state::compute(&settings, registered, message, &facts)
    }

    pub(crate) fn allow_screen_recording(&self) -> Result<SnapShotState, &'static str> {
        let platform = platform::setup_platform();
        self.allow_screen_recording_with(&platform, platform::facts, Instant::now())
    }

    pub(crate) fn allow_screen_recording_with(
        &self,
        platform: &dyn SetupPlatform,
        facts: impl FnOnce() -> PlatformFacts,
        now: Instant,
    ) -> Result<SnapShotState, &'static str> {
        {
            let mut setup = self
                .screen_recording_setup
                .lock()
                .map_err(|_| "unavailable")?;
            setup.attempt(platform, now);
        }
        Ok(self.state_with(facts()))
    }

    pub fn enabled(&self) -> bool {
        self.settings
            .lock()
            .map(|settings| settings.snapshot_enabled)
            .unwrap_or(false)
    }

    pub fn configure(
        &self,
        app: &AppHandle,
        settings: Settings,
    ) -> Result<SnapShotState, &'static str> {
        settings.validate()?;
        match self.settings.lock() {
            Ok(mut stored) => *stored = settings,
            Err(_) => return Err("unavailable"),
        }
        crate::menu::sync_point_and_chat(app);
        self.apply_shortcut(app);
        if let Some(ql) = app.try_state::<crate::quick_launcher::QuickLauncher>() {
            ql.retry_if_unregistered(app);
        }
        if let Some(voice) = app.try_state::<crate::voice::DesktopVoiceState>() {
            voice.retry_if_unregistered(app);
        }
        let state = self.state();
        let _ = app.emit_to("main", "snapshot://state_changed", json!({}));
        Ok(state)
    }

    /// Re-attempts global shortcut registration once after another owner releases a chord.
    pub fn retry_if_unregistered(&self, app: &AppHandle) {
        if !self.enabled() {
            return;
        }
        let needs_retry = self
            .registration
            .lock()
            .map(|registration| !registration.registered && registration.message.is_some())
            .unwrap_or(false);
        if !needs_retry {
            return;
        }
        self.apply_shortcut(app);
        let _ = app.emit_to("main", "snapshot://state_changed", json!({}));
    }

    pub fn apply_shortcut(&self, app: &AppHandle) {
        let settings = match self.settings.lock() {
            Ok(settings) => settings.clone(),
            Err(_) => Settings::default(),
        };
        let supported = platform::facts().supported;
        if let Ok(mut registration) = self.registration.lock() {
            shortcut::apply(app, &settings, &mut registration, supported);
            let mut view = self
                .registration_view
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *view = (registration.registered, registration.message.clone());
        }
    }

    pub fn start_capture(&self, app: &AppHandle) -> Result<String, &'static str> {
        let settings = self.settings.lock().map_err(|_| "unavailable")?.clone();
        if !settings.snapshot_enabled {
            return Err("disabled");
        }
        if !platform::facts().supported {
            return Err("unsupported");
        }
        let own_bundle_id = app.config().identifier.clone();
        let events: Arc<dyn Events> = Arc::new(TauriEvents {
            app: app.clone(),
            reaper_sync: self.reaper_sync.clone(),
        });
        let flow = Flow::new(self.pending.clone(), self.gate.clone(), events);
        let (id, cancelled) = flow.begin().map_err(|_| "unavailable")?;
        if let Some(cancelled) = cancelled {
            let started = id.clone();
            let capturer = platform::capturer(
                app.clone(),
                &own_bundle_id,
                settings.snapshot_include_accessibility,
                settings.snapshot_excluded_apps.clone(),
            );
            let _ = std::thread::spawn(move || {
                flow.run(started, cancelled, capturer, settings, own_bundle_id)
            });
        }
        Ok(id)
    }
}

struct TauriEvents {
    app: AppHandle,
    reaper_sync: Arc<(Mutex<ReaperState>, Condvar)>,
}

impl Events for TauriEvents {
    fn emit(&self, name: &str, payload: Value) {
        if name == "snapshot://ready" {
            schedule_reaper(&self.reaper_sync, Instant::now() + pending::PENDING_TTL);
        }
        let _ = self.app.emit_to("main", name, payload);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::pending::{Capture, PENDING_TTL};
    use super::*;

    fn capture() -> Capture {
        Capture::new(
            b"png bytes".to_vec(),
            "Notes".to_owned(),
            "Weekly plan".to_owned(),
            "com.apple.Notes".to_owned(),
            "2026-11-22T10:00:00Z".to_owned(),
        )
    }

    /// The reaper thread is the only thing that ever drops a capture nobody takes, so it is what
    /// keeps the promise that captures live in memory only, at most five, each for five minutes.
    /// A reaper that stops sweeping has no other symptom: `take` and `insert` sweep on their own,
    /// so the page still sees an expired id as `not_found` while the captured pixels and the
    /// window's text stay in the process for as long as it runs.
    #[test]
    fn the_reaper_drops_the_expired_capture_and_keeps_the_fresh_one() {
        let snapshot = SnapShot::default();
        let start = Instant::now();
        // A hand-cranked clock, so one capture is expired without the test waiting the five real
        // minutes pending captures are kept for.
        let now = Arc::new(Mutex::new(start));
        let (expired, fresh, before) = {
            let clock = Arc::clone(&now);
            let mut pending = snapshot.pending.lock().expect("the pending lock is free");
            *pending =
                Pending::with_clock(Arc::new(move || *clock.lock().expect("the test clock")));
            let expired = pending.insert(capture());
            // The second capture is a minute younger, and only the first is old enough to expire
            // once the clock reaches the five-minute mark. Inserting sweeps too, so the two are
            // placed inside one sweep window rather than one already expired.
            *now.lock().expect("the test clock") = start + Duration::from_secs(60);
            let fresh = pending.insert(capture());
            *now.lock().expect("the test clock") = start + PENDING_TTL;
            assert_eq!(
                pending.len(),
                2,
                "both captures are pending before the sweep"
            );
            let before = *snapshot.sweeps.0.lock().expect("the sweep counter lock");
            (expired, fresh, before)
        };

        assert!(snapshot.reaper_sync.0.lock().unwrap().thread.is_none());
        // Wake the reaper immediately and wait for it to finish one sweep without touching
        // `pending` from the test thread.
        schedule_reaper(&snapshot.reaper_sync, Instant::now());
        assert!(snapshot.reaper_sync.0.lock().unwrap().thread.is_some());
        let (count, cv) = &*snapshot.sweeps;
        let guard = count.lock().expect("the sweep counter lock");
        let (_guard, wait_result) = cv
            .wait_timeout_while(guard, Duration::from_secs(5), |count| *count == before)
            .expect("the sweep condvar wait");
        drop(_guard);
        assert!(!wait_result.timed_out(), "the reaper swept in time");

        let mut pending = snapshot.pending.lock().expect("the pending lock is free");
        assert_eq!(
            pending.len(),
            1,
            "the reaper drops only the expired capture"
        );
        assert!(
            pending.take(&expired).is_none(),
            "the expired capture is gone"
        );
        assert!(pending.take(&fresh).is_some(), "the fresh capture is kept");
    }

    #[test]
    fn state_with_preserves_registered_state_while_registration_lock_is_contended() {
        let snapshot = SnapShot::default();
        {
            let mut settings = snapshot.settings.lock().unwrap();
            settings.snapshot_enabled = true;
            *snapshot.registration_view.lock().unwrap() = (true, None);
        }
        // Hold `self.registration` to simulate an active OS global-shortcut registration call.
        let _contended = snapshot.registration.lock().unwrap();
        let state = snapshot.state_with(PlatformFacts {
            supported: true,
            platform: "macos",
            message: None,
            permissions: state::Permissions {
                screen_recording: true,
                accessibility: true,
            },
        });
        assert!(
            state.shortcut_registered,
            "state_with must not drop to unregistered while registration lock is held"
        );
    }
}
