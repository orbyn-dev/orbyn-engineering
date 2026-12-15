//! The main product document owns all Code sessions. Other native windows are
//! previews and launchers. Closing main only hides it, so only exit is destructive.
use std::sync::Mutex;
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Default)]
pub struct Guard(Mutex<Gate>);

#[derive(Default)]
struct Gate {
    armed: bool,
    next: u32,
    pending: Option<u32>,
    approved: bool,
}

impl Gate {
    fn request(&mut self) -> Option<u32> {
        if !self.armed || std::mem::take(&mut self.approved) {
            return None;
        }
        if let Some(id) = self.pending {
            return Some(id);
        }
        self.next = self.next.wrapping_add(1).max(1);
        self.pending = Some(self.next);
        self.pending
    }

    fn resolve(&mut self, id: u32, approve: bool) -> bool {
        if self.pending != Some(id) {
            return false;
        }
        self.pending = None;
        self.approved = approve;
        true
    }

    fn reset(&mut self) {
        self.armed = false;
        self.pending = None;
        self.approved = false;
    }
}

pub fn page_load(window: WebviewWindow, payload: tauri::webview::PageLoadPayload<'_>) {
    if payload.event() == tauri::webview::PageLoadEvent::Started {
        window
            .state::<Guard>()
            .0
            .lock()
            .expect("quit guard")
            .reset();
    }
}

/// Only the native loop starts a request. A product document cannot invent one.
pub fn intercept(app: &AppHandle, api: tauri::ExitRequestApi) {
    let Some(window) = crate::main_window(app) else {
        return;
    };
    let id = app.state::<Guard>().0.lock().expect("quit guard").request();
    let Some(id) = id else { return };
    api.prevent_exit();
    // Only a native-generated integer crosses this boundary, never paths or text.
    let script =
        format!("window.dispatchEvent(new CustomEvent('orbyn:code-quit',{{detail:{id}}}))");
    if window.eval(&script).is_err() {
        crate::reveal(app);
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Arm,
    Show,
    Cancel,
    Confirm,
}

#[tauri::command]
pub fn code_quit_guard(
    app: AppHandle,
    window: WebviewWindow,
    action: Action,
    request: u32,
) -> Result<(), &'static str> {
    crate::presence::require_caller(&window).map_err(|_| "forbidden")?;
    let state = app.state::<Guard>();
    let mut guard = state.0.lock().expect("quit guard");
    match action {
        Action::Arm => guard.armed = true,
        Action::Show if guard.pending == Some(request) => {
            drop(guard);
            crate::reveal(&app);
        }
        Action::Cancel if guard.resolve(request, false) => {}
        Action::Confirm if guard.resolve(request, true) => {
            drop(guard);
            app.exit(0);
        }
        _ => return Err("stale quit request"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_is_unarmed_and_repeated_quit_has_one_pending_request() {
        let mut gate = Gate::default();
        assert_eq!(gate.request(), None);
        assert!(!gate.resolve(0, true));
        gate.armed = true;
        let id = gate.request().unwrap();
        assert_eq!(gate.request(), Some(id));
        assert!(gate.resolve(id, false));
        let next = gate.request().unwrap();
        assert_ne!(id, next);
        assert!(!gate.resolve(id, true));
        assert!(gate.resolve(next, true));
        assert!(!gate.resolve(next, true));
        assert_eq!(gate.request(), None);
        assert!(gate.request().is_some());
    }

    #[test]
    fn a_replaced_document_cannot_authorize_a_new_exit() {
        let mut gate = Gate {
            armed: true,
            ..Default::default()
        };
        let old = gate.request().unwrap();
        gate.reset();
        assert_eq!(gate.request(), None);
        gate.armed = true;
        let current = gate.request().unwrap();
        assert_ne!(old, current);
        assert!(!gate.resolve(old, true));
        assert_eq!(gate.request(), Some(current));
    }
}
