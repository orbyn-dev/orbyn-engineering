use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use tauri::AppHandle;
use webview2_com::BrowserProcessExitedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment5;
use windows::core::Interface as _;

use super::folder::sweep_pending;

/// One job's exit registration, as it is kept: the environment reference that lets
/// `BrowserProcessExited` fire, and the token that removes the handler which fires on it.
struct Registration {
    environment: ICoreWebView2Environment5,
    token: i64,
}

thread_local! {
    /// The registrations still open, by job.
    ///
    /// They are kept on the thread that made the webview because every WebView2 call has to be made
    /// there - Microsoft's threading model says so plainly - and neither the reference nor the
    /// removal may cross to the job's own thread. An entry exists exactly while its handler is
    /// registered, which is what keeps an environment alive to raise the exit: the webview's own
    /// reference goes when the window is destroyed, and `capture` destroys the window before the
    /// folder is removed.
    static OPEN: RefCell<HashMap<u64, Registration>> = RefCell::new(HashMap::new());
}

/// Names one job's registration, counted from one so no job meets an earlier job's entry.
static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

/// The job's own claim on its registration: given back however the job ends, and declared before the
/// window and the folder so it is given back after both.
pub(super) struct Watching {
    job: u64,
    closed: Arc<AtomicBool>,
    app: AppHandle,
}

impl Watching {
    pub(super) fn new(app: &AppHandle) -> Self {
        Self {
            job: NEXT_JOB.fetch_add(1, Ordering::Relaxed),
            closed: Arc::new(AtomicBool::new(false)),
            app: app.clone(),
        }
    }

    /// The name and the flag the window's thread registers with. Neither carries a COM object, so
    /// both may cross to it; the reference itself stays there.
    pub(super) fn claim(&self) -> (u64, Arc<AtomicBool>) {
        (self.job, self.closed.clone())
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        // The removal is a WebView2 call, so it is made on the thread that made the webview. An app
        // too far into its own shutdown to take it leaves the reference to the process.
        let job = self.job;
        let _ = self.app.run_on_main_thread(move || close_exit(job));
    }
}

/// Removes one job's handler, and only then lets its environment reference go: the order that keeps
/// the environment alive for the callback that asks for it. On the thread that made the webview, and
/// idempotent - the exit callback and the job's own teardown both come here.
fn close_exit(job: u64) {
    let Some(Registration { environment, token }) =
        OPEN.with(|open| open.borrow_mut().remove(&job))
    else {
        return;
    };
    let _ = unsafe { environment.remove_BrowserProcessExited(token) };
}

/// Registers the exit handler on this job's environment and keeps the reference that lets it fire
/// until the handler is removed.
///
/// WebView2 raises `BrowserProcessExited` on the environment, and only while an environment still
/// exists: released too early, there is no environment to raise the event when the runtime's
/// processes exit, and the profile folder is then never reported free. Microsoft's own sample for
/// this event keeps the reference past the close and gives it back inside the callback, after
/// removing the handler; this is that order, with the reference held in the table above because the
/// job's thread may not touch a WebView2 object.
pub(super) fn watch_exit(
    webview: &tauri::webview::PlatformWebview,
    job: u64,
    closed: Arc<AtomicBool>,
    process: mpsc::Sender<()>,
) -> Result<(), String> {
    let environment = webview
        .environment()
        .cast::<ICoreWebView2Environment5>()
        .map_err(|error| format!("The page's browser cannot report its exit: {error}."))?;
    let mut token = 0i64;
    let handler = BrowserProcessExitedEventHandler::create(Box::new(move |_environment, _args| {
        // The handler goes first and the reference second, so the environment outlives this
        // callback. Both happen on the thread that made the webview, as every WebView2 call must.
        close_exit(job);
        // The runtime has released its resources, the user data folder included, by the time it
        // reports the exit: every folder still waiting can go now.
        tauri::async_runtime::spawn_blocking(sweep_pending);
        let _ = process.send(());
        Ok(())
    }));
    unsafe { environment.add_BrowserProcessExited(&handler, &mut token) }
        .map_err(|error| format!("The page's browser exit could not be watched: {error}."))?;
    // A job that ended while this registration was being made keeps neither: the handler and the
    // reference go now, and the job's own posted removal finds nothing to do.
    if closed.load(Ordering::SeqCst) {
        let _ = unsafe { environment.remove_BrowserProcessExited(token) };
        return Ok(());
    }
    OPEN.with(|open| {
        open.borrow_mut()
            .insert(job, Registration { environment, token })
    });
    Ok(())
}
