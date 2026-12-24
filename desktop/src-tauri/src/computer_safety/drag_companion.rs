//! Platform-neutral state machine, docking math, and controller for the macOS Drag-to-Grant TCC Companion.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

pub use super::commands::bundle_pill_label;
use super::commands::{probe_daemon_helper_permissions, resolve_tcc_grants};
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
pub const SETTINGS_CLOSED_DISMISS_TICKS: u32 = 5;
pub const SETTINGS_MISSING_DISMISS_TICKS: u32 = 15;
const HELPER_INFO_PLIST_REL_PATH: &str = "Contents/Info.plist";
const HELPER_BINARY_REL_PATH: &str = "Contents/MacOS/orbyn-computer-use";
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

/// Observed state of macOS System Settings (`com.apple.systempreferences`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPresence {
    Visible,
    HiddenOrOtherSpace,
    RunningWithoutWindow,
    NotRunning,
}

/// Tracks System Settings presence across poll ticks.
/// Returns `(seen_system_settings, consecutive_missing_ticks, should_dismiss)`.
pub const fn update_settings_presence(
    pane_opened: bool,
    seen: bool,
    missing_ticks: u32,
    presence: SettingsPresence,
) -> (bool, u32, bool) {
    if !pane_opened {
        return (false, 0, false);
    }
    let limit = match presence {
        SettingsPresence::Visible => return (true, 0, false),
        SettingsPresence::HiddenOrOtherSpace => return (seen, 0, false),
        SettingsPresence::NotRunning => SETTINGS_CLOSED_DISMISS_TICKS,
        SettingsPresence::RunningWithoutWindow => SETTINGS_MISSING_DISMISS_TICKS,
    };
    if !seen {
        return (false, 0, false);
    }
    let next = missing_ticks.saturating_add(1);
    (true, next, next >= limit)
}

fn is_regular_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
}

fn is_intact_app_bundle(p: &Path, require_helper_bin: bool) -> bool {
    p.is_absolute()
        && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"))
        && !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
        && is_regular_file(&p.join(HELPER_INFO_PLIST_REL_PATH))
        && (!require_helper_bin || is_regular_file(&p.join(HELPER_BINARY_REL_PATH)))
}

pub fn is_helper_bundle_str(raw: &str) -> bool {
    Path::new(raw.trim())
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(HELPER_APP_NAME))
}

fn same_bundle_path(a: &Path, b: &Path) -> bool {
    a == b
        || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}

fn helper_bundle_candidates(home: Option<&Path>, exe: Option<&Path>) -> Vec<(PathBuf, bool)> {
    let mut cands = Vec::new();
    if let Some(h) = home.filter(|h| h.is_absolute()) {
        for dir in [
            "Library/Application Support/Orbyn Engineering/Computer Use",
            "Library/Application Support/Orbyn",
        ] {
            cands.push((h.join(dir).join(HELPER_APP_NAME), true));
        }
    }
    if let Some(exe) = exe.filter(|e| e.is_absolute()) {
        if let Some(c) = exe.parent().and_then(Path::parent) {
            cands.push((c.join("Helpers").join(HELPER_APP_NAME), true));
            cands.push((c.join("Resources/helpers").join(HELPER_APP_NAME), true));
        }
        if let Some(a) = exe
            .ancestors()
            .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")))
        {
            cands.push((a.to_path_buf(), false));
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
    let mut trusted: Vec<(PathBuf, bool)> = env_app
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| (PathBuf::from(s), true))
        .into_iter()
        .collect();
    trusted.extend(helper_bundle_candidates(home, exe));
    let intact = |p: &Path, h: bool| {
        (!h || is_helper_bundle_str(&p.to_string_lossy())) && is_intact_app_bundle(p, h)
    };
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        let any_helper = trusted.iter().any(|(c, h)| *h && intact(c, true));
        return trusted
            .iter()
            .any(|(c, h)| {
                (*h || !any_helper) && intact(c, *h) && intact(&p, *h) && same_bundle_path(&p, c)
            })
            .then(|| p.to_string_lossy().into_owned());
    }
    trusted
        .into_iter()
        .find(|(p, h)| intact(p, *h))
        .map(|(p, _)| p.to_string_lossy().into_owned())
}

pub fn resolve_helper_bundle_path(explicit: Option<&str>) -> Option<String> {
    let env_app = std::env::var("ORBYN_COMPUTER_HELPER_APP").ok();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let exe = std::env::current_exe().ok();
    let res = resolve_helper_bundle_path_from(
        explicit,
        env_app.as_deref(),
        home.as_deref(),
        exe.as_deref(),
    );
    if explicit.is_some_and(|s| !s.trim().is_empty()) {
        res
    } else {
        res.or_else(platform::default_bundle_path)
    }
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

    pub fn status_for_app(&self, app: &AppHandle) -> TccCompanionStatus {
        self.status_with_probe(&PlatformPermissionChecker, |_| {
            probe_daemon_helper_permissions(app)
        })
    }

    pub fn status_with(&self, checker: &dyn PermissionChecker) -> TccCompanionStatus {
        let (open, path) = self.active_state();
        build_status(
            checker.is_granted(PermissionPane::Accessibility),
            checker.is_granted(PermissionPane::ScreenRecording),
            open,
            path,
        )
    }

    pub fn status_with_probe<F: FnOnce(&str) -> Option<(bool, bool)>>(
        &self,
        checker: &dyn PermissionChecker,
        probe: F,
    ) -> TccCompanionStatus {
        let (open, path) = self.active_state();
        let (ax, sr) = resolve_tcc_grants(path.as_deref(), checker, probe);
        build_status(ax, sr, open, path)
    }

    fn active_state(&self) -> (bool, Option<String>) {
        let (open, path) = self
            .active
            .lock()
            .ok()
            .map_or((false, None), |g| match g.as_ref() {
                Some(e) if !e.dismissed.load(Ordering::SeqCst) => (true, e.path.clone()),
                _ => (false, None),
            });
        (open, path.or_else(|| resolve_helper_bundle_path(None)))
    }

    #[cfg(not(target_os = "macos"))]
    pub fn open(&self, app: AppHandle, path: Option<String>) -> Result<TccCompanionStatus, String> {
        if path.as_deref().is_some_and(|s| !s.trim().is_empty())
            && resolve_helper_bundle_path(path.as_deref()).is_none()
        {
            return Err("Untrusted helper bundle path".to_owned());
        }
        Ok(self.status_for_app(&app))
    }

    #[cfg(target_os = "macos")]
    pub fn open(&self, app: AppHandle, path: Option<String>) -> Result<TccCompanionStatus, String> {
        let bundle = resolve_helper_bundle_path(path.as_deref())
            .ok_or("Missing or untrusted Orbyn Computer Use.app path")?;
        let helper_mode = is_helper_bundle_str(&bundle);
        let (ax, sr) = resolve_tcc_grants(Some(&bundle), &PlatformPermissionChecker, |_| {
            probe_daemon_helper_permissions(&app)
        });
        let cur = build_status(ax, sr, false, Some(bundle.clone()));
        if let Some(prev) = self.active.lock().ok().and_then(|mut g| g.take()) {
            prev.cancel();
            prev.panel.close(&app);
        }
        if cur.all_granted {
            let _ = app.emit_to("main", EVENT_TCC_UPDATED, &cur);
            return Ok(cur);
        }
        let pane_opened = Arc::new(AtomicBool::new(cur.step.pane().is_none()));
        if let Some(pane) = cur.step.pane() {
            let opened = pane_opened.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = open_pane_for_mode(pane, helper_mode);
                opened.store(true, Ordering::SeqCst);
            });
        }
        let sig = Arc::new((Mutex::new(false), Condvar::new()));
        let dismissed = Arc::new(AtomicBool::new(false));
        let panel =
            platform::MacCompanionHandle::open(&app, bundle.clone(), cur.step, dismissed.clone())?;
        if let Ok(mut g) = self.active.lock() {
            *g = Some(Active {
                sig: sig.clone(),
                dismissed: dismissed.clone(),
                path: Some(bundle.clone()),
                panel: panel.clone(),
            });
        }
        let status = build_status(ax, sr, true, Some(bundle.clone()));
        let _ = app.emit_to("main", EVENT_TCC_UPDATED, &status);
        spawn_tracker(
            self.active.clone(),
            app,
            sig,
            dismissed,
            pane_opened,
            panel,
            cur.step,
            bundle,
            (ax, sr),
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
        let s = app.map_or_else(|| self.status(), |h| self.status_for_app(h));
        if let Some(h) = app {
            let _ = h.emit_to("main", EVENT_TCC_UPDATED, &s);
        }
        s
    }
}

#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
fn spawn_tracker(
    slot: Arc<Mutex<Option<Active>>>,
    app: AppHandle,
    sig: Arc<(Mutex<bool>, Condvar)>,
    dismissed: Arc<AtomicBool>,
    pane_opened: Arc<AtomicBool>,
    panel: Arc<platform::MacCompanionHandle>,
    mut step: TccStep,
    bundle: String,
    mut last_grants: (bool, bool),
) {
    use tauri::Manager;
    let helper_mode = is_helper_bundle_str(&bundle);
    std::thread::spawn(move || {
        let emit_perms = || {
            if !helper_mode && let Some(cs) = app.try_state::<super::ComputerSafety>() {
                let _ = app.emit_to(
                    "main",
                    EVENT_PERMISSIONS_UPDATED,
                    &cs.permissions().status(),
                );
            }
        };
        let emit = |open, perms, (ax, sr)| {
            let s = build_status(ax, sr, open, Some(bundle.clone()));
            let _ = app.emit_to("main", EVENT_TCC_UPDATED, &s);
            if perms {
                emit_perms();
            }
        };
        let finish = |perms, grants| {
            panel.close(&app);
            let owns_slot = slot.lock().ok().is_some_and(|mut g| {
                g.as_ref()
                    .is_some_and(|e| Arc::ptr_eq(&e.sig, &sig))
                    .then(|| g.take())
                    .is_some()
            });
            if owns_slot {
                emit(false, perms, grants);
            } else if perms {
                emit_perms();
            }
        };
        let (mut last_cg, mut tick, mut seen, mut missing) = (None::<Rect2D>, 0u32, false, 0u32);
        while !*sig
            .1
            .wait_timeout_while(lock_unpoison(&sig.0), DOCK_POLL_INTERVAL, |c| !*c)
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0
        {
            if dismissed.load(Ordering::SeqCst) {
                return finish(false, last_grants);
            }
            let rect = platform::find_system_settings_window_rect();
            let ready = pane_opened.load(Ordering::SeqCst);
            let presence = if rect.is_some() {
                SettingsPresence::Visible
            } else if ready && seen {
                platform::missing_settings_presence()
            } else {
                SettingsPresence::NotRunning
            };
            let should_dismiss;
            (seen, missing, should_dismiss) =
                update_settings_presence(ready, seen, missing, presence);
            if should_dismiss {
                dismissed.store(true, Ordering::SeqCst);
                return finish(false, last_grants);
            }
            if let Some(cg) = rect {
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
            let grants = if helper_mode {
                let Some(g) = probe_daemon_helper_permissions(&app) else {
                    continue;
                };
                g
            } else {
                let c = PlatformPermissionChecker;
                (
                    c.is_granted(PermissionPane::Accessibility),
                    c.is_granted(PermissionPane::ScreenRecording),
                )
            };
            last_grants = grants;
            let next = resolve_tcc_step(grants.0, grants.1);
            match step_transition_action(step, next) {
                StepTransition::None => {}
                StepTransition::AdvanceTo(pane) => {
                    step = next;
                    missing = 0;
                    let _ = open_pane_for_mode(pane, helper_mode);
                    panel.update_step(&app, next);
                    emit(true, !helper_mode, last_grants);
                }
                StepTransition::AutoDismiss => {
                    dismissed.store(true, Ordering::SeqCst);
                    return finish(!helper_mode, last_grants);
                }
            }
        }
    });
}

#[cfg(target_os = "macos")]
fn open_pane_for_mode(pane: PermissionPane, helper_mode: bool) -> Result<(), String> {
    if helper_mode {
        platform::open_settings_url_only(pane)
    } else {
        PermissionsGuide::open_pane(pane)
    }
}

fn build_status(ax: bool, sr: bool, open: bool, path: Option<String>) -> TccCompanionStatus {
    let step = resolve_tcc_step(ax, sr);
    let all = matches!(step, TccStep::Complete);
    TccCompanionStatus {
        supported: platform::SUPPORTED,
        open: platform::SUPPORTED && open && !all,
        accessibility: ax,
        screen_recording: sr,
        all_granted: all,
        step,
        step_index: u8::from(!matches!(step, TccStep::Accessibility)) + 1,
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
#[path = "drag_companion_tests.rs"]
mod extra_tests;
