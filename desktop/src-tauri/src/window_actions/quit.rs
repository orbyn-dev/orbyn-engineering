//! The main product document owns all Code sessions. Other native windows are
//! previews and launchers. Quit, app install and replacing the service can all unload Code.
use std::sync::{Mutex, mpsc};
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewWindow};
use url::Url;

#[derive(Default)]
pub struct Guard(Mutex<Gate>);

#[derive(Debug, PartialEq, Eq)]
enum ReloadRequest {
    Immediate,
    Blocked,
    Prompt { id: u32, force: bool },
}

#[derive(Debug, PartialEq, Eq)]
enum ReloadDecision {
    Stale,
    Cancelled,
    Reload { force: bool },
}

#[derive(Default)]
struct Gate {
    armed: bool,
    next: u32,
    pending: Option<u32>,
    approved: bool,
    navigation: Option<(u32, u64, Url)>,
    reload: Option<(u32, bool)>,
    install: Option<(u32, mpsc::SyncSender<bool>)>,
}

impl Gate {
    fn issue(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        self.next
    }

    fn redirect(&mut self, generation: u64, url: Url) -> u32 {
        let id = self.issue();
        self.navigation = Some((id, generation, url));
        id
    }

    fn resume(&mut self, id: u32, generation: u64) -> Option<Url> {
        let (expected, epoch, _) = self.navigation.as_ref()?;
        if *expected != id || *epoch != generation {
            return None;
        }
        self.navigation.take().map(|(_, _, url)| url)
    }

    fn check_install(&mut self) -> Option<(u32, mpsc::Receiver<bool>)> {
        if !self.armed
            || self.pending.is_some()
            || self.navigation.is_some()
            || self.reload.is_some()
            || self.install.is_some()
        {
            return None;
        }
        let id = self.issue();
        let (sender, receiver) = mpsc::sync_channel(1);
        self.install = Some((id, sender));
        Some((id, receiver))
    }

    fn acknowledge(&self, id: u32, allow: bool) -> bool {
        self.install.as_ref().is_some_and(|(expected, sender)| {
            *expected == id
                && sender
                    .try_send(
                        allow
                            && self.navigation.is_none()
                            && self.pending.is_none()
                            && self.reload.is_none(),
                    )
                    .is_ok()
        })
    }

    fn request_reload(&mut self, force: bool) -> ReloadRequest {
        if self.install.is_some() || self.navigation.is_some() || self.pending.is_some() {
            return ReloadRequest::Blocked;
        }
        if !self.armed {
            return ReloadRequest::Immediate;
        }
        if let Some((id, existing_force)) = self.reload {
            let combined = existing_force || force;
            self.reload = Some((id, combined));
            return ReloadRequest::Prompt {
                id,
                force: combined,
            };
        }
        let id = self.issue();
        self.reload = Some((id, force));
        ReloadRequest::Prompt { id, force }
    }

    fn resolve_reload(&mut self, id: u32, approve: bool) -> ReloadDecision {
        let Some((expected, force)) = self.reload else {
            return ReloadDecision::Stale;
        };
        if expected != id {
            return ReloadDecision::Stale;
        }
        self.reload = None;
        if approve {
            self.armed = false;
            ReloadDecision::Reload { force }
        } else {
            ReloadDecision::Cancelled
        }
    }

    fn request(&mut self) -> Option<u32> {
        if !self.armed || std::mem::take(&mut self.approved) {
            return None;
        }
        if let Some(id) = self.pending {
            return Some(id);
        }
        self.pending = Some(self.issue());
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
        self.install = None;
        self.navigation = None;
        self.reload = None;
        self.armed = false;
        self.pending = None;
        self.approved = false;
    }
}

pub fn armed(app: &AppHandle) -> bool {
    app.state::<Guard>().0.lock().expect("quit guard").armed
}

/// Keep the document alive through a service restart. The renderer sees a nonce,
/// never the new service address or credential. Only native code chooses the URL.
pub fn replace_document(app: &AppHandle, window: &WebviewWindow, url: Url) {
    let state = app.state::<Guard>();
    let mut gate = state.0.lock().expect("quit guard");
    if !gate.armed {
        drop(gate);
        let _ = crate::navigate(window, url);
        return;
    }
    let id = gate.redirect(crate::service_gen(app), url);
    drop(gate);
    if notify(window, "reconnect", id).is_err() {
        crate::reveal(app);
    }
}

fn notify(window: &WebviewWindow, event: &str, id: u32) -> tauri::Result<()> {
    window.eval(format!(
        "window.dispatchEvent(new CustomEvent('orbyn:code-{event}',{{detail:{id}}}))"
    ))
}

fn notify_reload(window: &WebviewWindow, id: u32, force: bool) -> tauri::Result<()> {
    let force = if force { "true" } else { "false" };
    window.eval(format!(
        "window.dispatchEvent(new CustomEvent('orbyn:code-reload',{{detail:{{id:{id},force:{force}}}}}))"
    ))
}

fn execute_reload(window: &WebviewWindow, force: bool) -> tauri::Result<()> {
    if window.label() == "main" {
        crate::snap_overlay::clear(window);
    }
    if force {
        window.reload()
    } else {
        window.eval("location.reload()")
    }
}

/// Guards `"main"` reloads behind `CodeQuitGuard` when armed; viewers and unarmed documents reload immediately.
/// Active install, reconnect, or quit transitions block reload without executing or issuing a nonce.
pub fn request_reload(app: &AppHandle, window: &WebviewWindow, force: bool) {
    if window.label() != "main" {
        let _ = execute_reload(window, force);
        return;
    }
    let outcome = app
        .state::<Guard>()
        .0
        .lock()
        .expect("quit guard")
        .request_reload(force);
    match outcome {
        ReloadRequest::Immediate => {
            let _ = execute_reload(window, force);
        }
        ReloadRequest::Blocked => {}
        ReloadRequest::Prompt { id, force } => {
            if notify_reload(window, id, force).is_err() {
                crate::reveal(app);
            }
        }
    }
}

#[tauri::command]
pub fn resolve_code_reload(
    app: AppHandle,
    window: WebviewWindow,
    id: u32,
    approve: bool,
) -> Result<(), &'static str> {
    crate::presence::require_caller(&window).map_err(|_| "forbidden")?;
    let state = app.state::<Guard>();
    let decision = state
        .0
        .lock()
        .expect("quit guard")
        .resolve_reload(id, approve);
    match decision {
        ReloadDecision::Stale => Err("stale reload request"),
        ReloadDecision::Cancelled => Ok(()),
        ReloadDecision::Reload { force } => {
            if execute_reload(&window, force).is_err() {
                let mut gate = state.0.lock().expect("quit guard");
                if !gate.armed && gate.reload.is_none() && gate.next == id {
                    gate.armed = true;
                    gate.reload = Some((id, force));
                }
                return Err("failed to reload");
            }
            Ok(())
        }
    }
}

/// Held across the blocking, platform-specific installer. A failed install or
/// lost acknowledgement releases the modal and keeps the staged update for retry.
pub struct InstallLease(AppHandle, u32);
impl Drop for InstallLease {
    fn drop(&mut self) {
        let state = self.0.state::<Guard>();
        let mut gate = state.0.lock().expect("quit guard");
        if gate.install.as_ref().is_some_and(|(id, _)| *id == self.1) {
            gate.install = None;
            drop(gate);
            if let Some(window) = crate::main_window(&self.0) {
                let _ = notify(&window, "release", self.1);
            }
        }
    }
}

pub fn begin_install(app: &AppHandle, generation: u64) -> Result<InstallLease, String> {
    const UNAVAILABLE: &str =
        "Couldn’t check open Code files. Return to Orbyn and retry the update.";
    let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
    let (id, reply) = app
        .state::<Guard>()
        .0
        .lock()
        .expect("quit guard")
        .check_install()
        .ok_or(UNAVAILABLE)?;
    let lease = InstallLease(app.clone(), id);
    notify(&window, "install", id).map_err(|_| UNAVAILABLE)?;
    // Called only on the blocking installer thread, never the UI or bridge thread.
    match reply.recv_timeout(Duration::from_secs(10)) {
        Ok(true) if crate::service_gen(app) == generation => Ok(lease),
        Ok(false) => Err("Save your open Code files, then retry the app update.".into()),
        _ => Err(UNAVAILABLE.into()),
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
        if window.label() == "main" {
            crate::menu::apply_code_menu_state(window.app_handle(), false);
        }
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
    if notify(&window, "quit", id).is_err() {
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
    Resume,
    Install,
    Block,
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
        Action::Install | Action::Block => {
            if !guard.acknowledge(request, matches!(action, Action::Install)) {
                return Err("stale install request");
            }
        }
        Action::Resume => {
            let generation = crate::service_gen(&app);
            let url = guard
                .resume(request, generation)
                .ok_or("stale reconnect request")?;
            drop(guard);
            if crate::navigate(&window, url.clone()).is_err() {
                let mut gate = state.0.lock().expect("quit guard");
                if gate.armed && gate.navigation.is_none() && gate.next == request {
                    gate.navigation = Some((request, generation, url));
                }
                return Err("failed to reconnect");
            }
        }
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

    #[test]
    fn only_the_latest_reconnect_for_this_generation_can_replace_a_document() {
        let mut gate = Gate::default();
        let url = crate::desktop_origin::startup();
        let old = gate.redirect(1, url.clone());
        let current = gate.redirect(2, url.clone());
        assert!(gate.resume(old, 1).is_none());
        assert!(gate.resume(current, 3).is_none());
        assert_eq!(gate.resume(current, 2), Some(url));
        assert!(gate.resume(current, 2).is_none());
    }

    #[test]
    fn install_requires_a_live_response_and_fails_closed_on_replacement_or_quit() {
        let mut gate = Gate::default();
        assert!(gate.check_install().is_none());
        gate.armed = true;
        let (id, answer) = gate.check_install().unwrap();
        assert!(!gate.acknowledge(id + 1, true));
        assert!(gate.check_install().is_none());
        assert!(gate.request().is_some());
        assert!(gate.acknowledge(id, true));
        assert!(!answer.try_recv().unwrap());
        gate.reset();
        gate.armed = true;
        let (id, answer) = gate.check_install().unwrap();
        gate.reset();
        assert!(!gate.acknowledge(id, true));
        assert!(answer.try_recv().is_err());
    }

    #[test]
    fn unarmed_reload_runs_immediately_and_armed_reload_checks_nonce_cancel_and_approve() {
        let mut gate = Gate::default();
        assert_eq!(gate.request_reload(false), ReloadRequest::Immediate);
        assert_eq!(gate.resolve_reload(1, true), ReloadDecision::Stale);

        gate.armed = true;
        let ReloadRequest::Prompt { id, force } = gate.request_reload(false) else {
            panic!("expected armed reload prompt");
        };
        assert!(!force);
        // Repeated reload reuses the live nonce and upgrades force if Shift was pressed.
        assert_eq!(
            gate.request_reload(true),
            ReloadRequest::Prompt { id, force: true }
        );
        assert_eq!(gate.resolve_reload(id + 1, true), ReloadDecision::Stale);
        assert!(gate.armed);

        // Cancel clears pending reload while keeping the guard armed.
        assert_eq!(gate.resolve_reload(id, false), ReloadDecision::Cancelled);
        assert!(gate.armed);
        assert_eq!(gate.resolve_reload(id, true), ReloadDecision::Stale);

        // Next request issues a fresh nonce; approving disarms and returns the force flag.
        let ReloadRequest::Prompt {
            id: next,
            force: next_force,
        } = gate.request_reload(false)
        else {
            panic!("expected second reload prompt");
        };
        assert_ne!(id, next);
        assert!(!next_force);
        assert_eq!(
            gate.resolve_reload(next, true),
            ReloadDecision::Reload { force: false }
        );
        assert!(!gate.armed);
        assert_eq!(gate.resolve_reload(next, true), ReloadDecision::Stale);
    }

    #[test]
    fn reload_is_blocked_during_active_install_navigation_or_quit_and_cleared_on_reset() {
        let mut gate = Gate {
            armed: true,
            ..Default::default()
        };
        // Blocked during active install.
        let (install_id, _rx) = gate.check_install().expect("install");
        assert_eq!(gate.request_reload(false), ReloadRequest::Blocked);
        assert_eq!(gate.request_reload(true), ReloadRequest::Blocked);
        assert!(gate.acknowledge(install_id, true));
        gate.install = None;

        // Blocked during pending reconnect navigation.
        let url = crate::desktop_origin::startup();
        let _nav = gate.redirect(1, url);
        assert_eq!(gate.request_reload(false), ReloadRequest::Blocked);
        gate.navigation = None;

        // Blocked during pending quit confirmation.
        let quit_id = gate.request().expect("quit");
        assert_eq!(gate.request_reload(true), ReloadRequest::Blocked);
        assert!(gate.resolve(quit_id, false));

        // Once idle again, reload prompts and blocks install until reset.
        let ReloadRequest::Prompt { id, .. } = gate.request_reload(true) else {
            panic!("expected reload prompt once idle");
        };
        assert!(gate.check_install().is_none());
        gate.reset();
        assert!(!gate.armed);
        assert_eq!(gate.resolve_reload(id, true), ReloadDecision::Stale);
    }
}
