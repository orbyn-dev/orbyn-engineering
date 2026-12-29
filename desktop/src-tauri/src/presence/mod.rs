//! Approving one held Crew command: the person's click in this app's own native dialog.
//!
//! `crew_presence` is the only way a grant is made. The page asks with a hold id and nothing else. The service describes the hold
//! (the command, the worker, the task, the hold's binding hash), the shell shows that in a native dialog, and only when the person
//! clicks Approve once does the shell mint a one-time nonce, send it to the service bound to the hold as the service described it,
//! and wait for the service to record it. The nonce reaches the page only as this command's return value, after `presence_ready`.
//!
//! Everything shown comes from the service, never from the page. One flow runs at a time: a second call while one is open answers
//! `busy`, so dialogs never stack and a hold is never asked about twice at once.
//!
//! This is not OS-level presence (docs/crew.md, "Approving once: local presence"): a process of the same OS user can still drive
//! the native dialog, read this process's memory or write into the service's pipe. The nonce is never logged, never written to
//! disk and never part of an error; the buffers this file owns are zeroed when dropped, which is best effort (the copy that goes
//! to the page and the line to the service are not ours to wipe).

use std::time::Duration;

use serde_json::Value;
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogResult};

mod protocol;
mod runtime;

#[cfg(test)]
mod protocol_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

pub use self::protocol::{
    ANSWER_TIMEOUT, APPROVE_LABEL, Answer, CANCEL_LABEL, DIALOG_TITLE, Hold, Nonce, PERSON_LIMIT,
    PresenceError, describe_line, dialog_body, grant_line, platform_body, valid_id,
};
pub use self::runtime::{Presence, ask_with_limit};

/// What the flow needs from the app: a way to the service and the person's answer. The real one is [`AppShell`].
pub trait Shell {
    /// Whether there is a service to send to.
    fn service_running(&self) -> bool;
    /// Sends one line to the service.
    fn send(&self, line: &Value);
    /// Shows the dialog and waits for the person. True only for a click on Approve once.
    fn confirm(&self, hold: &Hold) -> Result<bool, PresenceError>;
}

/// Asks about a hold and, if the person approves, returns the nonce the service has recorded. Blocks, so it runs off the UI thread.
pub fn approve(
    presence: &Presence,
    shell: &impl Shell,
    hold_id: &str,
    timeout: Duration,
) -> Result<String, PresenceError> {
    if !valid_id(hold_id) {
        return Err(PresenceError::InvalidHold);
    }
    let _flight = presence.begin()?;
    if !shell.service_running() {
        return Err(PresenceError::Unavailable);
    }

    let described = presence.requests().open();
    shell.send(&describe_line(described.id(), hold_id));
    let hold = match described.wait(timeout)? {
        Answer::Hold(hold) => hold,
        Answer::Refused(code) => return Err(PresenceError::refused(&code)),
        Answer::Ready => return Err(PresenceError::InvalidAnswer),
    };
    // The answer is for the hold that was asked about, and a shape the dialog can show.
    if hold.hold_id != hold_id || !hold.is_showable() {
        return Err(PresenceError::InvalidAnswer);
    }

    if !shell.confirm(&hold)? {
        return Err(PresenceError::Cancelled);
    }

    let nonce = Nonce::mint()?;
    let granted = presence.requests().open();
    shell.send(&grant_line(granted.id(), &nonce, &hold));
    match granted.wait(timeout)? {
        Answer::Ready => Ok(nonce.into_page()),
        Answer::Refused(code) => Err(PresenceError::refused(&code)),
        Answer::Hold(_) => Err(PresenceError::InvalidAnswer),
    }
}

/// The app's own shell: the service pipe and the native dialog.
struct AppShell {
    app: AppHandle,
    window: WebviewWindow,
}

impl Shell for AppShell {
    fn service_running(&self) -> bool {
        self.app
            .state::<crate::Core>()
            .0
            .lock()
            .is_ok_and(|core| core.is_some())
    }

    fn send(&self, line: &Value) {
        crate::tell_core(&self.app, line.clone());
    }

    fn confirm(&self, hold: &Hold) -> Result<bool, PresenceError> {
        // Bring the main window forward first, and never open a dialog while it is hidden. The dialog is parented to it on macOS and
        // Windows; rfd's GTK 3 backend ignores a parent, so on Linux it is unparented and may open behind the window.
        let window = self.window.clone();
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        // Un-minimising animates on macOS, so give it a moment before giving up.
        let mut shown = false;
        for _ in 0..10 {
            if window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true) {
                shown = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !shown {
            return Err(PresenceError::Unavailable);
        }
        let app = self.app.clone();
        let body = platform_body(dialog_body(hold));
        let flag = self.app.state::<Presence>().dialog_flag();
        // Approve once is the OK slot and Cancel the cancel slot, so what the plugin returns for Escape, the close box or a failed
        // call is the Cancel label (see `dismissals_never_read_as_approval`). On macOS and Windows the first button, Approve once, is
        // the default one: Return approves, so this dialog may only be opened for the person's own click.
        ask_with_limit(&flag, PERSON_LIMIT, move || {
            let result = app
                .dialog()
                .message(body)
                .title(DIALOG_TITLE)
                .parent(&window)
                .buttons(MessageDialogButtons::OkCancelCustom(
                    APPROVE_LABEL.into(),
                    CANCEL_LABEL.into(),
                ))
                .blocking_show_with_result();
            approved(&result)
        })
    }
}

/// Whether a dialog result is a click on Approve once.
pub fn approved(result: &MessageDialogResult) -> bool {
    matches!(result, MessageDialogResult::Custom(label) if label == APPROVE_LABEL)
}

// The dialog is opened from exactly one place: `AppShell::confirm`, which `approve` calls once per `crew_presence`. Nothing retries,
// reopens after a refusal or queues a second one (`approve_never_reopens_the_dialog`).

/// Hands the service's answer to the request that waits for it.
pub fn deliver(app: &AppHandle, request_id: &str, answer: Answer) {
    app.state::<Presence>()
        .requests()
        .deliver(request_id, answer);
}

/// Only the bundled app's main window may ask.
pub(crate) fn require_caller(window: &WebviewWindow) -> Result<(), PresenceError> {
    let url = window.url().map_err(|_| PresenceError::Forbidden)?;
    if crate::desktop_origin::is_product_caller(window.label(), &url) {
        Ok(())
    } else {
        Err(PresenceError::Forbidden)
    }
}

/// Only the bundled app's main window may ask, returning the IPC `"forbidden"` error code.
pub(crate) fn require_product_caller(window: &WebviewWindow) -> Result<(), &'static str> {
    require_caller(window).map_err(|_| "forbidden")
}

/// Asks the person to approve one held command and returns the nonce the page sends with its approval.
#[tauri::command]
pub async fn crew_presence(
    app: AppHandle,
    window: WebviewWindow,
    hold_id: String,
) -> Result<String, PresenceError> {
    require_caller(&window)?;
    if !valid_id(&hold_id) {
        return Err(PresenceError::InvalidHold);
    }
    // The dialog blocks until the person answers, so it never runs on the async runtime's own threads.
    tauri::async_runtime::spawn_blocking(move || {
        approve(
            &app.state::<Presence>(),
            &AppShell {
                app: app.clone(),
                window,
            },
            &hold_id,
            ANSWER_TIMEOUT,
        )
    })
    .await
    .map_err(|_| PresenceError::Dialog)?
}
