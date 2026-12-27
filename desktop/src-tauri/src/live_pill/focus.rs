//! Explicit keyboard-accessible focus/activation helpers for `live-pill`.
//!
//! Default `live_pill_show` stays non-activating. Explicit keyboard focus activates via
//! `focus_for_keyboard` or `LivePillShowOptions { focus: Some(true), .. }` and returns cleanly on
//! Escape (`LivePillAction::ReleaseFocus`), dismiss, approval decision, hide, or blur without
//! hijacking focus from external apps when no prior native target handle was captured.

use tauri::{AppHandle, Manager, WebviewWindow};

use super::{
    FocusRelease, LIVE_PILL_WINDOW, LivePill, LivePillStateSnapshot, ShowFocusAction, UNAVAILABLE,
    emit_state, resolve_restore_target, show_window_no_activate,
};

fn activate_window_for_keyboard(window: &WebviewWindow) -> Option<isize> {
    let _ = window.set_focusable(true);
    #[cfg(windows)]
    let previous = super::windows::native::activate_for_keyboard(window);
    #[cfg(not(windows))]
    let previous = {
        let _ = window.show();
        None
    };
    let _ = window.set_focus();
    previous
}

fn restore_window_non_activating(window: Option<&WebviewWindow>, restore_target: Option<isize>) {
    let Some(window) = window else {
        return;
    };
    let _ = window.set_focusable(false);
    #[cfg(windows)]
    super::windows::native::restore_non_activating(window, restore_target);
    #[cfg(not(windows))]
    let _ = restore_target;
}

/// Explicitly activates keyboard focus on `live-pill` without changing default non-activating show.
pub fn focus_for_keyboard(app: &AppHandle) -> Result<LivePillStateSnapshot, &'static str> {
    let window = app
        .get_webview_window(LIVE_PILL_WINDOW)
        .ok_or(UNAVAILABLE)?;
    let previous = activate_window_for_keyboard(&window);
    let pill = app.state::<LivePill>();
    let prev_non_activating = pill
        .snapshot
        .lock()
        .map_err(|_| UNAVAILABLE)?
        .non_activating;
    if let Ok(mut focus) = pill.keyboard_focus.lock() {
        focus.enter(previous, prev_non_activating);
    }
    let snapshot = {
        let mut guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        guard.visible = true;
        guard.keyboard_focused = true;
        guard.non_activating = false;
        guard.clone()
    };
    emit_state(app, &snapshot);
    Ok(snapshot)
}

/// Returns `live-pill` to non-activating mode when it was keyboard-focused, restoring any captured
/// prior window handle only when `restore_previous` is true. Strictly a no-op when not focused.
pub fn release_keyboard_focus(
    app: &AppHandle,
    restore_previous: bool,
) -> Result<LivePillStateSnapshot, &'static str> {
    let pill = app.state::<LivePill>();
    let (was_focused, previous_target, prev_non_activating) =
        pill.keyboard_focus.lock().map_err(|_| UNAVAILABLE)?.leave();
    if !was_focused {
        let guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        return Ok(guard.clone());
    }
    let target = resolve_restore_target(was_focused, restore_previous, previous_target);
    restore_window_non_activating(app.get_webview_window(LIVE_PILL_WINDOW).as_ref(), target);
    let snapshot = {
        let mut guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        guard.keyboard_focused = false;
        guard.non_activating = prev_non_activating;
        guard.clone()
    };
    emit_state(app, &snapshot);
    Ok(snapshot)
}

/// Restores non-activating mode when the user clicks or Alt-Tabs away from a keyboard-focused pill.
pub fn on_window_blur(app: &AppHandle) {
    let focused = app
        .try_state::<LivePill>()
        .and_then(|pill| pill.keyboard_focus.lock().ok().map(|g| g.is_focused()))
        .unwrap_or(false);
    if focused {
        let _ = release_keyboard_focus(app, false);
    }
}

pub(super) fn finish_show_focus(
    app: &AppHandle,
    window: &WebviewWindow,
    focus_action: ShowFocusAction,
    mut snapshot: LivePillStateSnapshot,
) -> Result<LivePillStateSnapshot, &'static str> {
    match focus_action {
        ShowFocusAction::ActivateKeyboardFocus => return focus_for_keyboard(app),
        ShowFocusAction::RestoreNonActivating => {
            let _ = release_keyboard_focus(app, true);
            if let Ok(guard) = app.state::<LivePill>().snapshot.lock() {
                snapshot = guard.clone();
            }
        }
        ShowFocusAction::KeepKeyboardFocus => {
            let _ = window.show();
        }
        ShowFocusAction::KeepNonActivating => {
            if let Some(installed) =
                show_window_no_activate(app, window, snapshot.anti_self_click_installed)
                && installed != snapshot.anti_self_click_installed
            {
                if let Ok(mut guard) = app.state::<LivePill>().snapshot.lock() {
                    guard.anti_self_click_installed = installed;
                    snapshot = guard.clone();
                } else {
                    snapshot.anti_self_click_installed = installed;
                }
            }
        }
    }
    emit_state(app, &snapshot);
    Ok(snapshot)
}

pub(super) fn dispatch_action_release(app: &AppHandle, release: FocusRelease) {
    let restore = match release {
        FocusRelease::Keep => return,
        FocusRelease::ReleaseWithoutRestore => false,
        FocusRelease::ReleaseAndRestorePrevious => true,
    };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = release_keyboard_focus(&handle, restore);
    });
}
