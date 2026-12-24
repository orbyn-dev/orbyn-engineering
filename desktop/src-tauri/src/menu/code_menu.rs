//! Dynamic Code/Chat menu item state: tracks items that are active only in Chat
//! (including `View > Command Palette`) vs items active only in Code mode.

use std::sync::Mutex;
use tauri::menu::MenuItem;
use tauri::{AppHandle, Manager, WebviewWindow};

/// Chat-only menu items disabled when Code mode is active (matching `surface.ts`).
pub const CHAT_ONLY_MENU_IDS: &[&str] =
    &["new-thread", "toggle-sidebar", "toggle-focus", "palette"];

/// Code-only menu items enabled only when Code mode is active.
pub const CODE_ONLY_MENU_IDS: &[&str] = &[
    "ide-open-folder",
    "ide-save",
    "ide-save-all",
    "ide-close-tab",
    "ide-reveal",
    "ide-find",
    "ide-replace",
    "ide-toggle-explorer",
    "ide-toggle-terminal",
    "ide-toggle-chat",
    "ide-split-editor",
    "ide-go-to-file",
    "ide-go-to-line",
];

pub fn is_chat_only(id: &str) -> bool {
    CHAT_ONLY_MENU_IDS.contains(&id)
}

pub fn is_code_only(id: &str) -> bool {
    CODE_ONLY_MENU_IDS.contains(&id)
}

/// Whether a menu item starts enabled at app launch (before Code mode activates).
pub fn initial_enabled(id: &str) -> bool {
    !is_code_only(id)
}

/// Pure policy: whether `id` should be enabled given `code_active`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn enabled_for_mode(id: &str, code_active: bool) -> bool {
    if is_chat_only(id) {
        !code_active
    } else if is_code_only(id) {
        code_active
    } else {
        true
    }
}

#[derive(Default)]
struct State {
    active: bool,
    chat_only: Vec<MenuItem<tauri::Wry>>,
    code_only: Vec<MenuItem<tauri::Wry>>,
}

/// Managed handles to dynamic menu items toggled when entering or leaving Code mode.
#[derive(Default)]
pub struct CodeMenuItems(Mutex<State>);

pub fn register(app: &AppHandle, id: &str, item: &MenuItem<tauri::Wry>) {
    let chat = is_chat_only(id);
    let code = is_code_only(id);
    if !chat && !code {
        return;
    }
    let Some(slot) = app.try_state::<CodeMenuItems>() else {
        return;
    };
    let enabled = {
        let mut state = slot.0.lock().expect("code menu items");
        let enabled = if chat { !state.active } else { state.active };
        if chat {
            state.chat_only.push(item.clone());
        } else {
            state.code_only.push(item.clone());
        }
        enabled
    };
    let _ = item.set_enabled(enabled);
}

pub fn apply_code_menu_state(app: &AppHandle, active: bool) {
    let Some(slot) = app.try_state::<CodeMenuItems>() else {
        return;
    };
    let (chat_only, code_only) = {
        let mut state = slot.0.lock().expect("code menu items");
        state.active = active;
        (state.chat_only.clone(), state.code_only.clone())
    };
    for item in chat_only {
        let _ = item.set_enabled(!active);
    }
    for item in code_only {
        let _ = item.set_enabled(active);
    }
}

/// Syncs native menu item enablement when the renderer enters or leaves Code mode.
#[tauri::command]
pub fn set_code_menu_state(
    app: AppHandle,
    window: WebviewWindow,
    active: bool,
) -> Result<(), &'static str> {
    crate::presence::require_caller(&window).map_err(|_| "forbidden")?;
    apply_code_menu_state(&app, active);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_and_code_sets_are_disjoint_and_cover_palette() {
        assert!(is_chat_only("palette"));
        assert!(is_chat_only("new-thread"));
        assert!(is_chat_only("toggle-sidebar"));
        assert!(is_chat_only("toggle-focus"));
        for id in CODE_ONLY_MENU_IDS {
            assert!(!is_chat_only(id), "{id} must not be in both sets");
            assert!(!initial_enabled(id), "{id} should start disabled");
            assert!(!enabled_for_mode(id, false));
            assert!(enabled_for_mode(id, true));
        }
        for id in CHAT_ONLY_MENU_IDS {
            assert!(!is_code_only(id), "{id} must not be in both sets");
            assert!(initial_enabled(id), "{id} should start enabled");
            assert!(enabled_for_mode(id, false));
            assert!(!enabled_for_mode(id, true));
        }
        assert!(enabled_for_mode("settings", false));
        assert!(enabled_for_mode("settings", true));
        assert!(enabled_for_mode("reload", false));
        assert!(enabled_for_mode("reload", true));
    }
}
