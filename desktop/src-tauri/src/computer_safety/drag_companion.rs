//! Platform-neutral state machine, docking math, and controller for the macOS Drag-to-Grant TCC Companion.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

mod helper_bundle;
mod pane_open;
pub use helper_bundle::{is_helper_bundle_str, resolve_helper_bundle_path};
use helper_bundle::{packaged_mac, probe_then_resolve, resolve_helper_bundle_result};
#[cfg(target_os = "macos")]
use pane_open::{PaneOpenOutcome, StepAdvanceOutcome, apply_step_transition, try_open_step_pane};
pub use pane_open::{StepTransition, TccStep, resolve_tcc_step, step_transition_action};

pub use super::commands::bundle_pill_label;
use super::commands::{
    apply_helper_probe_result, probe_daemon_helper_permissions, resolve_tcc_grants,
};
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
#[cfg(target_os = "macos")]
const TCC_CHECK_TICKS: u32 = 5;
const MARGIN: f64 = 8.0;

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
pub struct OpenCompanionArgs {
    #[serde(default, alias = "helperBundlePath")]
    pub helper_bundle_path: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane_open_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper_error: Option<String>,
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
    last_pane_error: Arc<Mutex<Option<String>>>,
}

impl Drop for DragCompanionController {
    fn drop(&mut self) {
        let _ = self.close(None);
    }
}

fn emit_tcc(app: &AppHandle, status: &TccCompanionStatus) {
    super::preview_emitter::invalidate_permission_cache();
    let _ = app.emit_to("main", EVENT_TCC_UPDATED, status);
}

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl DragCompanionController {
    pub fn status(&self) -> TccCompanionStatus {
        self.status_with_probe(&PlatformPermissionChecker, |_| None)
    }

    pub fn status_for_app(&self, app: &AppHandle) -> TccCompanionStatus {
        self.status_with_probe(&PlatformPermissionChecker, |_| {
            probe_daemon_helper_permissions(app)
        })
    }

    #[cfg(test)]
    pub fn status_with(&self, checker: &dyn PermissionChecker) -> TccCompanionStatus {
        let (open, path) = self.active_state();
        build_status(
            checker.is_granted(PermissionPane::Accessibility),
            checker.is_granted(PermissionPane::ScreenRecording),
            open,
            path,
        )
    }

    fn pane_error_for(&self, all_granted: bool) -> Option<String> {
        let mut slot = lock_unpoison(&self.last_pane_error);
        if all_granted {
            *slot = None;
            None
        } else {
            slot.clone()
        }
    }

    pub fn status_with_probe<F: FnOnce(&str) -> Option<(bool, bool)>>(
        &self,
        checker: &dyn PermissionChecker,
        probe: F,
    ) -> TccCompanionStatus {
        if packaged_mac() {
            let (resolved, (ax, sr)) =
                probe_then_resolve(probe, || resolve_helper_bundle_result(None));
            let (path, helper_error) = match resolved {
                Ok(p) => (Some(p), None),
                Err(err) => (None, Some(err.to_string())),
            };
            let open = self.active.lock().is_ok_and(|g| {
                g.as_ref()
                    .is_some_and(|e| !e.dismissed.load(Ordering::SeqCst) && e.path == path)
            });
            let pane_open_error = self.pane_error_for(ax && sr);
            return build_status_with_errors(ax, sr, open, path, pane_open_error, helper_error);
        }
        let (open, path) = self.active_state();
        let (ax, sr) = resolve_tcc_grants(path.as_deref(), checker, probe);
        let pane_open_error = self.pane_error_for(ax && sr);
        build_status_with_errors(ax, sr, open, path, pane_open_error, None)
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
        let resolve = || resolve_helper_bundle_result(path.as_deref());
        let probe = |_: &str| probe_daemon_helper_permissions(&app);
        let (resolved, (ax, sr)) = if packaged_mac() {
            probe_then_resolve(probe, resolve)
        } else {
            let resolved = resolve();
            let grants = resolve_tcc_grants(
                resolved.as_ref().ok().map(String::as_str),
                &PlatformPermissionChecker,
                probe,
            );
            (resolved, grants)
        };
        let bundle = match resolved {
            Ok(bundle) => bundle,
            Err(err) => {
                *lock_unpoison(&self.last_pane_error) = None;
                let message = err.to_string();
                let status =
                    build_status_with_errors(ax, sr, false, None, None, Some(message.clone()));
                emit_tcc(&app, &status);
                return Err(message);
            }
        };
        let helper_mode = is_helper_bundle_str(&bundle);
        let cur = build_status(ax, sr, false, Some(bundle.clone()));
        if let Some(prev) = self.active.lock().ok().and_then(|mut g| g.take()) {
            prev.cancel();
            prev.panel.close(&app);
        }
        if cur.all_granted {
            *lock_unpoison(&self.last_pane_error) = None;
            emit_tcc(&app, &cur);
            return Ok(cur);
        }
        let pane_opened =
            match try_open_step_pane(cur.step, |pane| open_pane_for_mode(pane, helper_mode)) {
                PaneOpenOutcome::Opened { pane_opened } => {
                    *lock_unpoison(&self.last_pane_error) = None;
                    Arc::new(AtomicBool::new(pane_opened))
                }
                PaneOpenOutcome::Failed { error, .. } => {
                    *lock_unpoison(&self.last_pane_error) = Some(error.clone());
                    let status = build_status_with_errors(
                        ax,
                        sr,
                        false,
                        Some(bundle),
                        Some(error.clone()),
                        None,
                    );
                    emit_tcc(&app, &status);
                    return Err(error);
                }
            };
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
        emit_tcc(&app, &status);
        spawn_tracker(
            self.active.clone(),
            self.last_pane_error.clone(),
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
        *lock_unpoison(&self.last_pane_error) = None;
        if let Some(a) = self.active.lock().ok().and_then(|mut g| g.take()) {
            a.cancel();
            #[cfg(target_os = "macos")]
            if let Some(h) = app {
                a.panel.close(h);
            }
        }
        let s = app.map_or_else(|| self.status(), |h| self.status_for_app(h));
        if let Some(h) = app {
            emit_tcc(h, &s);
        }
        s
    }
}

#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
fn spawn_tracker(
    slot: Arc<Mutex<Option<Active>>>,
    last_pane_error: Arc<Mutex<Option<String>>>,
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
        let emit = |open, perms, (ax, sr), pane_error: Option<String>| {
            let s = build_status_with_errors(ax, sr, open, Some(bundle.clone()), pane_error, None);
            emit_tcc(&app, &s);
            if perms {
                emit_perms();
            }
        };
        let finish = |perms, grants, pane_error: Option<String>| {
            panel.close(&app);
            let owns_slot = slot.lock().ok().is_some_and(|mut g| {
                g.as_ref()
                    .is_some_and(|e| Arc::ptr_eq(&e.sig, &sig))
                    .then(|| g.take())
                    .is_some()
            });
            if owns_slot {
                *lock_unpoison(&last_pane_error) = pane_error.clone();
                emit(false, perms, grants, pane_error);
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
                return finish(false, last_grants, None);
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
                return finish(false, last_grants, None);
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
                let Some(g) = apply_helper_probe_result(
                    &mut last_grants,
                    probe_daemon_helper_permissions(&app),
                ) else {
                    continue;
                };
                g
            } else {
                let c = PlatformPermissionChecker;
                let g = (
                    c.is_granted(PermissionPane::Accessibility),
                    c.is_granted(PermissionPane::ScreenRecording),
                );
                last_grants = g;
                g
            };
            match apply_step_transition(step, grants, |pane| open_pane_for_mode(pane, helper_mode))
            {
                StepAdvanceOutcome::NoChange => {}
                StepAdvanceOutcome::Advanced {
                    next_step,
                    pane_opened: next_pane_opened,
                } => {
                    step = next_step;
                    missing = 0;
                    pane_opened.store(next_pane_opened, Ordering::SeqCst);
                    *lock_unpoison(&last_pane_error) = None;
                    panel.update_step(&app, next_step);
                    emit(true, !helper_mode, last_grants, None);
                }
                StepAdvanceOutcome::PaneOpenFailed {
                    pane_opened: next_pane_opened,
                    grants: preserved_grants,
                    error,
                    ..
                } => {
                    pane_opened.store(next_pane_opened, Ordering::SeqCst);
                    last_grants = preserved_grants;
                    dismissed.store(true, Ordering::SeqCst);
                    return finish(!helper_mode, last_grants, Some(error));
                }
                StepAdvanceOutcome::AutoDismiss {
                    grants: final_grants,
                } => {
                    last_grants = final_grants;
                    dismissed.store(true, Ordering::SeqCst);
                    return finish(!helper_mode, last_grants, None);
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

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn build_status(
    ax: bool,
    sr: bool,
    open: bool,
    path: Option<String>,
) -> TccCompanionStatus {
    build_status_with_errors(ax, sr, open, path, None, None)
}

pub(super) fn build_status_with_errors(
    ax: bool,
    sr: bool,
    open: bool,
    path: Option<String>,
    pane_open_error: Option<String>,
    helper_error: Option<String>,
) -> TccCompanionStatus {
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
        pane_open_error: (!all).then_some(pane_open_error).flatten(),
        helper_error,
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
