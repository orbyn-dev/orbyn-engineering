//! The main product document owns all Code sessions. Other native windows are
//! previews and launchers. Quit, app install and replacing the service can all unload Code.
use std::sync::{Mutex, mpsc};
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewWindow};
use url::Url;

#[derive(Default)]
pub struct Guard(Mutex<Gate>);

#[derive(Default)]
struct Gate {
    armed: bool,
    next: u32,
    pending: Option<u32>,
    approved: bool,
    navigation: Option<(u32, u64, Url)>,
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
                    .try_send(allow && self.navigation.is_none() && self.pending.is_none())
                    .is_ok()
        })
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
}
