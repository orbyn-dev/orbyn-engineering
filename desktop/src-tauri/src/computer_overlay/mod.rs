//! Transparent click-through desktop drawing overlay (`DesktopDrawingOverlay`).
//!
//! Renders Computer Use marks, arrows, landmarks, and pre-click ripples in both
//! `GuideOnly` and `Controlled` modes without ever stealing focus or capturing clicks.

#[cfg(target_os = "macos")]
pub mod macos;
pub mod state;
pub mod types;
pub mod window;

use serde_json::{Value, json};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State, WebviewWindow};

use self::state::{OverlayAction, OverlayModel};
pub use self::types::{
    DesktopOverlayCommand, OverlayCommandEvent, OverlayDisplayBounds, OverlayMode,
    OverlayStateSnapshot,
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
        self.dispatch_on_display(app, command, None)
    }

    /// Applies an overlay command targeting a specific display (or auto-matching the display
    /// containing the command's coordinates when `display` is `None`).
    pub fn dispatch_on_display(
        &self,
        app: &AppHandle,
        command: DesktopOverlayCommand,
        display: Option<OverlayDisplayBounds>,
    ) -> Result<OverlayStateSnapshot, &'static str> {
        let (resolved_display, resolved_scale) = if matches!(command, DesktopOverlayCommand::Clear)
        {
            (None, 1.0)
        } else {
            let (bounds, scale) =
                window::resolve_target_monitor_with_scale_for_app(app, &command, display);
            (Some(bounds), scale)
        };
        let (action, snapshot) = {
            let mut model = self.model.lock().map_err(|_| UNAVAILABLE)?;
            model.apply_on_display_scaled(command.clone(), resolved_display, resolved_scale)?
        };
        match action {
            OverlayAction::ShowAndEmit { switched_monitor } => {
                window::show_and_emit(
                    app,
                    OverlayCommandEvent {
                        mode: snapshot.mode,
                        command,
                        display: resolved_display,
                    },
                    switched_monitor,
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

/// The answer line for one overlay request: the state after it, or the shell's refusal.
pub fn answer_line(request_id: &str, result: Result<OverlayStateSnapshot, &'static str>) -> Value {
    match result {
        Ok(snapshot) => {
            json!({ "type": "computer_overlay_answer", "request_id": request_id, "ok": true, "snapshot": snapshot })
        }
        Err(error) => {
            json!({ "type": "computer_overlay_answer", "request_id": request_id, "ok": false, "error": error })
        }
    }
}

/// Applies one service overlay command and acknowledges it to the service.
pub fn answer_dispatch(app: &AppHandle, request_id: String, command: DesktopOverlayCommand) {
    let result = match app.try_state::<DesktopDrawingOverlay>() {
        Some(overlay) => overlay.dispatch(app, command),
        None => Err(UNAVAILABLE),
    };
    crate::tell_core(app, answer_line(&request_id, result))
}

/// Applies one service overlay mode change and acknowledges it to the service.
pub fn answer_set_mode(app: &AppHandle, request_id: String, mode: OverlayMode) {
    let result = match app.try_state::<DesktopDrawingOverlay>() {
        Some(overlay) => overlay.set_mode(app, mode),
        None => Err(UNAVAILABLE),
    };
    crate::tell_core(app, answer_line(&request_id, result))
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

#[cfg(test)]
mod tests {
    #[test]
    fn overlay_requests_are_read_exactly_as_the_service_writes_them() {
        use crate::core_process::ServiceMessage;
        let dispatch =
            r#"{"type":"computer_overlay_dispatch","request_id":"r1","command":{"kind":"clear"}}"#;
        let mode = r#"{"type":"computer_overlay_set_mode","request_id":"r2","mode":"controlled"}"#;
        for line in [dispatch, mode] {
            serde_json::from_str::<ServiceMessage>(line).expect("an overlay request");
        }
    }
}
