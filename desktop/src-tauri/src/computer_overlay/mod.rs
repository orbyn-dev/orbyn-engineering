//! Transparent click-through desktop drawing overlay (`DesktopDrawingOverlay`).
//!
//! Renders Computer Use marks, arrows, landmarks, and pre-click ripples in both
//! `GuideOnly` and `Controlled` modes without ever stealing focus or capturing clicks.

pub mod state;
pub mod types;
pub mod window;

use std::sync::Mutex;
use tauri::{AppHandle, Manager, State, WebviewWindow};

use self::state::{OverlayAction, OverlayModel};
pub use self::types::{
    DesktopOverlayCommand, OverlayCommandEvent, OverlayMode, OverlayStateSnapshot,
};

const FORBIDDEN: &str = "forbidden";
const UNAVAILABLE: &str = "unavailable";

/// Managed Tauri state for the transparent desktop drawing overlay.
#[derive(Default)]
pub struct DesktopDrawingOverlay {
    model: Mutex<OverlayModel>,
}

impl DesktopDrawingOverlay {
    /// Applies an overlay command, updates the click-through window, and emits `"computer:overlay_command"`.
    pub fn dispatch(
        &self,
        app: &AppHandle,
        command: DesktopOverlayCommand,
    ) -> Result<OverlayStateSnapshot, &'static str> {
        let (action, snapshot) = {
            let mut model = self.model.lock().map_err(|_| UNAVAILABLE)?;
            model.apply(command.clone())?
        };
        match action {
            OverlayAction::ShowAndEmit => {
                window::show_and_emit(
                    app,
                    OverlayCommandEvent {
                        mode: snapshot.mode,
                        command,
                    },
                );
            }
            OverlayAction::HideAndEmit => {
                window::hide_and_emit_clear(app, snapshot.mode);
            }
        }
        Ok(snapshot)
    }

    /// Immediately clears all annotations and hides the overlay window.
    pub fn clear(&self, app: &AppHandle) -> Result<OverlayStateSnapshot, &'static str> {
        let snapshot = {
            let mut model = self.model.lock().map_err(|_| UNAVAILABLE)?;
            model.clear()
        };
        window::hide_and_emit_clear(app, snapshot.mode);
        Ok(snapshot)
    }

    /// Updates the overlay operating mode (`guide_only` or `controlled`) and emits `"computer:overlay_mode"`.
    pub fn set_mode(
        &self,
        app: &AppHandle,
        mode: OverlayMode,
    ) -> Result<OverlayStateSnapshot, &'static str> {
        let snapshot = {
            let mut model = self.model.lock().map_err(|_| UNAVAILABLE)?;
            model.set_mode(mode)
        };
        window::emit_mode(app, mode);
        Ok(snapshot)
    }

    /// Returns the current overlay state snapshot.
    pub fn state(&self) -> Result<OverlayStateSnapshot, &'static str> {
        let model = self.model.lock().map_err(|_| UNAVAILABLE)?;
        Ok(model.snapshot())
    }
}

/// Immediately clears and hides the overlay window from another Rust subsystem (e.g. panic-stop).
pub fn clear_and_hide(app: &AppHandle) {
    if let Some(overlay) = app.try_state::<DesktopDrawingOverlay>() {
        let _ = overlay.clear(app);
    } else {
        window::hide_and_emit_clear(app, OverlayMode::GuideOnly);
    }
}

/// Destroys the overlay window cleanly on application exit.
pub fn shutdown(app: &AppHandle) {
    clear_and_hide(app);
    window::destroy(app);
}

fn require_caller(window: &WebviewWindow) -> Result<(), &'static str> {
    crate::presence::require_caller(window).map_err(|_| FORBIDDEN)
}

fn require_state_caller(window: &WebviewWindow) -> Result<(), &'static str> {
    if crate::presence::require_caller(window).is_ok() {
        return Ok(());
    }
    if window.label() == window::OVERLAY_WINDOW
        && window
            .url()
            .is_ok_and(|url| crate::desktop_origin::is_application(&url))
    {
        return Ok(());
    }
    Err(FORBIDDEN)
}

#[tauri::command]
pub fn computer_overlay_dispatch(
    app: AppHandle,
    window: WebviewWindow,
    overlay: State<'_, DesktopDrawingOverlay>,
    command: DesktopOverlayCommand,
) -> Result<OverlayStateSnapshot, &'static str> {
    require_caller(&window)?;
    overlay.dispatch(&app, command)
}

#[tauri::command]
pub fn computer_overlay_clear(
    app: AppHandle,
    window: WebviewWindow,
    overlay: State<'_, DesktopDrawingOverlay>,
) -> Result<OverlayStateSnapshot, &'static str> {
    require_caller(&window)?;
    overlay.clear(&app)
}

#[tauri::command]
pub fn computer_overlay_set_mode(
    app: AppHandle,
    window: WebviewWindow,
    overlay: State<'_, DesktopDrawingOverlay>,
    mode: OverlayMode,
) -> Result<OverlayStateSnapshot, &'static str> {
    require_caller(&window)?;
    overlay.set_mode(&app, mode)
}

#[tauri::command]
pub fn computer_overlay_state(
    window: WebviewWindow,
    overlay: State<'_, DesktopDrawingOverlay>,
) -> Result<OverlayStateSnapshot, &'static str> {
    require_state_caller(&window)?;
    overlay.state()
}
