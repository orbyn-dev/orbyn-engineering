//! Platform-neutral state machine, docking math, and controller for the macOS Drag-to-Grant TCC Companion.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[cfg(target_os = "macos")]
use super::permissions_guide::{EVENT_PERMISSIONS_UPDATED, PermissionsGuide};
use super::permissions_guide::{PermissionChecker, PermissionPane, PlatformPermissionChecker};

pub const EVENT_TCC_UPDATED: &str = "computer:tcc_updated";
pub const DOCK_POLL_INTERVAL: Duration = Duration::from_millis(100);
pub const COMPANION_WIDTH: f64 = 520.0;
pub const COMPANION_HEIGHT: f64 = 84.0;
pub const COMPANION_GAP_Y: f64 = 12.0;
pub const HELPER_APP_NAME: &str = "Orbyn Computer Use.app";
pub const DOCK_CLEARANCE_MARGIN: f64 = 16.0;
pub const SETTINGS_MISSING_DISMISS_TICKS: u32 = 15;
#[cfg(target_os = "macos")]
const TCC_CHECK_TICKS: u32 = 5;
const MARGIN: f64 = 8.0;

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
pub struct OpenCompanionArgs {
    #[serde(default, alias = "helperBundlePath")]
    pub helper_bundle_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TccStep {
    Accessibility,
    ScreenRecording,
    Complete,
}

impl TccStep {
    pub const fn pane(self) -> Option<PermissionPane> {
        match self {
            Self::Accessibility => Some(PermissionPane::Accessibility),
            Self::ScreenRecording => Some(PermissionPane::ScreenRecording),
            Self::Complete => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepTransition {
    None,
    AdvanceTo(PermissionPane),
    AutoDismiss,
}

pub const fn resolve_tcc_step(ax: bool, sr: bool) -> TccStep {
    match (ax, sr) {
        (false, _) => TccStep::Accessibility,
        (true, false) => TccStep::ScreenRecording,
        (true, true) => TccStep::Complete,
    }
}

pub const fn step_transition_action(prev: TccStep, next: TccStep) -> StepTransition {
    match (prev, next) {
        (_, TccStep::Complete) => StepTransition::AutoDismiss,
        (p, TccStep::ScreenRecording) if !matches!(p, TccStep::ScreenRecording) => {
            StepTransition::AdvanceTo(PermissionPane::ScreenRecording)
        }
        (p, TccStep::Accessibility) if !matches!(p, TccStep::Accessibility) => {
            StepTransition::AdvanceTo(PermissionPane::Accessibility)
        }
        _ => StepTransition::None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TccCompanionStatus {
    pub supported: bool,
    pub open: bool,
    pub accessibility: bool,
    pub screen_recording: bool,
    pub all_granted: bool,
    pub step: TccStep,
    pub step_index: u8,
    pub total_steps: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper_bundle_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect2D {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect2D {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

fn clamp_frame(rx: f64, ry: f64, v: Rect2D) -> Rect2D {
    let (mx, my) = (v.x + MARGIN, v.y + DOCK_CLEARANCE_MARGIN);
    let x = rx
        .clamp(mx, (v.x + v.width - COMPANION_WIDTH - MARGIN).max(mx))
        .round();
    let y = ry
        .clamp(my, (v.y + v.height - COMPANION_HEIGHT - MARGIN).max(my))
        .round();
    Rect2D::new(x, y, COMPANION_WIDTH, COMPANION_HEIGHT)
}

/// Converts Quartz top-left System Settings bounds into an AppKit bottom-left frame docked below it.
pub fn dock_below_system_settings(cg: Rect2D, primary_h: f64, vis: Rect2D) -> Rect2D {
    clamp_frame(
        cg.x + (cg.width - COMPANION_WIDTH) * 0.5,
        primary_h - (cg.y + cg.height) - COMPANION_GAP_Y - COMPANION_HEIGHT,
        vis,
    )
}

pub fn fallback_centered_frame(vis: Rect2D) -> Rect2D {
    clamp_frame(
        vis.x + (vis.width - COMPANION_WIDTH) * 0.5,
        vis.y + vis.height * 0.14,
        vis,
    )
}

pub fn is_system_settings_owner(owner: &str) -> bool {
    let t = owner.trim();
    t.eq_ignore_ascii_case("System Settings") || t.eq_ignore_ascii_case("System Preferences")
}

/// Tracks System Settings presence across poll ticks.
/// Returns `(seen_system_settings, consecutive_missing_ticks, should_dismiss)`.
pub const fn update_settings_presence(
    seen: bool,
    missing_ticks: u32,
    settings_visible: bool,
) -> (bool, u32, bool) {
    if settings_visible {
        return (true, 0, false);
    }
    if !seen {
        return (false, 0, false);
    }
    let next_missing = missing_ticks.saturating_add(1);
    (
        true,
        next_missing,
        next_missing >= SETTINGS_MISSING_DISMISS_TICKS,
    )
}

fn valid_app_bundle(raw: &str) -> Option<String> {
    let p = PathBuf::from(raw.trim());
    (p.is_absolute() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")) && p.exists())
        .then(|| p.to_string_lossy().into_owned())
}

fn helper_bundle_candidates(home: Option<&Path>, exe: Option<&Path>) -> Vec<PathBuf> {
    let mut cands = Vec::new();
    if let Some(h) = home {
        cands.push(
            h.join("Library/Application Support/Orbyn Engineering/Computer Use")
                .join(HELPER_APP_NAME),
        );
        cands.push(
            h.join("Library/Application Support/Orbyn")
                .join(HELPER_APP_NAME),
        );
    }
    if let Some(exe) = exe {
        if let Some(c) = exe.parent().and_then(|p| p.parent()) {
            cands.push(c.join("Helpers").join(HELPER_APP_NAME));
            cands.push(c.join("Resources/helpers").join(HELPER_APP_NAME));
        }
        if let Some(a) = exe
            .ancestors()
            .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")))
        {
            cands.push(a.to_path_buf());
        }
    }
    cands
}

fn resolve_helper_bundle_path_from(
    explicit: Option<&str>,
    env_app: Option<&str>,
    home: Option<&Path>,
    exe: Option<&Path>,
) -> Option<String> {
    if let Some(v) = explicit.and_then(valid_app_bundle) {
        return Some(v);
    }
    if let Some(v) = env_app.and_then(valid_app_bundle) {
        return Some(v);
    }
    helper_bundle_candidates(home, exe)
        .into_iter()
        .find(|p| p.exists())
        .map(|p| p.to_string_lossy().into_owned())
}

pub fn resolve_helper_bundle_path(explicit: Option<&str>) -> Option<String> {
    let env_app = std::env::var("ORBYN_COMPUTER_HELPER_APP").ok();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let exe = std::env::current_exe().ok();
    resolve_helper_bundle_path_from(
        explicit,
        env_app.as_deref(),
        home.as_deref(),
        exe.as_deref(),
    )
    .or_else(platform::default_bundle_path)
}

struct Active {
    sig: Arc<(Mutex<bool>, Condvar)>,
    dismissed: Arc<AtomicBool>,
    path: Option<String>,
    #[cfg(target_os = "macos")]
    panel: Arc<platform::MacCompanionHandle>,
}

impl Active {
    fn cancel(&self) {
        self.dismissed.store(true, Ordering::SeqCst);
        *lock_unpoison(&self.sig.0) = true;
        self.sig.1.notify_all();
    }
}

#[derive(Default)]
pub struct DragCompanionController {
    active: Arc<Mutex<Option<Active>>>,
}

impl Drop for DragCompanionController {
    fn drop(&mut self) {
        let _ = self.close(None);
    }
}

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl DragCompanionController {
    pub fn status(&self) -> TccCompanionStatus {
        self.status_with(&PlatformPermissionChecker)
    }

    pub fn status_with(&self, checker: &dyn PermissionChecker) -> TccCompanionStatus {
        let (open, path) = self
            .active
            .lock()
            .ok()
            .map_or((false, None), |g| match g.as_ref() {
                Some(e) if !e.dismissed.load(Ordering::SeqCst) => (true, e.path.clone()),
                _ => (false, None),
            });
        snapshot(
            checker,
            open,
            path.or_else(|| resolve_helper_bundle_path(None)),
        )
    }

    #[cfg(not(target_os = "macos"))]
    pub fn open(&self, _: AppHandle, _: Option<String>) -> Result<TccCompanionStatus, String> {
        Ok(self.status())
    }

    #[cfg(target_os = "macos")]
    pub fn open(&self, app: AppHandle, path: Option<String>) -> Result<TccCompanionStatus, String> {
        let cur = self.status();
        if cur.all_granted {
            let _ = self.close(Some(&app));
            let _ = app.emit_to("main", EVENT_TCC_UPDATED, &cur);
            return Ok(cur);
        }
        if let Some(prev) = self.active.lock().ok().and_then(|mut g| g.take()) {
            prev.cancel();
            prev.panel.close(&app);
        }
        let bundle = resolve_helper_bundle_path(path.as_deref())
            .ok_or("Missing Orbyn Computer Use.app path")?;
        if let Some(pane) = cur.step.pane() {
            tauri::async_runtime::spawn_blocking(move || {
                let _ = PermissionsGuide::open_pane(pane);
            });
        }
        let sig = Arc::new((Mutex::new(false), Condvar::new()));
        let dismissed = Arc::new(AtomicBool::new(false));
        let panel =
            platform::MacCompanionHandle::open(&app, bundle.clone(), cur.step, dismissed.clone())?;
        if let Ok(mut g) = self.active.lock() {
            let active = Active {
                sig: sig.clone(),
                dismissed: dismissed.clone(),
                path: Some(bundle.clone()),
                panel: panel.clone(),
            };
            *g = Some(active);
        }
        let status = self.status();
        let _ = app.emit_to("main", EVENT_TCC_UPDATED, &status);
        spawn_tracker(
            self.active.clone(),
            app,
            sig,
            dismissed,
            panel,
            cur.step,
            bundle,
        );
        Ok(status)
    }

    pub fn close(&self, app: Option<&AppHandle>) -> TccCompanionStatus {
        if let Some(a) = self.active.lock().ok().and_then(|mut g| g.take()) {
            a.cancel();
            #[cfg(target_os = "macos")]
            if let Some(h) = app {
                a.panel.close(h);
            }
        }
        let s = self.status();
        if let Some(h) = app {
            let _ = h.emit_to("main", EVENT_TCC_UPDATED, &s);
        }
        s
    }
}

#[cfg(target_os = "macos")]
fn spawn_tracker(
    slot: Arc<Mutex<Option<Active>>>,
    app: AppHandle,
    sig: Arc<(Mutex<bool>, Condvar)>,
    dismissed: Arc<AtomicBool>,
    panel: Arc<platform::MacCompanionHandle>,
    mut step: TccStep,
    bundle: String,
) {
    use tauri::Manager;
    std::thread::spawn(move || {
        let emit = |open, perms| {
            let s = snapshot(&PlatformPermissionChecker, open, Some(bundle.clone()));
            let _ = app.emit_to("main", EVENT_TCC_UPDATED, &s);
            if perms && let Some(cs) = app.try_state::<super::ComputerSafety>() {
                let _ = app.emit_to(
                    "main",
                    EVENT_PERMISSIONS_UPDATED,
                    &cs.permissions().status(),
                );
            }
        };
        let finish = |perms| {
            panel.close(&app);
            if let Ok(mut g) = slot.lock()
                && g.as_ref().is_some_and(|e| Arc::ptr_eq(&e.sig, &sig))
            {
                g.take();
            }
            emit(false, perms);
        };
        let (mut last_cg, mut tick, mut seen_settings, mut missing_ticks): (
            Option<Rect2D>,
            u32,
            bool,
            u32,
        ) = (None, 0, false, 0);
        while !*sig
            .1
            .wait_timeout_while(lock_unpoison(&sig.0), DOCK_POLL_INTERVAL, |c| !*c)
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0
        {
            if dismissed.load(Ordering::SeqCst) {
                return finish(false);
            }
            let settings_rect = platform::find_system_settings_window_rect();
            let (next_seen, next_missing, should_dismiss) =
                update_settings_presence(seen_settings, missing_ticks, settings_rect.is_some());
            seen_settings = next_seen;
            missing_ticks = next_missing;
            if should_dismiss {
                dismissed.store(true, Ordering::SeqCst);
                return finish(false);
            }
            if let Some(cg) = settings_rect {
                let changed = last_cg.is_none_or(|p| {
                    (p.x - cg.x).abs() > 0.5
                        || (p.y - cg.y).abs() > 0.5
                        || (p.width - cg.width).abs() > 0.5
                        || (p.height - cg.height).abs() > 0.5
                });
                if changed || tick.is_multiple_of(TCC_CHECK_TICKS) {
                    last_cg = Some(cg);
                    panel.dock_below(&app, cg);
                }
            }
            tick = tick.wrapping_add(1);
            if !tick.is_multiple_of(TCC_CHECK_TICKS) {
                continue;
            }
            let c = PlatformPermissionChecker;
            let next = resolve_tcc_step(
                c.is_granted(PermissionPane::Accessibility),
                c.is_granted(PermissionPane::ScreenRecording),
            );
            match step_transition_action(step, next) {
                StepTransition::None => {}
                StepTransition::AdvanceTo(pane) => {
                    step = next;
                    let _ = PermissionsGuide::open_pane(pane);
                    panel.update_step(&app, next);
                    emit(true, true);
                }
                StepTransition::AutoDismiss => {
                    dismissed.store(true, Ordering::SeqCst);
                    return finish(true);
                }
            }
        }
    });
}

fn snapshot(c: &dyn PermissionChecker, open: bool, path: Option<String>) -> TccCompanionStatus {
    let ax = c.is_granted(PermissionPane::Accessibility);
    let sr = c.is_granted(PermissionPane::ScreenRecording);
    let step = resolve_tcc_step(ax, sr);
    let all = matches!(step, TccStep::Complete);
    TccCompanionStatus {
        supported: platform::SUPPORTED,
        open: platform::SUPPORTED && open && !all,
        accessibility: ax,
        screen_recording: sr,
        all_granted: all,
        step,
        step_index: if matches!(step, TccStep::Accessibility) {
            1
        } else {
            2
        },
        total_steps: 2,
        helper_bundle_path: path,
    }
}

#[cfg(target_os = "macos")]
use super::drag_companion_macos as platform;
#[cfg(not(target_os = "macos"))]
mod platform {
    pub const SUPPORTED: bool = false;
    pub fn default_bundle_path() -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Stub(bool, bool);
    impl PermissionChecker for Stub {
        fn is_granted(&self, p: PermissionPane) -> bool {
            match p {
                PermissionPane::Accessibility => self.0,
                PermissionPane::ScreenRecording => self.1,
                _ => false,
            }
        }
        fn open_pane(&self, _: PermissionPane) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn docking_math_step_progression_and_controller_stubs() {
        let vis = Rect2D::new(0.0, 48.0, 1440.0, 827.0);
        let d = dock_below_system_settings(Rect2D::new(300.0, 100.0, 720.0, 500.0), 900.0, vis);
        assert_eq!((d.x, d.y), (400.0, 204.0));
        let ev = Rect2D::new(0.0, 50.0, 1280.0, 725.0);
        let c = dock_below_system_settings(Rect2D::new(980.0, 260.0, 600.0, 540.0), 800.0, ev);
        assert_eq!(
            (c.x, c.y, fallback_centered_frame(ev).x),
            (752.0, 50.0 + DOCK_CLEARANCE_MARGIN, 380.0)
        );
        assert_eq!(resolve_tcc_step(false, false), TccStep::Accessibility);
        assert_eq!(resolve_tcc_step(true, false), TccStep::ScreenRecording);
        assert_eq!(resolve_tcc_step(true, true), TccStep::Complete);
        let a = step_transition_action(TccStep::Accessibility, TccStep::ScreenRecording);
        assert_eq!(
            a,
            StepTransition::AdvanceTo(PermissionPane::ScreenRecording)
        );
        let b = step_transition_action(TccStep::ScreenRecording, TccStep::Complete);
        assert_eq!(b, StepTransition::AutoDismiss);
        assert!(is_system_settings_owner("System Settings") && !is_system_settings_owner("Finder"));
        let ctrl = DragCompanionController::default();
        let s1 = ctrl.status_with(&Stub(false, false));
        assert_eq!(
            (s1.supported, s1.open, s1.step_index),
            (cfg!(target_os = "macos"), false, 1)
        );
        assert_eq!(
            ctrl.status_with(&Stub(true, false)).step,
            TccStep::ScreenRecording
        );
        assert!(ctrl.status_with(&Stub(true, true)).all_granted && !ctrl.close(None).open);
        assert_ne!(
            resolve_helper_bundle_path(Some("rel/Evil.app")).as_deref(),
            Some("rel/Evil.app")
        );
        assert_ne!(
            resolve_helper_bundle_path(Some("/etc/passwd")).as_deref(),
            Some("/etc/passwd")
        );
    }

    #[test]
    fn tall_system_settings_clamps_above_dock_and_centers_horizontally() {
        let vis = Rect2D::new(0.0, 84.0, 1728.0, 995.0);
        let cg = Rect2D::new(504.0, 39.0, 720.0, 1072.0);
        let frame = dock_below_system_settings(cg, 1117.0, vis);
        assert_eq!(frame.x, 604.0);
        assert_eq!(frame.y, vis.y + DOCK_CLEARANCE_MARGIN);
        assert!(frame.y >= vis.y + MARGIN);
        assert!(frame.y + frame.height <= vis.y + vis.height - MARGIN);
    }

    #[test]
    fn settings_presence_auto_dismiss_rules() {
        // Before Settings ever appears, never dismiss prematurely.
        let (mut seen, mut missing) = (false, 0);
        for _ in 0..30 {
            let dismiss;
            (seen, missing, dismiss) = update_settings_presence(seen, missing, false);
            assert_eq!((seen, missing, dismiss), (false, 0, false));
        }

        // Observing Settings marks it seen and resets missing count.
        let dismiss;
        (seen, missing, dismiss) = update_settings_presence(seen, missing, true);
        assert_eq!((seen, missing, dismiss), (true, 0, false));

        // Brief transient miss (<15 ticks) stays open and resets once visible again.
        for expected in 1..SETTINGS_MISSING_DISMISS_TICKS {
            let dismiss;
            (seen, missing, dismiss) = update_settings_presence(seen, missing, false);
            assert_eq!((seen, missing, dismiss), (true, expected, false));
        }
        let dismiss;
        (seen, missing, dismiss) = update_settings_presence(seen, missing, true);
        assert_eq!((seen, missing, dismiss), (true, 0, false));

        // Sustained disappearance for 15 consecutive ticks after being seen triggers auto-dismiss.
        for expected in 1..SETTINGS_MISSING_DISMISS_TICKS {
            let dismiss;
            (seen, missing, dismiss) = update_settings_presence(seen, missing, false);
            assert_eq!((seen, missing, dismiss), (true, expected, false));
        }
        let dismiss;
        (seen, missing, dismiss) = update_settings_presence(seen, missing, false);
        assert_eq!(
            (seen, missing, dismiss),
            (true, SETTINGS_MISSING_DISMISS_TICKS, true)
        );
    }

    #[test]
    fn helper_bundle_path_prefers_orbyn_engineering_computer_use_over_legacy() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let home =
            std::env::temp_dir().join(format!("orbyn-helper-lookup-{}-{uniq}", std::process::id()));
        let staged = home
            .join("Library/Application Support/Orbyn Engineering/Computer Use")
            .join(HELPER_APP_NAME);
        let legacy = home
            .join("Library/Application Support/Orbyn")
            .join(HELPER_APP_NAME);
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::create_dir_all(&legacy).unwrap();

        let preferred = resolve_helper_bundle_path_from(None, None, Some(&home), None);
        assert_eq!(
            preferred.as_deref(),
            Some(staged.to_string_lossy().as_ref())
        );

        std::fs::remove_dir_all(&staged).unwrap();
        let fallback = resolve_helper_bundle_path_from(None, None, Some(&home), None);
        assert_eq!(fallback.as_deref(), Some(legacy.to_string_lossy().as_ref()));

        let _ = std::fs::remove_dir_all(&home);
    }
}
