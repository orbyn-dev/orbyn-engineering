//! Shows running work and keeps the machine awake for it. The service decides; this
//! only applies what it says.

use crate::core_process::Activity;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

pub const TRAY: &str = "main";

/// Text for the tray's tooltip. Windows has no badge count, so running, waiting and unread threads show here.
pub fn summary(activity: Activity) -> String {
    let mut parts = Vec::new();
    if activity.running > 0 {
        parts.push(format!("{} running", activity.running));
    }
    if activity.waiting > 0 {
        parts.push(if activity.waiting == 1 {
            "1 needs you".to_owned()
        } else {
            format!("{} need you", activity.waiting)
        });
    }
    if activity.unread > 0 {
        parts.push(format!("{} finished unseen", activity.unread));
    }
    if parts.is_empty() {
        "Orbyn — idle".to_owned()
    } else {
        parts.join(" · ")
    }
}

/// What the Dock badge counts: unread threads and runs waiting on a person.
// Windows has no badge count, so only macOS wires this to a window; the test checks it on every OS.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn badge(activity: Activity) -> Option<i64> {
    let count = i64::from(activity.waiting) + i64::from(activity.unread);
    (count > 0).then_some(count)
}

pub fn apply(app: &AppHandle, activity: Activity) {
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_tooltip(Some(summary(activity)));
        #[cfg(target_os = "macos")]
        let _ = tray.set_title((activity.running > 0).then(|| activity.running.to_string()));
    }
    // Windows has no badge count; its tray tooltip carries this instead.
    #[cfg(target_os = "macos")]
    if let Some(window) = crate::main_window(app) {
        let _ = window.set_badge_count(badge(activity));
    }
    app.state::<KeepAwake>().set(activity.keep_awake);
    crate::menu::set_quit_confirmation(app, activity.quit_confirmation);
}

/// Resets the tray, Dock indicators, and sleep assertion to idle (e.g. when the service stops or restarts).
pub fn reset_idle(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_tooltip(Some("Orbyn — idle"));
        #[cfg(target_os = "macos")]
        let _ = tray.set_title(None::<&str>);
    }
    #[cfg(target_os = "macos")]
    if let Some(window) = crate::main_window(app) {
        let _ = window.set_badge_count(None);
    }
    reset_keep_awake(&app.state::<KeepAwake>());
}

fn reset_keep_awake(keep_awake: &KeepAwake) {
    keep_awake.set(false);
}

/// Holds off idle sleep while set. The display may still sleep, and a closed lid
/// still sleeps: this asks, it does not overrule the person.
#[derive(Default)]
pub struct KeepAwake(Mutex<Option<Hold>>);

impl KeepAwake {
    pub fn set(&self, on: bool) {
        hold_for(&mut self.0.lock().expect("keep awake"), on, Hold::start);
    }
}

/// Takes the assertion when a run begins and drops it when the runs end. A failed start leaves
/// nothing held, so the next `on` tries again. `start` is the platform backend; the tests pass a
/// counting one, so the lifecycle is checked on every OS.
fn hold_for<H>(hold: &mut Option<H>, on: bool, start: impl FnOnce() -> Option<H>) {
    match (on, hold.is_some()) {
        (true, false) => *hold = start(),
        (false, true) => *hold = None,
        _ => {}
    }
}

/// `caffeinate` ends by itself if this process dies, through `-w`.
#[cfg(target_os = "macos")]
struct Hold(std::process::Child);

#[cfg(target_os = "macos")]
impl Hold {
    fn start() -> Option<Self> {
        let mut command = std::process::Command::new("/usr/bin/caffeinate");
        crate::child_env::for_tool(&mut command);
        command
            .args(["-i", "-w", &std::process::id().to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()
            .map(Self)
    }
}

#[cfg(target_os = "macos")]
impl Drop for Hold {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The request belongs to the thread that made it, so one thread holds it.
#[cfg(windows)]
struct Hold {
    /// Never read: held so it outlives the thread, whose `recv` returns once this sender is dropped
    /// with the hold, and that is what clears the execution state.
    _sender: std::sync::mpsc::Sender<()>,
}

#[cfg(windows)]
impl Hold {
    fn start() -> Option<Self> {
        use windows_sys::Win32::System::Power::{
            ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        };
        let (sender, receiver) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            // SAFETY: takes only flags and touches no memory of ours.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
            let _ = receiver.recv();
            // SAFETY: as above.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        });
        Some(Self { _sender: sender })
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
struct Hold;

#[cfg(not(any(target_os = "macos", windows)))]
impl Hold {
    fn start() -> Option<Self> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn activity(running: u32, waiting: u32) -> Activity {
        Activity {
            running,
            waiting,
            unread: 0,
            keep_awake: running > 0,
            quit_confirmation: Default::default(),
        }
    }

    #[test]
    fn the_badge_counts_unread_threads_and_what_waits_on_a_person() {
        assert_eq!(badge(activity(0, 0)), None);
        assert_eq!(badge(activity(3, 0)), None);
        assert_eq!(badge(activity(3, 2)), Some(2));
        let unread = Activity {
            unread: 4,
            ..activity(0, 1)
        };
        assert_eq!(badge(unread), Some(5));
        assert_eq!(summary(unread), "1 needs you · 4 finished unseen");
    }

    #[test]
    fn only_direct_quit_keeps_the_menu_key() {
        use crate::core_process::QuitConfirmation;
        let line = |mode: &str| -> Activity {
            serde_json::from_value(serde_json::json!({
                "running": 0, "waiting": 0, "keep_awake": false, "quit_confirmation": mode
            }))
            .unwrap()
        };
        assert_eq!(
            line("direct").quit_confirmation.accelerator(),
            Some("Cmd+Q")
        );
        assert_eq!(line("hold").quit_confirmation.accelerator(), None);
        assert_eq!(line("double_press").quit_confirmation.accelerator(), None);
        assert_eq!(line("later").quit_confirmation, QuitConfirmation::Unknown);
        let old: Activity = serde_json::from_value(
            serde_json::json!({ "running": 1, "waiting": 0, "keep_awake": true }),
        )
        .unwrap();
        assert_eq!(old.quit_confirmation.accelerator(), Some("Cmd+Q"));
        assert_eq!(old.unread, 0);
    }

    #[test]
    fn the_sleep_assertion_is_taken_for_a_run_and_released_when_it_ends() {
        use std::cell::Cell;
        /// Counts live assertions: `start` adds one, a drop removes it.
        struct Assertion<'a>(&'a Cell<u32>);
        impl Drop for Assertion<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() - 1);
            }
        }
        let live = Cell::new(0);
        let starts = Cell::new(0);
        let start = || {
            starts.set(starts.get() + 1);
            live.set(live.get() + 1);
            Some(Assertion(&live))
        };
        let mut hold = None;

        hold_for(&mut hold, true, start);
        assert_eq!((live.get(), starts.get()), (1, 1));
        // Every tick repeats the state: a second `on` takes no second assertion.
        hold_for(&mut hold, true, start);
        assert_eq!((live.get(), starts.get()), (1, 1));
        hold_for(&mut hold, false, start);
        assert_eq!(live.get(), 0);
        // An `off` with nothing held is a no-op, and the next run takes a fresh one.
        hold_for(&mut hold, false, start);
        assert_eq!((live.get(), starts.get()), (0, 1));
        hold_for(&mut hold, true, start);
        assert_eq!((live.get(), starts.get()), (1, 2));
        // The app exiting while a run is live drops the holder and so the assertion.
        drop(hold);
        assert_eq!(live.get(), 0);
    }

    #[test]
    fn a_failed_assertion_holds_nothing_and_the_next_run_asks_again() {
        let mut hold: Option<u8> = None;
        hold_for(&mut hold, true, || None);
        assert!(hold.is_none());
        hold_for(&mut hold, false, || Some(1));
        assert!(hold.is_none());
        hold_for(&mut hold, true, || Some(2));
        assert_eq!(hold, Some(2));
    }

    #[test]
    fn the_tooltip_says_what_is_going_on() {
        assert_eq!(summary(activity(0, 0)), "Orbyn — idle");
        assert_eq!(summary(activity(2, 0)), "2 running");
        assert_eq!(summary(activity(2, 1)), "2 running · 1 needs you");
        assert_eq!(summary(activity(2, 3)), "2 running · 3 need you");
        assert_eq!(
            summary(Activity {
                unread: 1,
                ..activity(2, 1)
            }),
            "2 running · 1 needs you · 1 finished unseen"
        );
    }

    #[test]
    fn reset_keep_awake_clears_active_sleep_assertion() {
        let keep_awake = KeepAwake::default();
        keep_awake.set(true);
        reset_keep_awake(&keep_awake);
        assert!(keep_awake.0.lock().expect("keep awake").is_none());
    }
}
