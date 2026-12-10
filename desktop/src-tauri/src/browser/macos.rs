//! macOS: one hidden WKWebView window per job, captured with WebKit's own snapshot. The window
//! opens on the job's own blank document, loads the page's address only once the navigation and
//! network guards exist, and is never shown or focused. Tauri's `incognito` option makes wry build
//! each webview with a fresh `WKWebsiteDataStore.nonPersistentDataStore`, so no cookie, cache or
//! storage outlives the job that made it; the store is held by the webview and released with it.
//!
//! The page lays out at the viewport, and the snapshot width is asked for in points divided by the
//! window's backing scale, so the PNG is exactly the viewport in pixels: 640 points on a 2x window,
//! 1280 on a 1x one. The final exact-size check refuses anything else rather than resampling it.
//!
//! Every navigation is judged by the same rule as the address itself: plain HTTP on this machine.
//! The guards are a `WKNavigationDelegate` installed before the page's address is requested, so no
//! document and no child frame can load unchecked. A navigation that leaves the machine is cancelled
//! and the job answers with the same plain refusal Windows uses; a redirect whose `Location` leaves
//! the machine is refused in the response decision, and the web view's own URL is checked again when
//! WebKit reports a server redirect. Downloads are refused: a navigation that asks to download is
//! cancelled, a response the web view cannot show is refused, and a download WebKit starts anyway is
//! cancelled. A new-window request is cancelled in the same navigation decision. WebKit's delegate
//! contract answers a script dialog without a panel when no dialog method is implemented, so `alert`,
//! `confirm` and `prompt` cannot wait for a person who is not looking at a window that is not on
//! screen.
//!
//! Every request the page makes is guarded too, not only its navigations: a WebKit content rule list
//! blocks every request and allows only plain HTTP(S) to the same loopback hosts, plus the page's own
//! local `blob:` resources, so an image, script, stylesheet, font, fetch or XHR cannot reach another
//! machine. The list is compiled for the job before the page's address is requested and is added to
//! the web view only from the compilation's completion handler, which WebKit calls on the main
//! thread. A compile error, or no list, answers with "The page's network guard could not be
//! prepared." and loads nothing: there is no unguarded page. `about:blank` and `data:` URLs are not
//! requests to a host and need no rule; WebKit does apply the block to `blob:` URLs, so one
//! local-only exception keeps the page's blob images and media rendering. Navigations are still
//! judged by the navigation delegate too, which refuses a loopback navigation that redirects off
//! this machine.
//!
//! The status is read from the page's own navigation in `decidePolicyForNavigationResponse`, from the
//! `NSHTTPURLResponse` it was answered with, and the image is taken only while the page still shows
//! that same navigation. A `404` is an answer, not a failure. A second main-frame navigation after
//! the page's load and before its image is refused with the same sentence Windows uses for `MOVED`,
//! because an image of the second document would not describe the status of the first.
//!
//! The capture publishes its answer from the job's thread, before the window is torn down. The
//! window's destruction and the release of the delegate are queued to the main thread, so the
//! webview and its non-persistent store are given back on the thread that owns them. The caller
//! answers at the job's hard limit whatever this path is doing; the native calls themselves have no
//! timeout of their own. Window creation (`build`) can block its caller indefinitely, and the
//! snapshot completion handler may never fire: neither call can be cancelled. This path waits for
//! the load and for the snapshot only until the job's limit, then sends the timeout sentence, so a
//! callback that never fires cannot hold the answer past the limit. It can hold the window and its
//! store until the queued teardown runs on the main thread; if the main thread is itself stuck in a
//! native call that never returns, the window and store go when the app does. Window creation that
//! never returns goes the same way, because the job's thread never reaches the teardown. These are
//! the only paths in this module with no bound of their own.
//!
//! Page reads (console errors, measures, a probe): a job that asks for them reads them from the same
//! navigation as the status. When it asks for the console, the fixed `INSTALL` script is added as a
//! document-start, main-frame-only `WKUserScript` on the job's own user content controller, in the
//! same completion handler that adds the network guard and before the page's address is requested.
//! After the page's load (and its image, when one was asked for) the job waits the clamped console
//! window, bounded by the job's limit, then evaluates the fixed `READ_CONSOLE` and `MEASURE` scripts
//! and the wrapped probe with `evaluateJavaScript`. Each result must be a string: a script error or
//! any other value fails the job with its own plain sentence, and nothing the page did not give is
//! ever answered. The page is judged again before each script and when each one completes, and once
//! more after the last, so a second navigation, or a way off this machine, fails the job as it does
//! for the image. A probe over its size limit fails the job before any window opens. No page text
//! crosses back beyond these fixed script results. Every answer from this path declares that the
//! console, the measures and the probe are served; an image is taken only when one was asked for.
//!
//! Run once by hand on a Retina Mac (30 Nov 2026), before the page reads were added: the shell, with
//! a stand-in service that sent three page checks, loaded a loopback page that answered 200 and one
//! that answered 404, and each answer carried a 1280x800 PNG of the page; an `https` address off this
//! machine was refused. A loopback redirect, a redirect off this machine and an attachment response
//! were run the same way. A page script that opens a dialog, a second navigation and a real Crew run
//! were not run. The console recorder, the measures and the probe have not been run by hand at all:
//! they compile and their pure rules are tested, but the document-start script's scope in the
//! incognito web view and `evaluateJavaScript` on the hidden window are unverified. The rules that
//! are not native calls are covered by the tests below and by `mod.rs`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::time::Instant;

use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSBitmapImageRepPropertyKey, NSImage, NSWindow,
};
use objc2_foundation::{
    MainThreadMarker, NSData, NSDictionary, NSError, NSHTTPURLResponse, NSInteger, NSNumber,
    NSObjectProtocol, NSString, NSURL, NSURLRequest, NSURLResponse,
};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKDownload, WKNavigation, WKNavigationAction,
    WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKSnapshotConfiguration, WKUserScript, WKUserScriptInjectionTime,
    WKWebView,
};
use tauri::{AppHandle, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

use super::page_js::{
    INSTALL, MEASURE, READ_CONSOLE, parse_console, parse_measures, parse_probe, wrap_probe,
};
use super::{
    Captured, MAX_PNG_BYTES, Request, TIMEOUT, checked_png, is_loopback, png_size, time_left,
    window_label,
};

/// The longest probe result accepted back from the page, in bytes: the limit the probe text has.
const MAX_PROBE_RESULT: usize = super::page_js::MAX_PROBE_TEXT_BYTES;

/// What a job says when the page's console could not be read.
const NO_CONSOLE: &str = "The page's console could not be read.";

/// What a job says when the page could not be measured.
const NO_MEASURES: &str = "The page could not be measured.";

/// What a job says when the page probe could not run.
const NO_PROBE: &str = "The page probe could not run.";

/// The document the job's window opens on: no host, no network, and the only navigation that is not
/// the page's own.
const START: &str = "about:blank";

/// What a job says when it was stopped because a navigation, or a frame's, left this machine.
const LEFT: &str = "The page tried to leave this machine.";

/// What a job says when the page navigated again after the load it reports and before its image:
/// the image would show a document the status does not belong to.
const MOVED: &str = "The page navigated again before its image could be taken.";

/// What a job says when WebKit could not compile and add the network guard. Nothing is loaded then.
const NO_GUARD: &str = "The page's network guard could not be prepared.";

/// Every request the page makes is blocked unless it is plain HTTP(S) to this machine. The hosts are
/// the ones `is_loopback` accepts: the whole `127.0.0.0/8` block, `localhost` by name, and `::1`, with
/// an optional numeric port and then the path, query, fragment or end. The strict boundary keeps a
/// lookalike such as `127.0.0.1.evil.com`, `localhostx` or user info (`127.0.0.1:80@evil.com`) out.
/// `about:blank` and `data:` URLs are not requests to a host and need no rule, but WebKit does
/// apply the block to `blob:` URLs; without an exception the page's blob images and media would not
/// render. A blob URL is local content, so one allow rule keeps it without opening a host.
///
/// WebKit's URL-filter parser has no disjunction (`|`): a filter containing one makes the whole list
/// fail to compile. The three loopback host families are therefore three separate
/// `ignore-previous-rules` rules after the one block rule. Keep the host boundary and the trailing
/// `$`: dropping either would let a lookalike through, or stop matching a URL with no path.
const BLOCK_OFF_MACHINE: &str = r#"[
  {
    "trigger": { "url-filter": ".*" },
    "action": { "type": "block" }
  },
  {
    "trigger": { "url-filter": "^https?://127\\.[0-9]+\\.[0-9]+\\.[0-9]+(:[0-9]+)?([/?#].*)?$" },
    "action": { "type": "ignore-previous-rules" }
  },
  {
    "trigger": { "url-filter": "^https?://localhost(:[0-9]+)?([/?#].*)?$" },
    "action": { "type": "ignore-previous-rules" }
  },
  {
    "trigger": { "url-filter": "^https?://\\[::1\\](:[0-9]+)?([/?#].*)?$" },
    "action": { "type": "ignore-previous-rules" }
  },
  {
    "trigger": { "url-filter": "^blob:" },
    "action": { "type": "ignore-previous-rules" }
  }
]"#;

/// What a job says when an HTTP response names no usable status.
const NO_STATUS: &str = "The page's answer had no status.";

/// What a job says when a main-frame response is a download rather than a document.
const DOWNLOAD: &str = "The page could not be loaded: it was a download, not a page.";

/// The plain sentence a navigation failure becomes, whatever the browser's own error object says.
fn failure(code: NSInteger) -> String {
    let what = match code {
        // NSURLErrorDomain: the only detail a person needs, without the native error in it.
        -1001 => "it took too long",
        -1003 => "that name does not resolve",
        -1004 => "nothing answered at that address",
        -1005 => "the connection was closed",
        -1009 => "the network is not available",
        _ => "the browser stopped the navigation",
    };
    format!("The page could not be loaded: {what}.")
}

/// The status an HTTP response announces, or the one plain sentence for a response without one.
fn http_status(code: i64) -> Result<u16, String> {
    if (100..600).contains(&code) {
        u16::try_from(code).map_err(|_| NO_STATUS.to_owned())
    } else {
        Err(NO_STATUS.to_owned())
    }
}

/// True for a URL that is plain HTTP on this machine. The navigation rule, in one place.
fn loopback_text(text: &str) -> bool {
    url::Url::parse(text)
        .map(|url| is_loopback(&url))
        .unwrap_or(false)
}

/// Where a redirect points, resolved against the address that answered it. A `Location` that cannot
/// be read, or cannot be resolved, is no loopback target: the redirect is refused.
fn redirect_target(from: Option<&str>, location: &str) -> Option<url::Url> {
    url::Url::parse(from?).ok()?.join(location).ok()
}

/// True when a redirect from `from` to `location` stays on this machine.
fn redirect_allowed(from: Option<&str>, location: &str) -> bool {
    redirect_target(from, location).is_some_and(|target| is_loopback(&target))
}

/// What one navigation action means for the job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionDecision {
    /// Nothing in the navigation is refused; WebKit may load it.
    Allow,
    /// A download or a new window: refused, but it is not a page failure.
    Cancel,
    /// The navigation leaves this machine: cancelled and reported as a refusal.
    Left,
    /// A second main-frame navigation: cancelled and reported as a change of document.
    Moved,
}

/// What the page's latest main-frame navigation has shown so far. Written by the delegate on the
/// main thread, read by the capture's thread at the points where it decides whether to start work.
#[derive(Debug, Default)]
struct Progress {
    /// The page's address has been requested; the window's own blank document no longer counts.
    requested: bool,
    /// The page's first main-frame navigation has been allowed.
    started: bool,
    /// Counts the page's main-frame navigations, so an image can be shown to be of the one loaded.
    generation: u64,
    /// The status of the latest main-frame HTTP response, once the final one arrived.
    status: Option<u16>,
    /// The generation whose navigation finished loading.
    loaded: Option<u64>,
    /// A second main-frame navigation started before the image was taken.
    moved: bool,
    /// A navigation, or a frame's, tried to leave this machine.
    left: bool,
    /// An event has already gone to the job; later ones would describe another answer.
    answered: bool,
}

impl Progress {
    /// The failure the job has already earned, if any: leaving this machine outranks anything the
    /// following load or image could say, and a move on means there is no one document to report.
    fn failure(&self, generation: u64) -> Option<String> {
        if self.left {
            Some(LEFT.to_owned())
        } else if self.moved || self.loaded != Some(generation) {
            Some(MOVED.to_owned())
        } else {
            None
        }
    }
}

/// The decision one navigation action takes, applied to the job's own state.
///
/// Before the page is requested, only the window's own blank document may load; anything else would
/// be a document nobody guarded. After that, a URL that is not plain HTTP on this machine is refused
/// as leaving it. Downloads and new windows are cancelled without failing the page. The first
/// main-frame navigation is the page's load, and a server redirect of it (before any main-frame
/// response was accepted) is the same load; a further one after a response moves the page off the
/// document whose status will be reported, so the job answers with neither.
fn decide_action(
    url: Option<&str>,
    main_frame: bool,
    new_window: bool,
    download: bool,
    progress: &mut Progress,
) -> ActionDecision {
    if !progress.requested {
        return if url.is_none() || url == Some(START) {
            ActionDecision::Allow
        } else {
            progress.left = true;
            ActionDecision::Left
        };
    }
    // The window's own blank document may still be finishing as the page is requested; it names no
    // host and carries nothing, and it is allowed until the page's own first navigation starts.
    if (url.is_none() || url == Some(START)) && !progress.started {
        return ActionDecision::Allow;
    }
    let loopback = url.is_some_and(loopback_text);
    if !loopback {
        progress.left = true;
        return ActionDecision::Left;
    }
    if download || new_window {
        return ActionDecision::Cancel;
    }
    if main_frame {
        if progress.started {
            // No main-frame response has been accepted yet: this is the first navigation's own
            // server redirect (the loopback check above already ran), still the same document.
            if progress.status.is_none() && progress.loaded.is_none() {
                progress.status = None;
                return ActionDecision::Allow;
            }
            progress.moved = true;
            progress.generation = progress.generation.saturating_add(1);
            return ActionDecision::Moved;
        }
        progress.started = true;
        progress.generation = progress.generation.saturating_add(1);
        progress.status = None;
    }
    ActionDecision::Allow
}

/// What one navigation response means for the job.
#[derive(Debug, PartialEq, Eq)]
enum ResponseDecision {
    /// WebKit may show it; a main-frame status in the progress was recorded.
    Allow,
    /// Refused, but not as a failure (a frame that is not the page, or a download).
    Cancel,
    /// The response's address, or its redirect, leaves this machine.
    Left,
    /// A refusal with the one plain sentence the job answers with.
    Failed(String),
}

/// The decision one navigation response takes, applied to the job's own state.
///
/// The response URL is judged like every navigation, for frames included. A redirect is checked by
/// the `Location` it carries, against the address that answered it; a loopback redirect is allowed
/// and its 3xx is not reported as the page's status, because the final response follows. A main-frame response with an HTTP status is the page's answer, and a 404 is
/// as good an answer as a 200. A response marked as an attachment is a download. A response that is not HTTP, or carries no usable status, is not a
/// page status at all.
fn decide_response(
    main_frame: bool,
    can_show: bool,
    url: Option<&str>,
    status: Option<i64>,
    location: Option<&str>,
    attachment: bool,
    progress: &mut Progress,
) -> ResponseDecision {
    if let Some(url) = url
        && !loopback_text(url)
    {
        progress.left = true;
        return ResponseDecision::Left;
    }
    // The job already has its answer when the page moved on or left: nothing this response says
    // can be reported, and following it would load a document nobody reads.
    if progress.moved || progress.left {
        return ResponseDecision::Cancel;
    }
    // A redirect is judged before anything else is decided about the response, because following
    // it is the navigation that would leave this machine. Its 3xx is not the page's status either:
    // the final response follows.
    if let Some(code) = status
        && (300..400).contains(&code)
        && let Some(location) = location
    {
        if redirect_allowed(url, location) {
            return ResponseDecision::Allow;
        }
        progress.left = true;
        return ResponseDecision::Left;
    }
    // An attachment is a download whatever its type: refused before any status is recorded.
    if !can_show || attachment {
        return if main_frame {
            ResponseDecision::Failed(DOWNLOAD.to_owned())
        } else {
            ResponseDecision::Cancel
        };
    }
    if !main_frame {
        return ResponseDecision::Allow;
    }
    if !progress.requested || !progress.started || progress.moved || progress.left {
        return ResponseDecision::Cancel;
    }
    let Some(code) = status else {
        return ResponseDecision::Failed(NO_STATUS.to_owned());
    };
    match http_status(code) {
        Ok(status) => {
            progress.status = Some(status);
            ResponseDecision::Allow
        }
        Err(why) => ResponseDecision::Failed(why),
    }
}

/// The work one job's delegate and thread share. Every field is safe to move to the main thread's
/// queued callbacks: the sender and the state are `Send`, and the limit is a plain instant.
#[derive(Clone)]
struct Job {
    deadline: Instant,
    ended: Arc<AtomicBool>,
    events: mpsc::Sender<Event>,
    progress: Arc<Mutex<Progress>>,
    /// The job reads the console: the recording script is installed before the page is requested.
    console: bool,
}

impl Job {
    fn stopped(&self) -> bool {
        stopped(self.deadline, &self.ended)
    }
}

/// The page's window reports while the job runs.
enum Event {
    /// The page's own document finished loading with this status for this generation.
    Loaded { status: u16, generation: u64 },
    /// The page, or one of its child frames, tried to leave this machine.
    Left,
    /// The page started another main-frame navigation before its image.
    Moved,
    /// The browser could not load the page: a navigation failure rather than a status.
    Failed(String),
}

/// True once the job's answer has gone or its limit has passed: work started now is read by nobody.
fn stopped(deadline: Instant, ended: &AtomicBool) -> bool {
    ended.load(Ordering::SeqCst) || time_left(deadline).is_none()
}

/// The job's progress, however a poisoned lock is met: it holds a state machine of plain numbers
/// and flags, so a panic elsewhere cannot leave it half-written and there is nothing to distrust.
fn lock_progress(progress: &Mutex<Progress>) -> MutexGuard<'_, Progress> {
    progress
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The bytes of the image the job may keep: whole, within the limit, and exactly the viewport the
/// check named. An empty or oversized image is refused with one sentence, never passed on in part.
fn checked_capture(png: Vec<u8>, viewport: (u32, u32), limit: usize) -> Result<Vec<u8>, String> {
    if png.is_empty() {
        return Err("The page's image could not be read.".to_owned());
    }
    let png = checked_png(png, limit)?;
    let size = png_size(&png);
    if size != Some(viewport) {
        return Err(format!(
            "The page was captured at {}x{} instead of {}x{}.",
            size.map_or(0, |size| size.0),
            size.map_or(0, |size| size.1),
            viewport.0,
            viewport.1,
        ));
    }
    Ok(png)
}

/// The image the service may keep, capped at the limit `mod.rs` repeats for the service.
fn capture_png(png: Vec<u8>, viewport: (u32, u32)) -> Result<Vec<u8>, String> {
    checked_capture(png, viewport, MAX_PNG_BYTES)
}

// Every delegate still installed, by job. It is kept on the main thread because that is where the
// WKWebView calls it, and it keeps the delegate alive: `navigationDelegate` is a weak property.
thread_local! {
    static OPEN: RefCell<HashMap<u64, Retained<PageCheckDelegate>>> = RefCell::new(HashMap::new());
}

/// Names one job's delegate, counted from one so no job meets an earlier job's entry.
static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

/// Forgets one job's delegate, on the main thread, after the window is going away.
fn forget(job: u64) {
    OPEN.with(|open| {
        open.borrow_mut().remove(&job);
    });
}

/// The windows whose destruction has been queued and not yet reported by the window system.
///
/// Tao names a window by the address of its `NSWindow`, and the Tauri runtime keeps that name in a
/// map that is never pruned. A window's `Destroyed` event is delivered after the window has closed,
/// so a job that builds its window straight after the previous job's teardown can be given the same
/// address; the late `Destroyed` then removes the new window from the runtime, every message for its
/// webview is dropped without an error, and the job waits for a page request that is never made. A
/// job therefore builds its window only once no earlier window is still being destroyed.
struct Teardowns {
    pending: Mutex<usize>,
    done: Condvar,
}

static TEARDOWNS: Teardowns = Teardowns {
    pending: Mutex::new(0),
    done: Condvar::new(),
};

impl Teardowns {
    fn begin(&self) {
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    }

    fn end(&self) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        *pending = pending.saturating_sub(1);
        self.done.notify_all();
    }

    /// Waits until no window is being destroyed, or until the job's deadline. False means the
    /// deadline came first: the job answers with the timeout sentence and builds nothing.
    fn settle(&self, deadline: Instant) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        while *pending > 0 {
            let Some(left) = time_left(deadline) else {
                return false;
            };
            pending = self
                .done
                .wait_timeout(pending, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }
}

/// The job's window, gone however the job ends. The answer is published before this is dropped;
/// the drop queues the window's destruction on the main thread, and the webview's non-persistent
/// store is released with the webview that owns it.
struct CheckWindow {
    app: AppHandle,
    job: u64,
    window: Option<WebviewWindow>,
    /// True from the moment the window's destruction is queued until the window system reports it.
    tearing: Arc<AtomicBool>,
}

impl CheckWindow {
    fn new(app: &AppHandle, job: u64) -> Self {
        Self {
            app: app.clone(),
            job,
            window: None,
            tearing: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Keeps the window for teardown and gives the caller its own handle to the same window.
    fn hold(&mut self, window: WebviewWindow) -> WebviewWindow {
        let client = window.clone();
        let tearing = self.tearing.clone();
        // The runtime calls this listener for the window's `Destroyed` event before it forgets the
        // window, and the next window's creation is queued behind that handler on the main thread.
        window.on_window_event(move |event| {
            if matches!(event, WindowEvent::Destroyed) && tearing.swap(false, Ordering::SeqCst) {
                TEARDOWNS.end();
            }
        });
        self.window = Some(window);
        client
    }
}

impl Drop for CheckWindow {
    fn drop(&mut self) {
        let Some(window) = self.window.take() else {
            // A job that failed before its window existed may still have installed a delegate.
            let app = self.app.clone();
            let job = self.job;
            let _ = app.run_on_main_thread(move || forget(job));
            return;
        };
        let app = self.app.clone();
        let job = self.job;
        let tearing = self.tearing.clone();
        tearing.store(true, Ordering::SeqCst);
        TEARDOWNS.begin();
        // This closure runs on the main thread. `destroy` posts the actual window close to the
        // event loop, which is also the main thread; the delegate is released here, after the close
        // is queued, so no later callback reaches a job that has already answered. The webview's
        // non-persistent store is released when the queued destruction runs. If the app is too far
        // into shutdown to take the message, the process exit is what releases them.
        let queued = app.run_on_main_thread(move || {
            if window.destroy().is_err() && tearing.swap(false, Ordering::SeqCst) {
                TEARDOWNS.end();
            }
            forget(job);
        });
        // No closure will run, so no `Destroyed` will come: the next job must not wait for one.
        if queued.is_err() && self.tearing.swap(false, Ordering::SeqCst) {
            TEARDOWNS.end();
        }
    }
}

/// One job's delegate. It holds the page's navigation object, which is how a completion is told
/// apart from the window's own initial blank document; the object is retained for as long as the
/// delegate, so its address cannot be reused by another navigation.
struct DelegateIvars {
    job: Job,
    navigation: RefCell<Option<Retained<WKNavigation>>>,
}

// The navigation and download guards, all on the web view's thread.
define_class!(
    // SAFETY: NSObject has no subclassing requirements, the ivars are main-thread state, and this
    // class implements no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbynPageCheckNavigationDelegate"]
    #[ivars = DelegateIvars]
    struct PageCheckDelegate;

    unsafe impl NSObjectProtocol for PageCheckDelegate {}

    // SAFETY: each signature is the one the generated protocol declares; the methods make no
    // assumptions about WebKit beyond the values it passes.
    unsafe impl WKNavigationDelegate for PageCheckDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn navigation_policy(
            &self,
            _webview: &WKWebView,
            action: &WKNavigationAction,
            handler: &Block<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let url = unsafe { action.request().URL() }
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string());
            let target = unsafe { action.targetFrame() };
            let main_frame = target
                .as_ref()
                .is_some_and(|frame| unsafe { frame.isMainFrame() });
            let new_window = target.is_none();
            let download = unsafe { action.shouldPerformDownload() };
            let decision = {
                let mut progress = lock_progress(&self.ivars().job.progress);
                decide_action(
                    url.as_deref(),
                    main_frame,
                    new_window,
                    download,
                    &mut progress,
                )
            };
            match decision {
                ActionDecision::Left => self.answer(Event::Left),
                ActionDecision::Moved => self.answer(Event::Moved),
                ActionDecision::Allow | ActionDecision::Cancel => {}
            }
            let policy = match decision {
                ActionDecision::Allow => WKNavigationActionPolicy::Allow,
                _ => WKNavigationActionPolicy::Cancel,
            };
            handler.call((policy,));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn navigation_response(
            &self,
            _webview: &WKWebView,
            response: &WKNavigationResponse,
            handler: &Block<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let main_frame = unsafe { response.isForMainFrame() };
            let can_show = unsafe { response.canShowMIMEType() };
            let raw: Retained<NSURLResponse> = unsafe { response.response() };
            let url = raw
                .URL()
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string());
            let http = raw.downcast::<NSHTTPURLResponse>().ok();
            let status = http.as_ref().map(|http| http.statusCode() as i64);
            let location = http
                .as_ref()
                .and_then(|http| http.valueForHTTPHeaderField(&NSString::from_str("Location")))
                .map(|location| location.to_string());
            let attachment = http
                .as_ref()
                .and_then(|http| {
                    http.valueForHTTPHeaderField(&NSString::from_str("Content-Disposition"))
                })
                .is_some_and(|value| {
                    value
                        .to_string()
                        .to_ascii_lowercase()
                        .contains("attachment")
                });
            let decision = {
                let mut progress = lock_progress(&self.ivars().job.progress);
                decide_response(
                    main_frame,
                    can_show,
                    url.as_deref(),
                    status,
                    location.as_deref(),
                    attachment,
                    &mut progress,
                )
            };
            match decision {
                ResponseDecision::Allow => {
                    handler.call((WKNavigationResponsePolicy::Allow,));
                }
                ResponseDecision::Cancel => {
                    handler.call((WKNavigationResponsePolicy::Cancel,));
                }
                ResponseDecision::Left => {
                    self.answer(Event::Left);
                    handler.call((WKNavigationResponsePolicy::Cancel,));
                }
                ResponseDecision::Failed(why) => {
                    self.answer(Event::Failed(why));
                    handler.call((WKNavigationResponsePolicy::Cancel,));
                }
            }
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, webview: &WKWebView, navigation: Option<&WKNavigation>) {
            if !self.is_page(navigation) {
                return;
            }
            if page_left(webview) {
                self.refuse_left(webview);
                return;
            }
            let (status, generation) = {
                let mut progress = lock_progress(&self.ivars().job.progress);
                let status = progress.status;
                let generation = progress.generation;
                if status.is_some() {
                    progress.loaded = Some(generation);
                }
                (status, generation)
            };
            match status {
                Some(status) => self.answer(Event::Loaded { status, generation }),
                None => self.answer(Event::Failed(
                    "The page could not be loaded: it did not answer.".to_owned(),
                )),
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            _webview: &WKWebView,
            navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            if self.is_page(navigation) {
                self.answer(Event::Failed(failure(error.code())));
            }
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(
            &self,
            _webview: &WKWebView,
            navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            if self.is_page(navigation) {
                self.answer(Event::Failed(failure(error.code())));
            }
        }

        #[unsafe(method(webView:didReceiveServerRedirectForProvisionalNavigation:))]
        fn did_redirect(&self, webview: &WKWebView, navigation: Option<&WKNavigation>) {
            if self.is_page(navigation) && page_left(webview) {
                self.refuse_left(webview);
            }
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn download_from_action(
            &self,
            _webview: &WKWebView,
            _action: &WKNavigationAction,
            download: &WKDownload,
        ) {
            unsafe { download.cancel(None) };
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn download_from_response(
            &self,
            _webview: &WKWebView,
            _response: &WKNavigationResponse,
            download: &WKDownload,
        ) {
            unsafe { download.cancel(None) };
        }
    }
);

impl PageCheckDelegate {
    fn new(mtm: MainThreadMarker, ivars: DelegateIvars) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(ivars);
        unsafe { msg_send![super(this), init] }
    }

    /// Keeps the page's own navigation object, so a completion for it can be told from the
    /// window's first blank document.
    fn remember(&self, navigation: Retained<WKNavigation>) {
        *self.ivars().navigation.borrow_mut() = Some(navigation);
    }

    /// True only for the page's own navigation; the blank document Tauri opens the window on is
    /// somebody else's navigation and is ignored.
    fn is_page(&self, navigation: Option<&WKNavigation>) -> bool {
        match (self.ivars().navigation.borrow().as_deref(), navigation) {
            (Some(page), Some(seen)) => std::ptr::eq(page, seen),
            _ => false,
        }
    }

    /// Sends one event, once, and never after the job has answered or run out of time. State is
    /// still written by the callbacks that find a failure; the worker reads it when it decides
    /// whether an image may be taken.
    fn answer(&self, event: Event) {
        let job = &self.ivars().job;
        if job.stopped() {
            return;
        }
        let mut progress = lock_progress(&job.progress);
        if progress.answered {
            return;
        }
        progress.answered = true;
        drop(progress);
        let _ = job.events.send(event);
    }

    /// Records that the page left this machine and stops the load it is showing.
    fn refuse_left(&self, webview: &WKWebView) {
        {
            let mut progress = lock_progress(&self.ivars().job.progress);
            progress.left = true;
        }
        self.answer(Event::Left);
        unsafe { webview.stopLoading() };
    }
}

/// True when the web view's own address has left this machine. Read again on completions because a
/// redirect can be followed at WebKit's own layer before a delegate decision.
fn page_left(webview: &WKWebView) -> bool {
    unsafe { webview.URL() }
        .and_then(|url| url.absoluteString())
        .map(|url| url.to_string())
        .is_some_and(|url| !loopback_text(&url))
}

/// The web view behind a Tauri platform handle, on the main thread.
///
/// # Safety
/// The caller runs on the main thread, from `with_webview`, while Tauri still holds the window and
/// its webview; the returned reference must not outlive that callback.
unsafe fn view(webview: &tauri::webview::PlatformWebview) -> Result<&WKWebView, String> {
    let pointer = webview.inner().cast::<WKWebView>();
    if pointer.is_null() {
        return Err("The page's window could not be prepared.".to_owned());
    }
    Ok(unsafe { &*pointer })
}

/// Puts the navigation delegate and the network guard in place on the window's own thread, and only
/// then requests the page.
fn load(
    webview: &tauri::webview::PlatformWebview,
    url: &url::Url,
    job_id: u64,
    job: &Job,
) -> Result<(), String> {
    if job.stopped() {
        return Err(TIMEOUT.to_owned());
    }
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| "The page's window could not be prepared.".to_owned())?;
    let webview = unsafe { view(webview)? }.retain();
    let delegate = PageCheckDelegate::new(
        mtm,
        DelegateIvars {
            job: job.clone(),
            navigation: RefCell::new(None),
        },
    );
    unsafe {
        webview.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // One image pixel per CSS pixel, whatever the monitor's scaling: the snapshot width is
        // divided by the window's backing scale, and the page must not be zoomed on top of that.
        webview.setPageZoom(1.0);
    }
    guard_and_load(webview, url.clone(), job_id, job.clone(), delegate, mtm)
}

/// Compiles the job's network guard, then adds it and loads the page from WebKit's completion handler.
///
/// The handler is copied by WebKit and called on the main thread. Until it runs, the retained web
/// view and delegate keep both alive; once the load starts, `OPEN` keeps the delegate alive. A guard
/// that cannot be compiled or handed back is the failure, and the page is never loaded without it.
fn guard_and_load(
    webview: Retained<WKWebView>,
    url: url::Url,
    job_id: u64,
    job: Job,
    delegate: Retained<PageCheckDelegate>,
    mtm: MainThreadMarker,
) -> Result<(), String> {
    let store =
        unsafe { WKContentRuleListStore::defaultStore(mtm) }.ok_or_else(|| NO_GUARD.to_owned())?;
    let identifier = NSString::from_str(&format!("orbyn-page-check-{job_id}"));
    let rules = NSString::from_str(BLOCK_OFF_MACHINE);
    let completion = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
        // The job may have answered or run out of time while the guard compiled: nobody reads a
        // page then, and the window may already be going away.
        if job.stopped() {
            return;
        }
        if !error.is_null() || list.is_null() {
            let _ = job.events.send(Event::Failed(NO_GUARD.to_owned()));
            return;
        }
        // SAFETY: WebKit passed a non-null list, valid for this main-thread callback.
        let list = unsafe { &*list };
        // `configuration` is a copy, but its user content controller is the same object the web
        // view uses, so the list reaches the page this callback is about to load.
        unsafe {
            webview
                .configuration()
                .userContentController()
                .addContentRuleList(list);
        }
        if job.console {
            install_console(&webview, mtm);
        }
        if let Err(why) = start_load(&webview, &url, job_id, &job, &delegate) {
            let _ = job.events.send(Event::Failed(why));
        }
    });
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&identifier),
            Some(&rules),
            Some(&*completion),
        );
    }
    Ok(())
}

/// Adds the console recorder as a document-start script for the main frame only, on the web view's
/// own user content controller, so it runs before any script of the page's document. Runs on the
/// main thread, before the page is requested; the script text is the fixed `INSTALL`.
fn install_console(webview: &WKWebView, mtm: MainThreadMarker) {
    let script = unsafe {
        WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            &NSString::from_str(INSTALL),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
        )
    };
    unsafe {
        webview
            .configuration()
            .userContentController()
            .addUserScript(&script);
    }
}

/// The rest of the load, once the web view has its guard: keep the delegate, request the page once,
/// and remember the navigation the delegate judges. Runs on the main thread.
fn start_load(
    webview: &WKWebView,
    url: &url::Url,
    job_id: u64,
    job: &Job,
    delegate: &PageCheckDelegate,
) -> Result<(), String> {
    OPEN.with(|open| {
        open.borrow_mut().insert(job_id, delegate.retain());
    });
    {
        let mut progress = lock_progress(&job.progress);
        if progress.requested {
            return Err("The page's address could not be opened.".to_owned());
        }
        progress.requested = true;
    }
    // The job may have answered while the guard was being compiled: nothing is loaded then, because
    // nobody reads the page.
    if job.stopped() {
        return Err(TIMEOUT.to_owned());
    }
    let address = NSURL::URLWithString(&NSString::from_str(url.as_str()))
        .ok_or_else(|| "The page's address could not be opened.".to_owned())?;
    let request = NSURLRequest::requestWithURL(&address);
    let navigation = unsafe { webview.loadRequest(&request) }
        .ok_or_else(|| "The page's address could not be opened.".to_owned())?;
    delegate.remember(navigation);
    Ok(())
}

/// The snapshot width in points: the viewport's pixel width divided by the window's backing scale,
/// so the PNG comes back at the viewport in pixels (640 points on a 2x window, 1280 on a 1x one).
/// A scale that is missing or unusable is read as 1, and the final size check still decides whether
/// the image is the viewport the check named.
fn snapshot_width(viewport_width: u32, scale: f64) -> f64 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    f64::from(viewport_width) / scale
}

/// The web view's window backing scale, read on the main thread. No window, or a scale that is not
/// finite and positive, falls back to 1; the image size check remains the final word.
fn window_scale(webview: &tauri::webview::PlatformWebview) -> f64 {
    let pointer = webview.ns_window().cast::<NSWindow>();
    if pointer.is_null() {
        return 1.0;
    }
    // SAFETY: `ns_window` gave us the window Tauri still holds for this web view, and this runs on
    // the main thread inside `with_webview`. The pointer is only read here.
    unsafe { &*pointer }.backingScaleFactor()
}

/// Takes one image of the page on the window's own thread. The native call returns at once; its
/// completion handler answers through `answer` whenever WebKit calls it. The job's own thread waits
/// for that answer only until its limit.
fn snapshot(
    webview: &tauri::webview::PlatformWebview,
    viewport: (u32, u32),
    generation: u64,
    job: &Job,
    answer: mpsc::Sender<Result<Vec<u8>, String>>,
) -> Result<(), String> {
    if job.stopped() {
        return Err(TIMEOUT.to_owned());
    }
    {
        let progress = lock_progress(&job.progress);
        if let Some(why) = progress.failure(generation) {
            return Err(why);
        }
    }
    let mtm =
        MainThreadMarker::new().ok_or_else(|| "The page's image could not be taken.".to_owned())?;
    // `snapshotWidth` is in points, while the image the PNG describes is in pixels: divide by the
    // window's backing scale so a Retina window does not return an image twice the viewport.
    let width = snapshot_width(viewport.0, window_scale(webview));
    let webview = unsafe { view(webview)? };
    let configuration = unsafe { WKSnapshotConfiguration::new(mtm) };
    let width = NSNumber::numberWithDouble(width);
    unsafe { configuration.setSnapshotWidth(Some(&width)) };
    let progress = job.progress.clone();
    let ended = job.ended.clone();
    let completion = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        let png = image_png(image, error, generation, &progress, &ended);
        let _ = answer.send(png);
    });
    // Asked once more, immediately before the call: the job may have answered while the
    // configuration was being made.
    if job.stopped() {
        return Err(TIMEOUT.to_owned());
    }
    unsafe {
        webview.takeSnapshotWithConfiguration_completionHandler(Some(&configuration), &completion);
    }
    Ok(())
}

/// What one snapshot completion means, in the plain sentences the job answers with.
fn image_png(
    image: *mut NSImage,
    error: *mut NSError,
    generation: u64,
    progress: &Mutex<Progress>,
    ended: &AtomicBool,
) -> Result<Vec<u8>, String> {
    if ended.load(Ordering::SeqCst) {
        return Err(TIMEOUT.to_owned());
    }
    {
        // The page may have moved on while the surface was being rasterised: the image is then of
        // another document than the status, and the job answers with neither.
        let progress = lock_progress(progress);
        if let Some(why) = progress.failure(generation) {
            return Err(why);
        }
    }
    if !error.is_null() {
        return Err("The page's image could not be taken.".to_owned());
    }
    if image.is_null() {
        return Err("The page's image could not be read.".to_owned());
    }
    let png = unsafe { png_of(&*image)? };
    if png.is_empty() {
        return Err("The page's image could not be read.".to_owned());
    }
    if png.len() > MAX_PNG_BYTES {
        return Err("The page's image was larger than the limit.".to_owned());
    }
    Ok(png)
}

/// The PNG bytes of a snapshot image: the image's TIFF representation is read back as a bitmap
/// representation, and that representation is encoded as PNG.
///
/// # Safety
/// `image` is the non-null image WebKit passed to the completion handler, valid for this call.
unsafe fn png_of(image: &NSImage) -> Result<Vec<u8>, String> {
    let tiff: Retained<NSData> = image
        .TIFFRepresentation()
        .ok_or_else(|| "The page's image could not be read.".to_owned())?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)
        .ok_or_else(|| "The page's image could not be read.".to_owned())?;
    let properties: Retained<NSDictionary<NSBitmapImageRepPropertyKey, AnyObject>> =
        NSDictionary::new();
    let data = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
    }
    .ok_or_else(|| "The page's image could not be read.".to_owned())?;
    Ok(data.to_vec())
}

/// Evaluates one fixed script in the page on the window's own thread. The native call returns at
/// once; its completion handler answers through `answer` on the main thread whenever WebKit calls
/// it. The only value accepted is a string: a script error or any other value is `failed`, never a
/// field the page did not give. The page must still show the navigation whose status is reported,
/// before the call and again when it completes.
fn evaluate(
    webview: &tauri::webview::PlatformWebview,
    script: &str,
    generation: u64,
    failed: &'static str,
    job: &Job,
    answer: mpsc::Sender<Result<String, String>>,
) -> Result<(), String> {
    if job.stopped() {
        return Err(TIMEOUT.to_owned());
    }
    {
        let progress = lock_progress(&job.progress);
        if let Some(why) = progress.failure(generation) {
            return Err(why);
        }
    }
    let webview = unsafe { view(webview)? };
    let script = NSString::from_str(script);
    let progress = job.progress.clone();
    let ended = job.ended.clone();
    let completion = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
        let _ = answer.send(script_text(
            value, error, generation, failed, &progress, &ended,
        ));
    });
    unsafe {
        webview.evaluateJavaScript_completionHandler(&script, Some(&completion));
    }
    Ok(())
}

/// What one script completion means: the string the page's fixed script returned, or one sentence.
fn script_text(
    value: *mut AnyObject,
    error: *mut NSError,
    generation: u64,
    failed: &'static str,
    progress: &Mutex<Progress>,
    ended: &AtomicBool,
) -> Result<String, String> {
    if ended.load(Ordering::SeqCst) {
        return Err(TIMEOUT.to_owned());
    }
    {
        let progress = lock_progress(progress);
        if let Some(why) = progress.failure(generation) {
            return Err(why);
        }
    }
    if !error.is_null() || value.is_null() {
        return Err(failed.to_owned());
    }
    // SAFETY: WebKit passed a non-null object, valid for this main-thread callback.
    let value = unsafe { &*value };
    value
        .downcast_ref::<NSString>()
        .map(|text| text.to_string())
        .ok_or_else(|| failed.to_owned())
}

/// Runs one script on the window's thread and waits for its string only until the job's limit.
fn run_script(
    client: &WebviewWindow,
    script: String,
    generation: u64,
    failed: &'static str,
    job: &Job,
) -> Result<String, String> {
    let (answer, heard) = mpsc::channel::<Result<String, String>>();
    let early = answer.clone();
    let evaluating = job.clone();
    client
        .with_webview(move |webview| {
            if let Err(why) = evaluate(&webview, &script, generation, failed, &evaluating, answer) {
                let _ = early.send(Err(why));
            }
        })
        .map_err(|_| failed.to_owned())?;
    let Some(left) = time_left(job.deadline) else {
        return Err(TIMEOUT.to_owned());
    };
    match heard.recv_timeout(left) {
        Ok(text) => text,
        Err(_) => Err(TIMEOUT.to_owned()),
    }
}

/// The console lines, the measures and the probe the request asked for, all read from the
/// navigation `generation` after the console window has passed. The first failure is the answer.
fn read_page(
    client: &WebviewWindow,
    request: &Request,
    probe: Option<&str>,
    generation: u64,
    job: &Job,
    heard: &mpsc::Receiver<Event>,
) -> Result<PageReads, String> {
    if let Some(window) = request.console_window() {
        let left = time_left(job.deadline).ok_or_else(|| TIMEOUT.to_owned())?;
        // The load already answered, so the delegate sends nothing more: this is a bounded wait. A
        // page that moves on or leaves meanwhile is found by the progress checks around each read.
        let _ = heard.recv_timeout(window.min(left));
        if time_left(job.deadline).is_none() {
            return Err(TIMEOUT.to_owned());
        }
    }
    let mut reads = PageReads::default();
    if request.console_ms.is_some() {
        let json = run_script(client, READ_CONSOLE.to_owned(), generation, NO_CONSOLE, job)?;
        reads.console = Some(parse_console(&json));
    }
    if request.metrics {
        let json = run_script(client, MEASURE.to_owned(), generation, NO_MEASURES, job)?;
        reads.metrics = Some(parse_measures(&json));
    }
    if let Some(text) = probe {
        let json = run_script(client, text.to_owned(), generation, NO_PROBE, job)?;
        let value = parse_probe(&json, MAX_PROBE_RESULT).ok_or_else(|| NO_PROBE.to_owned())?;
        // The wrapper's own marker: the probe threw, so no result was read.
        if value.get("__probe_error").is_some() {
            return Err(NO_PROBE.to_owned());
        }
        reads.probe = Some(value);
    }
    Ok(reads)
}

/// The page reads one job asked for; each is none unless it was asked for.
#[derive(Default)]
struct PageReads {
    console: Option<Vec<String>>,
    metrics: Option<super::PageMeasures>,
    probe: Option<serde_json::Value>,
}

/// Loads `url` in a hidden window and answers with the status its document answered and the PNG of
/// what it shows. The answer is published before the window is torn down, so a finished capture is
/// never turned into the timeout by its own cleanup.
pub(super) fn capture(
    app: &AppHandle,
    url: &url::Url,
    request: &Request,
    deadline: Instant,
    ended: Arc<AtomicBool>,
    answers: &mpsc::Sender<Result<Captured, String>>,
) {
    let (events, heard) = mpsc::channel::<Event>();
    let (images, taken) = mpsc::channel::<Result<Vec<u8>, String>>();
    let state = Arc::new(Mutex::new(Progress::default()));
    let job_id = NEXT_JOB.fetch_add(1, Ordering::Relaxed);
    let mut window = CheckWindow::new(app, job_id);
    let outcome = (|| -> Result<Captured, String> {
        if stopped(deadline, &ended) {
            return Err(TIMEOUT.to_owned());
        }
        // The probe is wrapped before any window exists: one that is over the limit never opens a page.
        let probe = request.probe.as_deref().map(wrap_probe).transpose()?;
        let start = url::Url::parse(START)
            .map_err(|_| "The page's window could not be opened.".to_owned())?;
        // Never build beside a window that is still closing (see `Teardowns`).
        if !TEARDOWNS.settle(deadline) {
            return Err(TIMEOUT.to_owned());
        }
        let built = WebviewWindowBuilder::new(
            app,
            window_label(&request.request_id),
            WebviewUrl::External(start),
        )
        .title("Page check")
        .inner_size(f64::from(request.viewport.0), f64::from(request.viewport.1))
        // Hidden and never focused, and kept out of the window state the app saves (`main.rs`
        // filters this label prefix): a restore would end in `show()` and `set_focus()`.
        .visible(false)
        .focused(false)
        .decorations(false)
        // A fresh non-persistent WKWebsiteDataStore per webview, released with it: no cookie,
        // cache or storage reaches the next job.
        .incognito(true)
        .build()
        .map_err(|_| "The page's window could not be opened.".to_owned())?;
        let client = window.hold(built);
        // `build()` can outlast the limit, and nobody reads a page once the job has answered.
        if stopped(deadline, &ended) {
            return Err(TIMEOUT.to_owned());
        }
        let job = Job {
            deadline,
            ended: ended.clone(),
            events,
            progress: state,
            console: request.console_ms.is_some(),
        };
        let loading = job.clone();
        let requested = url.clone();
        client
            .with_webview(move |webview| {
                if let Err(why) = load(&webview, &requested, job_id, &loading) {
                    let _ = loading.events.send(Event::Failed(why));
                }
            })
            .map_err(|_| "The page's window could not be prepared.".to_owned())?;
        let Some(left) = time_left(deadline) else {
            return Err(TIMEOUT.to_owned());
        };
        let (status, generation) = match heard.recv_timeout(left) {
            Ok(Event::Loaded { status, generation }) => (status, generation),
            Ok(Event::Left) => return Err(LEFT.to_owned()),
            Ok(Event::Moved) => return Err(MOVED.to_owned()),
            Ok(Event::Failed(why)) => return Err(why),
            Err(_) => return Err(TIMEOUT.to_owned()),
        };
        // The image is taken at the load, as before, and only when the job asked for one.
        let png = if request.screenshot {
            let taking = job.clone();
            let viewport = request.viewport;
            let failed = images.clone();
            client
                .with_webview(move |webview| {
                    if let Err(why) = snapshot(&webview, viewport, generation, &taking, images) {
                        // The job's thread is waiting on this channel for the image, not on the
                        // load events: a refusal found while the image was being prepared goes there.
                        let _ = failed.send(Err(why));
                    }
                })
                .map_err(|_| "The page's image could not be taken.".to_owned())?;
            let Some(left) = time_left(deadline) else {
                return Err(TIMEOUT.to_owned());
            };
            let png = match taken.recv_timeout(left) {
                Ok(png) => png?,
                Err(_) => return Err(TIMEOUT.to_owned()),
            };
            // A frame, or the page, may have tried to leave while the image was being taken; the
            // same state also says whether the document is still the one whose status is reported.
            {
                let progress = lock_progress(&job.progress);
                if let Some(why) = progress.failure(generation) {
                    return Err(why);
                }
            }
            Some(capture_png(png, request.viewport)?)
        } else {
            None
        };
        // The console, measures and probe are read from the same navigation as the status, and the
        // page is judged again after them: a second navigation or a way off this machine while the
        // scripts ran is the job's failure, never a read of another document.
        let reads = read_page(&client, request, probe.as_deref(), generation, &job, &heard)?;
        {
            let progress = lock_progress(&job.progress);
            if let Some(why) = progress.failure(generation) {
                return Err(why);
            }
        }
        Ok(Captured {
            status,
            png,
            console: reads.console,
            metrics: reads.metrics,
            probe: reads.probe,
        })
    })();
    let _ = answers.send(outcome);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn url(text: &str) -> url::Url {
        url::Url::parse(text).unwrap()
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.push(0);
        bytes
    }

    /// A job whose page's address was requested but whose first navigation has not started.
    fn requested() -> Progress {
        Progress {
            requested: true,
            ..Default::default()
        }
    }

    /// A job loading the page's first main-frame navigation.
    fn page() -> Progress {
        Progress {
            requested: true,
            started: true,
            generation: 1,
            ..Default::default()
        }
    }

    #[test]
    fn only_plain_http_on_this_machine_is_a_navigation() {
        assert!(loopback_text("http://127.0.0.1:5173/"));
        assert!(loopback_text("http://127.0.0.1/"));
        // `is_loopback` accepts the whole 127.0.0.0/8 block, not just one address.
        assert!(loopback_text("http://127.5.5.5:1/"));
        assert!(loopback_text("http://localhost:8080/page"));
        assert!(loopback_text("http://localhost/"));
        assert!(loopback_text("http://[::1]:9/"));
        assert!(loopback_text("http://[::1]/"));
        assert!(!loopback_text("https://127.0.0.1:443/"));
        assert!(!loopback_text("http://127.0.0.1.example.com/"));
        // User info before an `@` names a different host, however loopback it looks.
        assert!(!loopback_text("http://127.0.0.1:80@evil.com/"));
        assert!(!loopback_text("http://localhost:80@evil.com/"));
        assert!(!loopback_text("http://localhostx/"));
        assert!(!loopback_text("https://example.com/"));
        assert!(!loopback_text("http://10.0.0.1/"));
        assert!(!loopback_text("file:///etc/passwd"));
        assert!(!loopback_text("about:blank"));
        assert!(!loopback_text(""));
    }

    #[test]
    fn the_network_guard_blocks_everything_but_loopback() {
        // WebKit's URL-filter parser rejects disjunction, so the three loopback host families are
        // three rules, not one alternation. A `|` here would make the whole list fail to compile,
        // and every job would fail closed.
        assert!(!BLOCK_OFF_MACHINE.contains('|'));
        // The JSON is compiled by WebKit, so its shape and order are what the rules are: first a
        // block for every request, then the loopback and local-blob exceptions that ignore it.
        // Without the `regex` crate as a dependency the filter's matching itself cannot run here;
        // the host policy it mirrors is covered by `only_plain_http_on_this_machine_is_a_navigation`.
        let rules: serde_json::Value = serde_json::from_str(BLOCK_OFF_MACHINE).unwrap();
        let rules = rules.as_array().unwrap();
        assert_eq!(rules.len(), 5);
        assert_eq!(rules[0]["trigger"]["url-filter"], ".*");
        assert_eq!(rules[0]["action"]["type"], "block");
        let filters = [
            r"^https?://127\.[0-9]+\.[0-9]+\.[0-9]+(:[0-9]+)?([/?#].*)?$",
            r"^https?://localhost(:[0-9]+)?([/?#].*)?$",
            r"^https?://\[::1\](:[0-9]+)?([/?#].*)?$",
            r"^blob:",
        ];
        for (rule, filter) in rules[1..].iter().zip(filters) {
            assert_eq!(rule["trigger"]["url-filter"].as_str(), Some(filter));
            assert_eq!(
                rule["action"]["type"].as_str(),
                Some("ignore-previous-rules")
            );
        }
        // Each rule is one trigger and one action, and the block comes before the exceptions.
        for rule in rules {
            let rule = rule.as_object().unwrap();
            assert_eq!(rule.len(), 2);
            assert!(rule.contains_key("trigger") && rule.contains_key("action"));
        }
    }

    #[test]
    fn a_redirect_is_judged_by_where_it_goes_not_where_it_started() {
        let from = Some("http://127.0.0.1:5173/start");
        assert_eq!(
            redirect_target(from, "/next"),
            Some(url("http://127.0.0.1:5173/next"))
        );
        assert!(redirect_allowed(from, "next"));
        assert!(redirect_allowed(Some("http://localhost:8080/"), "/x"));
        // An absolute or protocol-relative redirect off this machine is refused, as is a scheme
        // the check never loads.
        assert!(!redirect_allowed(from, "https://example.com/landing"));
        assert!(!redirect_allowed(from, "//example.com/landing"));
        assert!(!redirect_allowed(from, "https://127.0.0.1:443/"));
        assert!(!redirect_allowed(from, "file:///etc/passwd"));
        // A redirect with nowhere to resolve, or a base that is not a URL, has no allowed target.
        assert!(!redirect_allowed(None, "/next"));
        assert!(!redirect_allowed(Some("not a url"), "/next"));
    }

    #[test]
    fn the_first_page_navigation_is_the_only_one_the_report_can_use() {
        let mut progress = Progress::default();
        // The window's own blank document is allowed, and is not the page.
        assert_eq!(
            decide_action(Some(START), true, false, false, &mut progress),
            ActionDecision::Allow
        );
        assert!(!progress.started);
        assert!(!progress.requested);
        // The page is requested, and the window's own blank document may still be finishing: it is
        // allowed and is not counted as the page's navigation.
        progress.requested = true;
        assert_eq!(
            decide_action(Some(START), true, false, false, &mut progress),
            ActionDecision::Allow
        );
        assert!(!progress.started);
        // The page's first main-frame navigation is allowed.
        assert_eq!(
            decide_action(
                Some("http://127.0.0.1:5173/"),
                true,
                false,
                false,
                &mut progress
            ),
            ActionDecision::Allow
        );
        assert!(progress.started);
        assert_eq!(progress.generation, 1);
        // The load completes for that generation.
        progress.status = Some(404);
        progress.loaded = Some(1);
        assert_eq!(progress.failure(1), None);
        // A second main-frame navigation before the image moves the page off that document.
        assert_eq!(
            decide_action(
                Some("http://127.0.0.1:5173/again"),
                true,
                false,
                false,
                &mut progress
            ),
            ActionDecision::Moved
        );
        assert!(progress.moved);
        assert_eq!(progress.generation, 2);
        assert_eq!(progress.failure(1), Some(MOVED.to_owned()));
        assert_eq!(progress.failure(2), Some(MOVED.to_owned()));
    }

    #[test]
    fn a_server_redirect_of_the_first_navigation_is_the_same_document() {
        let mut progress = page();
        // The redirect's 3xx was allowed without a status, so no response was accepted yet.
        assert_eq!(
            decide_action(
                Some("http://127.0.0.1:5173/next"),
                true,
                false,
                false,
                &mut progress
            ),
            ActionDecision::Allow
        );
        assert!(progress.started && !progress.moved && !progress.left);
        assert_eq!(progress.generation, 1);
        assert_eq!(progress.status, None);
        // A navigation after a response was accepted is a new document.
        progress.status = Some(200);
        assert_eq!(
            decide_action(
                Some("http://127.0.0.1:5173/again"),
                true,
                false,
                false,
                &mut progress
            ),
            ActionDecision::Moved
        );
        assert!(progress.moved);
        // A redirect off this machine is still a refusal.
        let mut progress = page();
        assert_eq!(
            decide_action(
                Some("https://example.com/landing"),
                true,
                false,
                false,
                &mut progress
            ),
            ActionDecision::Left
        );
        assert!(progress.left && !progress.moved);
    }

    #[test]
    fn an_attachment_is_a_download_and_never_a_page_status() {
        let mut progress = page();
        assert_eq!(
            decide_response(
                true,
                true,
                Some("http://127.0.0.1:5173/report"),
                Some(200),
                None,
                true,
                &mut progress,
            ),
            ResponseDecision::Failed(DOWNLOAD.to_owned())
        );
        assert_eq!(progress.status, None);
        assert_eq!(
            decide_response(
                false,
                true,
                Some("http://127.0.0.1:5173/report"),
                Some(200),
                None,
                true,
                &mut progress,
            ),
            ResponseDecision::Cancel
        );
        // Without the header the same response is the page's answer.
        assert_eq!(
            decide_response(
                true,
                true,
                Some("http://127.0.0.1:5173/report"),
                Some(200),
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Allow
        );
        assert_eq!(progress.status, Some(200));
    }

    #[test]
    fn a_navigation_off_this_machine_is_refused_for_the_page_and_every_frame() {
        let mut progress = requested();
        // The page itself.
        assert_eq!(
            decide_action(
                Some("https://example.com/"),
                true,
                false,
                false,
                &mut progress
            ),
            ActionDecision::Left
        );
        assert!(progress.left);
        // A child frame asks the same question.
        let mut progress = page();
        assert_eq!(
            decide_action(
                Some("http://127.0.0.1.example.com/frame"),
                false,
                false,
                false,
                &mut progress
            ),
            ActionDecision::Left
        );
        assert!(progress.left);
        // A frame that stays on this machine may load, and does not count as the page's own
        // navigation.
        let mut progress = page();
        assert_eq!(
            decide_action(
                Some("http://127.0.0.1:5173/frame"),
                false,
                false,
                false,
                &mut progress
            ),
            ActionDecision::Allow
        );
        assert_eq!(progress.generation, 1);
        // Once the page has started, a move to the window's blank document is no longer the
        // window's own: it leaves the machine and has no image.
        let mut progress = page();
        assert_eq!(
            decide_action(Some(START), true, false, false, &mut progress),
            ActionDecision::Left
        );
        assert!(progress.left);
    }

    #[test]
    fn downloads_and_new_windows_are_cancelled_without_blaming_the_page() {
        let mut progress = requested();
        assert_eq!(
            decide_action(
                Some("http://127.0.0.1:5173/report.csv"),
                false,
                false,
                true,
                &mut progress
            ),
            ActionDecision::Cancel
        );
        assert!(!progress.left && !progress.moved);
        let mut progress = requested();
        assert_eq!(
            decide_action(
                Some("http://127.0.0.1:5173/"),
                false,
                true,
                false,
                &mut progress
            ),
            ActionDecision::Cancel
        );
        assert!(!progress.left && !progress.moved);
        // A new window that names someone else's host is still a navigation that leaves.
        let mut progress = requested();
        assert_eq!(
            decide_action(
                Some("https://example.com/"),
                false,
                true,
                false,
                &mut progress
            ),
            ActionDecision::Left
        );
    }

    #[test]
    fn a_refused_page_still_carries_its_status() {
        let mut progress = page();
        // 404 is the page's answer: it is allowed, recorded, and the image is still wanted.
        assert_eq!(
            decide_response(
                true,
                true,
                Some("http://127.0.0.1:5173/missing"),
                Some(404),
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Allow
        );
        assert_eq!(progress.status, Some(404));
        // 500 is the same kind of answer.
        assert_eq!(
            decide_response(
                true,
                true,
                Some("http://127.0.0.1:5173/error"),
                Some(500),
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Allow
        );
        assert_eq!(progress.status, Some(500));
    }

    #[test]
    fn a_status_that_is_not_http_is_a_failure_and_never_a_status() {
        let mut progress = page();
        assert_eq!(
            decide_response(
                true,
                true,
                Some("http://127.0.0.1:5173/"),
                None,
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Failed(NO_STATUS.to_owned())
        );
        assert_eq!(progress.status, None);
        assert_eq!(
            decide_response(
                true,
                true,
                Some("http://127.0.0.1:5173/"),
                Some(0),
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Failed(NO_STATUS.to_owned())
        );
        assert_eq!(
            decide_response(
                true,
                true,
                Some("http://127.0.0.1:5173/"),
                Some(600),
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Failed(NO_STATUS.to_owned())
        );
        assert_eq!(http_status(200), Ok(200));
        assert_eq!(http_status(404), Ok(404));
        assert_eq!(http_status(99), Err(NO_STATUS.to_owned()));
        assert_eq!(http_status(1000), Err(NO_STATUS.to_owned()));
    }

    #[test]
    fn a_redirect_off_this_machine_is_refused_in_the_response_decision() {
        let mut progress = page();
        // A loopback redirect is allowed, and its 3xx is not the page's answer.
        assert_eq!(
            decide_response(
                true,
                true,
                Some("http://127.0.0.1:5173/start"),
                Some(302),
                Some("/next"),
                false,
                &mut progress,
            ),
            ResponseDecision::Allow
        );
        assert_eq!(progress.status, None);
        // The same 302 to another machine is the refusal, not a status.
        let mut progress = page();
        assert_eq!(
            decide_response(
                true,
                true,
                Some("http://127.0.0.1:5173/start"),
                Some(302),
                Some("https://example.com/landing"),
                false,
                &mut progress,
            ),
            ResponseDecision::Left
        );
        assert!(progress.left);
        assert_eq!(progress.failure(1), Some(LEFT.to_owned()));
        // The redirect rule is decided before a response that cannot be shown: an off-machine
        // redirect is the refusal, not a download.
        let mut progress = page();
        assert_eq!(
            decide_response(
                true,
                false,
                Some("http://127.0.0.1:5173/start"),
                Some(302),
                Some("https://example.com/landing"),
                false,
                &mut progress,
            ),
            ResponseDecision::Left
        );
        assert!(progress.left);
        // The same response redirecting on this machine is left to the next response, which is
        // where the page's status and image come from.
        let mut progress = page();
        assert_eq!(
            decide_response(
                true,
                false,
                Some("http://127.0.0.1:5173/start"),
                Some(302),
                Some("/next"),
                false,
                &mut progress,
            ),
            ResponseDecision::Allow
        );
        assert_eq!(progress.status, None);
        // A response whose own address is off this machine is refused even before its redirect.
        let mut progress = page();
        assert_eq!(
            decide_response(
                true,
                true,
                Some("https://example.com/"),
                Some(200),
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Left
        );
        assert!(progress.left);
    }

    #[test]
    fn a_frame_response_is_not_the_page_status_and_a_download_is_not_a_page() {
        let mut progress = Progress {
            status: Some(200),
            ..page()
        };
        // A child frame's 404 says nothing about the page's own document.
        assert_eq!(
            decide_response(
                false,
                true,
                Some("http://127.0.0.1:5173/frame"),
                Some(404),
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Allow
        );
        assert_eq!(progress.status, Some(200));
        // A main-frame download is cancelled and named, never captured as a page.
        assert_eq!(
            decide_response(
                true,
                false,
                Some("http://127.0.0.1:5173/file.zip"),
                Some(200),
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Failed(DOWNLOAD.to_owned())
        );
        // A child frame that cannot be shown is simply cancelled.
        assert_eq!(
            decide_response(
                false,
                false,
                Some("http://127.0.0.1:5173/file.zip"),
                Some(200),
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Cancel
        );
    }

    #[test]
    fn a_page_that_moved_on_has_no_status_or_image_to_report() {
        let mut progress = Progress {
            generation: 2,
            moved: true,
            status: Some(200),
            ..page()
        };
        assert_eq!(
            decide_response(
                true,
                true,
                Some("http://127.0.0.1:5173/again"),
                Some(200),
                None,
                false,
                &mut progress,
            ),
            ResponseDecision::Cancel
        );
        assert_eq!(progress.failure(1), Some(MOVED.to_owned()));
        assert_eq!(progress.failure(2), Some(MOVED.to_owned()));
    }

    #[test]
    fn a_capture_is_kept_whole_and_only_at_the_viewport() {
        let image = png(1280, 800);
        assert_eq!(
            checked_capture(image.clone(), (1280, 800), image.len()),
            Ok(image.clone())
        );
        // One byte over the cap is refused whole, never handed on in part.
        assert_eq!(
            checked_capture(image.clone(), (1280, 800), image.len() - 1),
            Err("The page's image was larger than the limit.".to_owned())
        );
        // An empty or non-PNG capture is not an image.
        assert_eq!(
            checked_capture(Vec::new(), (1280, 800), MAX_PNG_BYTES),
            Err("The page's image could not be read.".to_owned())
        );
        assert_eq!(
            checked_capture(b"not a png".to_vec(), (1280, 800), MAX_PNG_BYTES),
            Err("The page's image was not a PNG.".to_owned())
        );
        // An image of another size is refused rather than kept as evidence for this viewport.
        assert_eq!(
            checked_capture(png(640, 400), (1280, 800), MAX_PNG_BYTES),
            Err("The page was captured at 640x400 instead of 1280x800.".to_owned())
        );
    }

    #[test]
    fn the_snapshot_is_requested_in_points_at_the_window_scale() {
        // `snapshotWidth` is points; the PNG is pixels. The Retina 2x window is the case that
        // exposed the difference: half the points give the viewport's own pixels.
        assert_eq!(snapshot_width(1280, 1.0), 1280.0);
        assert_eq!(snapshot_width(1280, 2.0), 640.0);
        assert_eq!(snapshot_width(1280, 3.0), 1280.0 / 3.0);
        assert_eq!(snapshot_width(1280, 1.5), 1280.0 / 1.5);
        // No usable scale falls back to 1; the exact-viewport check still refuses a wrong image.
        for bad in [
            0.0,
            -0.0,
            -1.0,
            -2.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert_eq!(snapshot_width(1280, bad), 1280.0, "{bad}");
        }
    }

    #[test]
    fn a_job_that_has_answered_or_run_out_loads_nothing_and_takes_no_image() {
        // The decision both queued callbacks make for themselves, because the answer is made on
        // another thread while they wait for the main one.
        assert!(!stopped(
            Instant::now() + Duration::from_secs(5),
            &AtomicBool::new(false)
        ));
        assert!(stopped(
            Instant::now() + Duration::from_secs(5),
            &AtomicBool::new(true)
        ));
        assert!(stopped(
            Instant::now() - Duration::from_millis(1),
            &AtomicBool::new(false)
        ));
    }

    #[test]
    fn a_navigation_failure_says_what_happened_without_the_native_error() {
        assert_eq!(
            failure(-1004),
            "The page could not be loaded: nothing answered at that address."
        );
        assert_eq!(
            failure(-1001),
            "The page could not be loaded: it took too long."
        );
        assert_ne!(failure(-1003), failure(-1005));
        assert_eq!(
            failure(-999),
            "The page could not be loaded: the browser stopped the navigation."
        );
        // No native domain, code number or error object ever reaches a person.
        for code in [-1001, -1003, -1004, -1005, -1009, -999, 1, 0] {
            let why = failure(code);
            assert!(why.starts_with("The page could not be loaded: "), "{why}");
            assert!(why.ends_with('.'), "{why}");
            assert!(!why.contains('-'), "{why}");
        }
    }
}
