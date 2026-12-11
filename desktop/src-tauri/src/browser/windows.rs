//! Windows: one hidden WebView2 window per job, captured with the runtime's own `CapturePreview`.
//! The job gets a profile folder of its own and a rasterisation scale of one, so the image is
//! exactly the viewport the check named. The window is destroyed before the folder is removed, and
//! the job keeps its environment alive until the runtime reports that its browser process has gone:
//! the exit is raised only while an environment exists, and the folder's files are only free once it
//! has been raised. The answer leaves before that teardown starts, so a finished image is never
//! turned into the timeout by its own cleanup. A job that has to answer before that - the answer is
//! the job's limit's, and window creation can outlast it - leaves the folder to the sweeps that
//! later image jobs and still-registered exit callbacks make; an exit nothing is registered for
//! sweeps nothing.
//!
//! The window opens on a document of its own and the page's address is requested only once the
//! navigation guards exist, so neither the page nor a child frame it creates can load before it is
//! held to the loopback rule. Every navigation is judged by the same rule as the address itself,
//! child frames included: WebView2 raises `FrameNavigationStarting` for a frame navigation, and the
//! page's own `NavigationStarting` never sees one.
//!
//! A check reads one document into an image and writes nothing, so every download the page asks for
//! is cancelled before the runtime takes it anywhere. The status and the image are of the one
//! navigation: the image is kept only while the page still shows the navigation the status came
//! from, so a page that moves on between its load and its capture answers with neither. A move to
//! the job's blank document is a move on too: it withdraws the load the status came from.
//!
//! A page's script dialogs never wait on a window nobody is looking at: the runtime's default
//! dialogs are turned off, so the runtime raises the dialog event instead of showing one, and every
//! dialog it raises is accepted as it opens. `alert`, `confirm`, `prompt` and a `beforeunload`
//! prompt therefore complete at once and cannot spend the job's limit.
//!
//! A job may also ask for the page's console errors, its measures and a probe, and this build
//! serves all three (`Caps` says so in every answer). Console errors are recorded by one fixed
//! script registered with `AddScriptToExecuteOnDocumentCreated` before the page's address is
//! requested; the runtime applies it to the page's documents and to its child frames, each of which
//! keeps a list of its own, and only the page's own is read. After the load, and after the image
//! when one was asked for, the job listens for the console window the request named (never past its
//! own limit), then runs the fixed read, measure and probe scripts with `ExecuteScript` in the
//! navigation whose status it reports; a page that moved on first answers with the usual
//! "navigated again" sentence. The runtime hands each script result back as a JSON string literal
//! around the script's own JSON string: that one layer is decoded here, and the page's own parsers
//! take over. A script that fails, or returns anything but a string, answers with a fixed sentence
//! and no page text. No page text crosses back beyond those fixed scripts' results.
//!
//! Status: served, built, not observed on Windows. The image, console, measures and probe paths are
//! all routed here (`served_caps` in `mod.rs` declares them), but the code was written by reading
//! the `wry` sources' use of the same `webview2-com` calls and has never been compiled or run on
//! Windows, so its behaviour in a real WebView2 is unproven until it is. Only its pure logic (the
//! decoding, the replies and the waiting rules) is tested, and on any OS.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::webview::DownloadEvent;
use tauri::{AppHandle, WebviewUrl, WebviewWindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, COREWEBVIEW2_WEB_ERROR_STATUS,
    COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT, COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED,
    COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE, COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT,
    COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN, ICoreWebView2, ICoreWebView2Controller3,
    ICoreWebView2Environment5, ICoreWebView2NavigationCompletedEventArgs,
    ICoreWebView2NavigationCompletedEventArgs2, ICoreWebView2NavigationStartingEventArgs,
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, BrowserProcessExitedEventHandler,
    CapturePreviewCompletedHandler, ExecuteScriptCompletedHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, ScriptDialogOpeningEventHandler,
};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{
    CoTaskMemFree, IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{HSTRING, Interface as _, PWSTR};

use super::page_js::{
    INSTALL, MAX_PROBE_TEXT_BYTES, MEASURE, READ_CONSOLE, parse_console, parse_measures,
    parse_probe, wrap_probe,
};
use super::{
    Captured, MAX_PNG_BYTES, PageMeasures, Request, TIMEOUT, checked_png, is_loopback, png_size,
    profile_dir, time_left, window_label,
};

/// What a job says when the page's console could not be read.
const CONSOLE_FAILED: &str = "The page's console could not be read.";
/// What a job says when the page could not be measured.
const MEASURES_FAILED: &str = "The page could not be measured.";
/// What a job says when the probe could not run, or was refused for its size.
const PROBE_FAILED: &str = "The page probe could not run.";

/// The time the job keeps back from its limit for reading the page after the console window, so a
/// window as long as the limit cannot leave the read with nothing.
const READ_MARGIN: Duration = Duration::from_millis(500);

/// The document the job's window opens on: no host, no network, and the only navigation that is not
/// the page's own.
const START: &str = "about:blank";

/// What a job says when it was stopped because a navigation, or a frame's, left this machine.
const LEFT: &str = "The page tried to leave this machine.";

/// What a job says when the page navigated again after the load it reports and before its image:
/// the image would show a document the status does not belong to.
const MOVED: &str = "The page navigated again before its image could be taken.";

/// What the page's window reports while the job runs.
enum Event {
    /// The page's own document finished loading: a completed HTTP response, whatever it answered.
    /// The number is that navigation's own, so the image can be shown to be of the same document.
    Loaded { status: u16, navigation: u64 },
    /// The page, or one of its child frames, tried to go somewhere that is not this machine.
    Left,
    /// The browser could not load the page: a navigation failure rather than a status.
    Failed(String),
}

/// Every download the page asks for is refused, so nothing a page does can write a file out of a
/// check. The handler's answer is `false` to cancel: `DownloadEvent::Requested` is exactly what must
/// not happen, so the download is cancelled before the runtime takes it anywhere. A `Finished` event
/// can only follow a download that was allowed, and answers `true` because it cancels nothing.
fn refuse_download(event: DownloadEvent<'_>) -> bool {
    !matches!(event, DownloadEvent::Requested { .. })
}

/// Loads `url` in a hidden window and answers with the status its document answered and the PNG of
/// what it shows.
///
/// The answer is published here, while the window and the folder are still held, rather than
/// returned to be published after them: `Folder::drop` may spend the rest of the job's limit
/// waiting for the browser process to release the folder, and a finished capture must not be turned
/// into the timeout by that wait.
pub(super) fn capture(
    app: &AppHandle,
    url: &url::Url,
    request: &Request,
    deadline: Instant,
    ended: Arc<AtomicBool>,
    answers: &mpsc::Sender<Result<Captured, String>>,
) {
    // A probe over the limit is refused before any window exists.
    let wanted = match Wanted::of(request) {
        Ok(wanted) => wanted,
        Err(why) => {
            let _ = answers.send(Err(why));
            return;
        }
    };
    let profile = profile_dir(&request.request_id);
    // A folder an earlier job could not remove yet may be free by now. The sweep is work for other
    // jobs, and it takes time this one cannot bound: a job whose answer has gone, or whose limit
    // passed, while it ran creates a window for nobody, so it is asked again after the sweep and
    // before the window exists. The answer it would have given is the timeout it already gave.
    if !may_open(deadline, &ended, sweep_pending) {
        let _ = answers.send(Err(TIMEOUT.to_owned()));
        return;
    }
    let (exited, browser_gone) = mpsc::channel::<()>();
    // Declared before the window and the folder, so it is given back after both: the window goes
    // first, then the folder waits for the browser process to exit, and only then is the
    // environment reference the exit event needs released.
    let watching = Watching::new(app);
    let _folder = Folder::new(profile.clone(), browser_gone, deadline);
    // Everything the job does runs inside this one scope, and the answer leaves it first: the
    // window is destroyed as the scope ends - a destroy with nothing waited on - and only the
    // folder's own wait can spend the rest of the limit, and it starts after the answer has gone.
    let outcome = (|| -> Result<Captured, String> {
        std::fs::create_dir_all(&profile)
            .map_err(|error| format!("The page's profile folder could not be made: {error}."))?;
        let (events, heard) = mpsc::channel::<Event>();
        // The id of the page's own latest navigation: written by its guard on the window's thread and
        // read by the capture on that same thread, so the image can be proved to be of that navigation.
        // A navigation to the job's blank document records nothing, so a blank load proves nothing.
        let latest: Arc<Mutex<Option<u64>>> = Arc::new(Mutex::new(None));
        // The profile folder is made by now, and `build()` is the one call that cannot be taken
        // back: the job asks once more, immediately before it, so a job abandoned while the folder
        // and the window's own arguments were being made creates no window.
        if stopped(deadline, &ended) {
            return Err(TIMEOUT.to_owned());
        }
        // The window opens on its own document: the guards below must exist before the first request for
        // the page leaves, or a frame in the first document could start loading unchecked.
        let window = WebviewWindowBuilder::new(
            app,
            window_label(&request.request_id),
            WebviewUrl::External(
                url::Url::parse(START)
                    .map_err(|error| format!("The page's window failed: {error}."))?,
            ),
        )
        .title("Page check")
        .inner_size(f64::from(request.viewport.0), f64::from(request.viewport.1))
        // Hidden and never focused, and kept out of the window state the app saves (`main.rs` filters
        // this label prefix): a restore would end in `show()` and `set_focus()` over the user's work.
        .visible(false)
        .focused(false)
        .decorations(false)
        .skip_taskbar(true)
        // Nothing the page stored survives the job, and a second job never sees the first one's.
        .incognito(true)
        .data_directory(profile)
        // A check reads one document into an image and writes nothing, so every download the page asks
        // for is cancelled here, before any file exists to cancel.
        .on_download(|_webview, event| refuse_download(event))
        .build()
        .map_err(|error| format!("The page's window could not be opened: {error}."))?;
        let _window = Window(window);
        // `build()` is the one call in this job that can outlast its limit: it waits for the runtime to
        // hand back a controller, and waits with no timeout of its own. The job may have answered while
        // it waited, and nobody reads a page then: the window and the folder go now, without one.
        if ended.load(Ordering::SeqCst) {
            return Err(TIMEOUT.to_owned());
        }

        let Some(left) = time_left(deadline) else {
            return Err(TIMEOUT.to_owned());
        };
        // The guards and the page's address both go to the thread that owns the window, in that order.
        let started = events.clone();
        let process = exited.clone();
        let requested = url.clone();
        let guarded = latest.clone();
        let viewport = request.viewport;
        let recording = wanted.console.is_some();
        // The queued callback runs whenever the window's thread is free, so it decides again
        // whether a load is still wanted.
        let watched_by_start = ended.clone();
        // Names the registration the window's thread makes. The reference itself never leaves that
        // thread; the job keeps only the name, and gives it back once the folder has had its wait.
        let (job, closed) = watching.claim();
        _window
            .0
            .with_webview(move |webview| {
                if let Err(why) = start(PageStart {
                    webview: &webview,
                    url: &requested,
                    viewport,
                    deadline,
                    ended: watched_by_start,
                    events: started.clone(),
                    process,
                    job,
                    closed,
                    latest: guarded,
                    record_console: recording,
                }) {
                    let _ = started.send(Event::Failed(why));
                }
            })
            .map_err(|error| format!("The page's window could not be prepared: {error}."))?;
        // Only the exit handler keeps a sender now: a job whose exit could not be registered waits on a
        // disconnected channel and gives its folder back at once, instead of waiting out its limit for a
        // signal that cannot come.
        drop(exited);

        let (status, navigation) = match heard.recv_timeout(left) {
            Ok(Event::Loaded { status, navigation }) => (status, navigation),
            Ok(Event::Left) => return Err(LEFT.to_owned()),
            Ok(Event::Failed(why)) => return Err(why),
            Err(_) => return Err(TIMEOUT.to_owned()),
        };
        let Some(left) = time_left(deadline) else {
            return Err(TIMEOUT.to_owned());
        };
        // Only a job that asked for the image takes one; the others are read in this same window.
        let png = if request.screenshot {
            let (images, taken) = mpsc::channel::<Result<Vec<u8>, String>>();
            let failed = images.clone();
            // The same reason as the load's: the capture is queued behind whatever the window's thread
            // is doing, and decides again when it runs whether an image is still wanted.
            let watched_by_take = ended.clone();
            let proving = latest.clone();
            _window
                .0
                .with_webview(move |webview| {
                    if let Err(why) = take(
                        &webview,
                        viewport,
                        navigation,
                        proving,
                        deadline,
                        watched_by_take,
                        images,
                    ) {
                        let _ = failed.send(Err(why));
                    }
                })
                .map_err(|error| format!("The page's image could not be taken: {error}."))?;
            let png = taken.recv_timeout(left).map_err(|_| TIMEOUT.to_owned())??;
            let png = checked_png(png, MAX_PNG_BYTES)?;
            let size = png_size(&png);
            if size != Some(request.viewport) {
                return Err(format!(
                    "The page was captured at {}x{} instead of {}x{}.",
                    size.map_or(0, |size| size.0),
                    size.map_or(0, |size| size.1),
                    request.viewport.0,
                    request.viewport.1,
                ));
            }
            Some(png)
        } else {
            None
        };
        // The console window, the measures and the probe are read from the navigation that gave the
        // status, after its image when there is one. A page that left this machine while it listened
        // is refused for it.
        let (console_errors, metrics, probe) = if wanted.any() {
            listen(&heard, wanted.console, deadline)?;
            read_page(&_window.0, &wanted, navigation, &latest, deadline, &ended)?
        } else {
            (None, None, None)
        };
        // A frame, or the page, may have run into its guard while the image was being taken: a page that
        // tried to leave this machine is refused for it, whatever the load and the image say.
        if left_among(heard.try_iter()) {
            return Err(LEFT.to_owned());
        }
        Ok(Captured {
            status,
            png,
            console: console_errors,
            metrics,
            probe,
        })
    })();
    let _ = answers.send(outcome);
}

/// One page's job context, handed to the window's own thread as one value: the webview to guard, the
/// address to ask it for, the limit, the channels the guards answer on and the job's own names.
struct PageStart<'a> {
    webview: &'a tauri::webview::PlatformWebview,
    url: &'a url::Url,
    viewport: (u32, u32),
    deadline: Instant,
    ended: Arc<AtomicBool>,
    events: mpsc::Sender<Event>,
    process: mpsc::Sender<()>,
    job: u64,
    closed: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<u64>>>,
    record_console: bool,
}

/// Puts the guards and the page's own area in place on the window's own thread, and only then asks
/// for the page.
fn start(setup: PageStart<'_>) -> Result<(), String> {
    let PageStart {
        webview,
        url,
        viewport,
        deadline,
        ended,
        events,
        process,
        job,
        closed,
        latest,
        record_console,
    } = setup;
    let core: ICoreWebView2 = unsafe { webview.controller().CoreWebView2() }
        .map_err(|error| format!("The page's browser is not ready: {error}."))?;

    // The folder belongs to a browser process of its own, and only its exit frees the files in it.
    // The registration is not fatal: a job that cannot hear the exit still answers, and its folder
    // is then left to the sweeps later image jobs and still-registered exit callbacks make.
    let _ = watch_exit(webview, job, closed, process);

    // A child frame is a navigation too. A frame navigation raises this event and never the page's
    // own `NavigationStarting`, so the page's guard alone would leave every iframe unchecked.
    let leaving = events.clone();
    let stoppable = core.clone();
    let frames = NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        if navigation_allowed(&navigation_uri(&args)) {
            return Ok(());
        }
        let _ = leaving.send(Event::Left);
        // The refusal ends the job: this navigation is cancelled, and with `Stop()` the load this
        // window is showing is stopped. That is all this handler does. A request WebView2 already
        // sent is not recalled by either call, and a request that is not a navigation never reaches
        // this handler at all.
        unsafe {
            let _ = args.SetCancel(true);
            let _ = stoppable.Stop();
        }
        Ok(())
    }));
    unsafe { core.add_FrameNavigationStarting(&frames, std::ptr::null_mut()) }
        .map_err(|error| format!("The page's frames could not be guarded: {error}."))?;

    // The page's own document: the same rule, and the number of the navigation it is loading. That
    // number is kept for the capture, which reports a status and an image only for one navigation.
    let leaving = events.clone();
    let recording = latest.clone();
    let page = NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let uri = navigation_uri(&args);
        if !navigation_allowed(&uri) {
            let _ = leaving.send(Event::Left);
            let _ = unsafe { args.SetCancel(true) };
            return Ok(());
        }
        // The window's own blank document is not the page's: only the page is timed. A blank
        // document the page itself moves to is not the page's load either, and it takes the
        // recorded number with it, so a blank image cannot be reported with the status before it.
        let mut id = 0u64;
        let read = unsafe { args.NavigationId(&mut id) }.is_ok().then_some(id);
        *lock_page(&recording) = recorded(&uri, read);
        Ok(())
    }));
    unsafe { core.add_NavigationStarting(&page, std::ptr::null_mut()) }
        .map_err(|error| format!("The page's navigation could not be guarded: {error}."))?;

    let answer = events.clone();
    let watched = latest;
    let completed = NavigationCompletedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let mut id = 0u64;
        let _ = unsafe { args.NavigationId(&mut id) };
        if *lock_page(&watched) != Some(id) {
            // The window's own blank document, not the page.
            return Ok(());
        }
        match loaded(&args) {
            Ok(status) => {
                let _ = answer.send(Event::Loaded {
                    status,
                    navigation: id,
                });
            }
            Err(why) => {
                let _ = answer.send(Event::Failed(why));
            }
        }
        Ok(())
    }));
    unsafe { core.add_NavigationCompleted(&completed, std::ptr::null_mut()) }
        .map_err(|error| format!("The page's load could not be watched: {error}."))?;

    // A script dialog must never hold the page: `alert`, `confirm`, `prompt` and a `beforeunload`
    // prompt suspend the page's own script until something answers the dialog, and a hidden window
    // has nobody to answer it, so the page would sit there until the job's limit. The runtime's
    // default dialogs are turned off - which is also the setting that makes it raise this event
    // instead of showing a dialog - and every dialog it raises is accepted as it opens. No deferral
    // is taken, so the page is held only for the length of this callback. This is Microsoft's
    // documented contract for `add_ScriptDialogOpening` and `put_AreDefaultScriptDialogsEnabled`,
    // and both calls are made before the page's address is requested, so the first document's
    // dialogs are covered too. Accepted rather than cancelled: `alert` and `prompt` return at once,
    // `confirm` answers yes, and `beforeunload` lets the navigation it guards go on, where the
    // navigation guards judge it like any other.
    let answered = ScriptDialogOpeningEventHandler::create(Box::new(|_sender, args| {
        let Some(args) = args else { return Ok(()) };
        // No deferral: this return is what resumes the page's script.
        let _ = unsafe { args.Accept() };
        Ok(())
    }));
    unsafe { core.add_ScriptDialogOpening(&answered, std::ptr::null_mut()) }
        .map_err(|error| format!("The page's dialogs could not be handled: {error}."))?;
    let settings = unsafe { core.Settings() }
        .map_err(|error| format!("The page's settings could not be read: {error}."))?;
    unsafe { settings.SetAreDefaultScriptDialogsEnabled(false) }
        .map_err(|error| format!("The page's dialogs could not be turned off: {error}."))?;

    // The page's area and scale are set before its address is requested, so the first document lays
    // out at the viewport the check named, at one image pixel per CSS pixel, rather than at the
    // window's own size and resized once the image is wanted. When the job has already answered, or
    // its limit passed while this callback waited for the window's thread, nothing is loaded: the
    // answer has gone and nobody reads the page.
    set_layout(webview, viewport)?;
    if !record_console {
        // Only now is the page's own address requested. Every navigation it starts from here on -
        // its own and every frame's - passes a guard that already exists.
        return open_page(&core, url, deadline, &ended);
    }
    // The console recorder is registered first, and the address is requested from the callback that
    // says it is registered: a document that began loading before the recorder existed would have
    // no console to read. A registration that fails ends the job, so the console is never silently
    // missing.
    let navigating = core.clone();
    let address = url.clone();
    let watched = ended;
    let failed = events;
    let registered = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
        move |outcome, _id| {
            let opened = outcome
                .map_err(|_| CONSOLE_FAILED.to_owned())
                .and_then(|()| open_page(&navigating, &address, deadline, &watched));
            if let Err(why) = opened {
                let _ = failed.send(Event::Failed(why));
            }
            Ok(())
        },
    ));
    unsafe { core.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(INSTALL), &registered) }
        .map_err(|_| CONSOLE_FAILED.to_owned())
}

/// Requests the page's own address, unless the job has answered or run out in the meantime.
fn open_page(
    core: &ICoreWebView2,
    url: &url::Url,
    deadline: Instant,
    ended: &AtomicBool,
) -> Result<(), String> {
    if stopped(deadline, ended) {
        return Err(TIMEOUT.to_owned());
    }
    unsafe { core.Navigate(&HSTRING::from(url.as_str())) }
        .map_err(|error| format!("The page's address could not be opened: {error}."))
}

/// What the job reads from the page after its load, decided once from the request.
struct Wanted {
    /// How long to listen for console errors, already clamped; none means the console is not read.
    console: Option<Duration>,
    metrics: bool,
    /// The probe wrapped as one guarded expression.
    probe: Option<String>,
}

impl Wanted {
    /// A probe over its limit is refused here, before a window is opened.
    fn of(request: &Request) -> Result<Self, String> {
        let probe = match request.probe.as_deref() {
            Some(text) => Some(wrap_probe(text).map_err(|_| PROBE_FAILED.to_owned())?),
            None => None,
        };
        Ok(Self {
            console: request.console_window(),
            metrics: request.metrics,
            probe,
        })
    }

    fn any(&self) -> bool {
        self.console.is_some() || self.metrics || self.probe.is_some()
    }

    /// The fixed scripts to run, in the order they are asked.
    fn scripts(&self) -> Vec<(Slot, String)> {
        let mut scripts = Vec::new();
        if self.console.is_some() {
            scripts.push((Slot::Console, READ_CONSOLE.to_owned()));
        }
        if self.metrics {
            scripts.push((Slot::Measures, MEASURE.to_owned()));
        }
        if let Some(probe) = &self.probe {
            scripts.push((Slot::Probe, probe.clone()));
        }
        scripts
    }
}

/// Which script a reply belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Console,
    Measures,
    Probe,
}

/// The replies to the fixed scripts, each already decoded to the script's own JSON text, or none
/// when the script failed, was never answered or returned anything but a string.
#[derive(Debug, Default)]
struct Replies {
    console: Option<String>,
    measures: Option<String>,
    probe: Option<String>,
}

type Read = (
    Option<Vec<String>>,
    Option<PageMeasures>,
    Option<serde_json::Value>,
);

/// The longest window the job listens for console errors: the one the request named, never past its
/// limit, and with the read's margin kept back.
fn listening_window(window: Duration, left: Duration) -> Duration {
    window.min(left.saturating_sub(READ_MARGIN))
}

/// Waits out the console window on the job's own thread, watching what the page's window reports:
/// a page that leaves this machine while it is listened to is refused, any other event is noise.
fn listen(
    heard: &mpsc::Receiver<Event>,
    window: Option<Duration>,
    deadline: Instant,
) -> Result<(), String> {
    let Some(window) = window else { return Ok(()) };
    let Some(left) = time_left(deadline) else {
        return Err(TIMEOUT.to_owned());
    };
    let until = Instant::now() + listening_window(window, left);
    loop {
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        match heard.recv_timeout(remaining) {
            Ok(Event::Left) => return Err(LEFT.to_owned()),
            Ok(_) => {}
            Err(_) => return Ok(()),
        }
    }
}

/// One message from the window's thread about the fixed scripts: a script's decoded reply, or the
/// sentence that stopped them all.
type Reply = Result<(Slot, Option<String>), String>;

/// Runs the fixed scripts in the page of the navigation whose status the job reports, and turns
/// their replies into the answer's fields. Fails closed: any script that did not answer with a
/// string is the job's failure, in that script's fixed sentence.
fn read_page(
    window: &tauri::WebviewWindow,
    wanted: &Wanted,
    navigation: u64,
    page: &Arc<Mutex<Option<u64>>>,
    deadline: Instant,
    ended: &Arc<AtomicBool>,
) -> Result<Read, String> {
    let scripts = wanted.scripts();
    let count = scripts.len();
    let (results, replied) = mpsc::channel::<Reply>();
    let proving = page.clone();
    let watched = ended.clone();
    window
        .with_webview(move |webview| {
            if let Err(why) = run_scripts(
                &webview, scripts, navigation, &proving, deadline, &watched, &results,
            ) {
                let _ = results.send(Err(why));
            }
        })
        .map_err(|_| CONSOLE_FAILED.to_owned())?;
    let mut replies = Replies::default();
    for _ in 0..count {
        let Some(left) = time_left(deadline) else {
            return Err(TIMEOUT.to_owned());
        };
        match replied.recv_timeout(left) {
            Ok(Ok((slot, text))) => match slot {
                Slot::Console => replies.console = text,
                Slot::Measures => replies.measures = text,
                Slot::Probe => replies.probe = text,
            },
            Ok(Err(why)) => return Err(why),
            Err(_) => return Err(TIMEOUT.to_owned()),
        }
    }
    // The scripts ran in the page the window showed while they ran: if it moved on, what they read
    // belongs to another document than the status.
    if !still_the_same_document(navigation, *lock_page(page)) {
        return Err(MOVED.to_owned());
    }
    answers_from(wanted, replies)
}

/// Starts the fixed scripts on the window's own thread. The runtime answers on that thread, so this
/// returns at once and each reply arrives through `results`. The page must still be the navigation
/// whose status the job reports.
fn run_scripts(
    webview: &tauri::webview::PlatformWebview,
    scripts: Vec<(Slot, String)>,
    navigation: u64,
    page: &Mutex<Option<u64>>,
    deadline: Instant,
    ended: &AtomicBool,
    results: &mpsc::Sender<Reply>,
) -> Result<(), String> {
    if !still_the_same_document(navigation, *lock_page(page)) {
        return Err(MOVED.to_owned());
    }
    // The job may have answered while this callback waited for the window's thread.
    if stopped(deadline, ended) {
        return Err(TIMEOUT.to_owned());
    }
    let core: ICoreWebView2 = unsafe { webview.controller().CoreWebView2() }
        .map_err(|error| format!("The page's browser is not ready: {error}."))?;
    for (slot, script) in scripts {
        let sender = results.clone();
        let handler =
            ExecuteScriptCompletedHandler::create(Box::new(move |outcome, raw: String| {
                // A failed script, or one that did not return a string, has no reply.
                let text = if outcome.is_ok() {
                    unwrap_script_result(&raw)
                } else {
                    None
                };
                let _ = sender.send(Ok((slot, text)));
                Ok(())
            }));
        if unsafe { core.ExecuteScript(&HSTRING::from(script.as_str()), &handler) }.is_err() {
            let _ = results.send(Ok((slot, None)));
        }
    }
    Ok(())
}

/// The one layer WebView2 adds around a script's result: it hands back the result as JSON, so a
/// script that returns a string arrives as a JSON string literal holding that string. Anything that
/// is not a string literal - `null` for `undefined`, a number, an object - is no reply.
fn unwrap_script_result(raw: &str) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(raw).ok()? {
        serde_json::Value::String(text) => Some(text),
        _ => None,
    }
}

/// The answer's fields from the scripts' replies, each only when asked for. A reply that is missing,
/// or that the page's own parser refuses, fails the job with that script's fixed sentence.
fn answers_from(wanted: &Wanted, replies: Replies) -> Result<Read, String> {
    let console = if wanted.console.is_some() {
        let text = replies.console.ok_or_else(|| CONSOLE_FAILED.to_owned())?;
        // The console is a JSON array of lines; anything else is not the recorder's answer.
        if !serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|value| value.is_array()) {
            return Err(CONSOLE_FAILED.to_owned());
        }
        Some(parse_console(&text))
    } else {
        None
    };
    let metrics = if wanted.metrics {
        let text = replies.measures.ok_or_else(|| MEASURES_FAILED.to_owned())?;
        if !serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|value| value.is_object()) {
            return Err(MEASURES_FAILED.to_owned());
        }
        Some(parse_measures(&text))
    } else {
        None
    };
    let probe = if wanted.probe.is_some() {
        let text = replies.probe.ok_or_else(|| PROBE_FAILED.to_owned())?;
        let value =
            parse_probe(&text, MAX_PROBE_TEXT_BYTES).ok_or_else(|| PROBE_FAILED.to_owned())?;
        // The wrapper's own marker: the probe threw, so no result was read.
        if value.get("__probe_error").is_some() {
            return Err(PROBE_FAILED.to_owned());
        }
        Some(value)
    } else {
        None
    };
    Ok((console, metrics, probe))
}

/// The page's own area, in device pixels, and its rasterisation scale, one image pixel per CSS
/// pixel whatever scaling the monitor uses: so two machines capture the same page at the same
/// viewport. Set before the page's address is requested, and set again before its image, so the
/// first layout and the capture are of the same page at the same size.
fn set_layout(
    webview: &tauri::webview::PlatformWebview,
    viewport: (u32, u32),
) -> Result<(), String> {
    let controller = webview.controller();
    // The page's own area is named here rather than derived from the window: the window carries a
    // frame and the app's menu bar, and neither belongs to the page.
    let bounds = RECT {
        left: 0,
        top: 0,
        right: i32::try_from(viewport.0).unwrap_or(i32::MAX),
        bottom: i32::try_from(viewport.1).unwrap_or(i32::MAX),
    };
    unsafe { controller.SetBounds(bounds) }
        .map_err(|error| format!("The page's area could not be set: {error}."))?;
    let _ = unsafe { controller.SetIsVisible(true) };
    if let Ok(scaled) = controller.cast::<ICoreWebView2Controller3>() {
        let _ = unsafe { scaled.SetShouldDetectMonitorScaleChanges(false) };
        let _ = unsafe { scaled.SetRasterizationScale(1.0) };
    }
    Ok(())
}

/// True once this job's answer has gone or its limit has passed: the queued callback that asks is
/// about to start work nobody reads. Both are the job's own state, and the window's thread is not
/// where the answer was made, so it is asked again immediately before that work starts.
fn stopped(deadline: Instant, ended: &AtomicBool) -> bool {
    ended.load(Ordering::SeqCst) || time_left(deadline).is_none()
}

/// The work a job does before it creates its window: the folders earlier jobs had to leave are tried
/// again, and then the job asks whether it still wants a window at all. The question is put after
/// the sweep on purpose - the sweep is unbounded work for other jobs, so a job abandoned during it,
/// or one whose limit passed during it, must not go on to create a window for nobody.
fn may_open(deadline: Instant, ended: &AtomicBool, sweep: impl FnOnce()) -> bool {
    sweep();
    !stopped(deadline, ended)
}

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
struct Watching {
    job: u64,
    closed: Arc<AtomicBool>,
    app: AppHandle,
}

impl Watching {
    fn new(app: &AppHandle) -> Self {
        Self {
            job: NEXT_JOB.fetch_add(1, Ordering::Relaxed),
            closed: Arc::new(AtomicBool::new(false)),
            app: app.clone(),
        }
    }

    /// The name and the flag the window's thread registers with. Neither carries a COM object, so
    /// both may cross to it; the reference itself stays there.
    fn claim(&self) -> (u64, Arc<AtomicBool>) {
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
fn watch_exit(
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
        sweep_pending();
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

/// The URI one navigation attempt names, freed whether or not it reads.
fn navigation_uri(args: &ICoreWebView2NavigationStartingEventArgs) -> String {
    let mut uri = PWSTR::null();
    unsafe {
        if args.Uri(&mut uri).is_err() {
            return String::new();
        }
        let text = uri.to_string().unwrap_or_default();
        CoTaskMemFree(Some(uri.0.cast()));
        text
    }
}

/// The one navigation rule, for the page's own document and for every child frame alike: plain HTTP
/// on this machine, and the job's own blank document, which names no host and can carry nothing.
fn navigation_allowed(uri: &str) -> bool {
    uri == START
        || url::Url::parse(uri)
            .map(|url| is_loopback(&url))
            .unwrap_or(false)
}

/// The page's latest navigation id, however a poisoned lock is met: it holds one number, so a panic
/// elsewhere cannot leave it half-written and there is nothing to distrust.
fn lock_page(latest: &Mutex<Option<u64>>) -> std::sync::MutexGuard<'_, Option<u64>> {
    latest
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The number the page's guard records for a navigation that just started, or none when that
/// navigation is not the page's own load. The job's blank document - the window's first one and any
/// later one the page moves to - is not the page, so it records nothing and withdraws the number
/// recorded before it: a capture proved against a blank document would otherwise be given the status
/// of the document before it. A number the runtime will not give is no number either, for the same
/// reason: nothing is proved by a number that was not read.
fn recorded(uri: &str, id: Option<u64>) -> Option<u64> {
    if uri == START { None } else { id }
}

/// True while the page still shows the navigation whose load the job reported: the image the runtime
/// takes is of that navigation, and the status reported with it describes that same document. A page
/// that started another navigation of its own has left it, so the two would describe different
/// documents and the job has neither.
fn still_the_same_document(reported: u64, latest: Option<u64>) -> bool {
    latest == Some(reported)
}

/// The refusal waiting for the job after its image: any `Left` the page reported while the image was
/// being taken. A load or a failure reported in that window changes nothing - the job already has a
/// status and an image for those - and only leaving this machine turns the answer into a refusal.
fn left_among(events: impl IntoIterator<Item = Event>) -> bool {
    events.into_iter().any(|event| matches!(event, Event::Left))
}

/// What one finished navigation means for the job. An HTTP response is a completed load with that
/// status - a 404 is a page the check reports with its image - and a navigation that produced no
/// response at all is a failure. WebView2 reports a 4xx/5xx as `IsSuccess == false` although the
/// document arrived, so the status, not `IsSuccess`, is what separates the two.
///
/// A status on its own does not say that a response completed: an aborted connection can have
/// delivered the response headers and still have left no document behind, so the error status,
/// where it names that, outranks the number and the job has the failure rather than a status.
fn completion(response: Option<i32>, error: COREWEBVIEW2_WEB_ERROR_STATUS) -> Result<u16, String> {
    // The headers arrived and the load was stopped anyway, so the number is a status without its
    // document: reporting it would give the image of a document the status does not belong to.
    if matches!(error, COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED) {
        return Err(failure(error));
    }
    match response {
        Some(code) if (100..600).contains(&code) => {
            u16::try_from(code).map_err(|_| "The page's answer had no status.".to_owned())
        }
        _ => Err(failure(error)),
    }
}

/// Why the browser could not load the page, in one plain sentence.
fn failure(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> String {
    let what = match status {
        COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT => "nothing answered at that address",
        COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => "the connection was closed",
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED => "the connection was stopped",
        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => "that name does not resolve",
        COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE => "the server could not be reached",
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => "it took too long",
        _ => "the browser stopped the navigation",
    };
    format!("The page could not be loaded: {what}.")
}

/// What the browser said about one finished navigation of the page's own document.
fn loaded(args: &ICoreWebView2NavigationCompletedEventArgs) -> Result<u16, String> {
    let mut response = None;
    if let Ok(args2) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
        let mut code = 0i32;
        if unsafe { args2.HttpStatusCode(&mut code) }.is_ok() {
            response = Some(code);
        }
    }
    let mut error = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
    let _ = unsafe { args.WebErrorStatus(&mut error) };
    completion(response, error)
}

/// Starts one capture of the navigation whose status the job reports. The runtime answers on the
/// thread it is called on, so this returns at once and the image arrives through `answer`. The image
/// is only ever of that navigation: the page may not have moved on since its load, and may not move
/// on while the image is rasterised.
fn take(
    webview: &tauri::webview::PlatformWebview,
    viewport: (u32, u32),
    navigation: u64,
    page: Arc<Mutex<Option<u64>>>,
    deadline: Instant,
    ended: Arc<AtomicBool>,
    answer: mpsc::Sender<Result<Vec<u8>, String>>,
) -> Result<(), String> {
    // The status is of the navigation that loaded; an image of any other document would contradict it.
    if !still_the_same_document(navigation, *lock_page(&page)) {
        return Err(MOVED.to_owned());
    }
    // The area and scale the page loaded at: set again so the image cannot be of another layout
    // than the document whose status is reported.
    set_layout(webview, viewport)?;
    let controller = webview.controller();
    let core: ICoreWebView2 = unsafe { controller.CoreWebView2() }
        .map_err(|error| format!("The page's browser is not ready: {error}."))?;
    let stream = unsafe { SHCreateMemStream(None) }
        .ok_or_else(|| "The page's image had nowhere to go.".to_owned())?;
    let read_back = stream.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |outcome| {
        // The page may have navigated while the surface was being rasterised: the image is then of
        // another document than the status, and the job answers with neither.
        let same_document = still_the_same_document(navigation, *lock_page(&page));
        let png = match outcome {
            Ok(()) if same_document => unsafe { stream_bytes(&read_back) }
                .ok_or_else(|| "The page's image could not be read.".to_owned()),
            Ok(()) => Err(MOVED.to_owned()),
            Err(error) => Err(format!("The page's image could not be taken: {error}.")),
        };
        let _ = answer.send(png);
        Ok(())
    }));
    // The job may have answered while this callback waited for the window's thread: the image is
    // not taken, and the stream and the handler go without having been registered.
    if stopped(deadline, &ended) {
        return Err(TIMEOUT.to_owned());
    }
    unsafe {
        core.CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &handler,
        )
    }
    .map_err(|error| format!("The page's image could not be taken: {error}."))
}

/// The bytes a finished capture left in its stream.
///
/// # Safety
/// `stream` is the stream this job created and the runtime wrote to, and it has completed.
unsafe fn stream_bytes(stream: &IStream) -> Option<Vec<u8>> {
    let mut stat = STATSTG::default();
    unsafe { stream.Stat(&mut stat, STATFLAG_NONAME) }.ok()?;
    let len = usize::try_from(stat.cbSize).ok()?;
    if len == 0 {
        return None;
    }
    unsafe { stream.Seek(0, STREAM_SEEK_SET, None) }.ok()?;
    let mut bytes = vec![0u8; len];
    let mut read = 0u32;
    let outcome = unsafe {
        stream.Read(
            bytes.as_mut_ptr().cast(),
            u32::try_from(len).ok()?,
            Some(&mut read),
        )
    };
    if outcome.is_err() {
        return None;
    }
    bytes.truncate(read as usize);
    Some(bytes)
}

/// The job's window, gone however the job ends.
struct Window(tauri::WebviewWindow);

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.0.destroy();
    }
}

/// Profile folders a job had to leave behind: the runtime still had their files open when the job
/// ended. An entry leaves this list only after its folder is gone, and every new image job and every
/// browser-process exit whose callback is still registered tries again - a retry, never a promise:
/// a removal can still fail, and an exit nothing is registered for is not observed at all. A
/// status-only check opens no window and sweeps nothing.
static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The list of folders still waiting, copied out for a pass.
#[cfg(test)]
fn pending_paths() -> Vec<PathBuf> {
    lock().clone()
}

fn lock() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// True once the folder is gone: removed now, or never there to begin with.
fn gone(path: &Path) -> bool {
    std::fs::remove_dir_all(path).is_ok() || !path.exists()
}

/// One pass over `pending`: a folder that is gone leaves the list, one that cannot be removed yet is
/// kept for the next pass, and nothing is forgotten before its deletion succeeded. Returns the
/// folders still waiting.
fn sweep(pending: &mut Vec<PathBuf>, mut remove: impl FnMut(&Path) -> bool) -> usize {
    pending.retain(|path| !remove(path));
    pending.len()
}

/// Keeps one folder for another attempt.
fn remember(path: &Path) {
    let mut pending = lock();
    if !pending.iter().any(|held| held == path) {
        pending.push(path.to_path_buf());
    }
}

/// Tries every folder that is still waiting; failures stay for the next pass.
fn sweep_pending() {
    let mut pending = lock();
    let _ = sweep(&mut pending, gone);
}

/// The job's profile folder, removed however the job ends. The runtime keeps the folder's files open
/// for a moment after the window is destroyed, so a folder that is still held waits for the exit of
/// the browser process that owned it before it is tried again.
struct Folder {
    path: PathBuf,
    browser_gone: Option<mpsc::Receiver<()>>,
    deadline: Instant,
}

impl Folder {
    fn new(path: PathBuf, browser_gone: mpsc::Receiver<()>, deadline: Instant) -> Self {
        Self {
            path,
            browser_gone: Some(browser_gone),
            deadline,
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if gone(&self.path) {
            return;
        }
        // Still held: keep it on the list, and give the browser process the rest of the job's limit
        // to exit before the job answers.
        remember(&self.path);
        let Some(gone_signal) = self.browser_gone.take() else {
            return;
        };
        let Some(left) = time_left(self.deadline) else {
            return;
        };
        if gone_signal.recv_timeout(left).is_ok() {
            sweep_pending();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_job_that_has_answered_or_run_out_loads_nothing_and_takes_no_image() {
        // The decision the window's thread makes for itself, because the answer is made on another
        // thread while its callback waits: a job with time left and no answer keeps working.
        assert!(!stopped(
            Instant::now() + Duration::from_secs(5),
            &AtomicBool::new(false)
        ));
        // The job has answered - the caller stopped waiting - so nothing started now is read.
        assert!(stopped(
            Instant::now() + Duration::from_secs(5),
            &AtomicBool::new(true)
        ));
        // The limit passed while the callback was queued: the same, with time left in neither.
        assert!(stopped(
            Instant::now() - Duration::from_millis(1),
            &AtomicBool::new(false)
        ));
        // The queueing itself cannot be exercised without a real webview: this is the decision both
        // call sites take, not Windows handing a callback back after the deadline.
    }

    #[test]
    fn a_job_abandoned_during_the_sweep_creates_no_window() {
        let deadline = Instant::now() + Duration::from_secs(5);
        // The sweep runs first and the question second, so an answer that went while it ran stops
        // the job before `build()`: the order is what this proves, not the question on its own.
        let abandoned = AtomicBool::new(false);
        assert!(!may_open(deadline, &abandoned, || {
            abandoned.store(true, Ordering::SeqCst);
        }));
        // A job still wanted and still in time goes on to its window.
        let waiting = AtomicBool::new(false);
        assert!(may_open(deadline, &waiting, || {}));
        // A limit that passed during the sweep is the same: no window, and no page read for it.
        assert!(!may_open(
            Instant::now() - Duration::from_millis(1),
            &waiting,
            || {}
        ));
        // The sweep runs either way: it is work for the folders earlier jobs left, not for this one.
        let swept = std::cell::Cell::new(false);
        assert!(may_open(deadline, &waiting, || swept.set(true)));
        assert!(swept.get());
    }

    #[test]
    fn a_child_frame_may_only_load_this_machine() {
        // The frame guard asks the page guard's question, so an iframe may not reach a host the
        // page's own address would have been refused for.
        assert!(navigation_allowed("http://127.0.0.1:5173/frame.html"));
        assert!(navigation_allowed("http://localhost:8080/frame"));
        assert!(navigation_allowed("http://[::1]:9/frame"));
        // The job's own blank document names no host.
        assert!(navigation_allowed(START));
        assert!(!navigation_allowed("https://example.com/frame"));
        assert!(!navigation_allowed("http://127.0.0.1.example.com/frame"));
        assert!(!navigation_allowed("http://10.0.0.1:80/frame"));
        assert!(!navigation_allowed(
            "file:///C:/Windows/System32/drivers/etc/hosts"
        ));
        assert!(!navigation_allowed("javascript:alert(1)"));
        assert!(!navigation_allowed("data:text/html,<iframe>"));
        assert!(!navigation_allowed(""));
    }

    #[test]
    fn every_download_a_page_asks_for_is_cancelled_before_it_is_written() {
        // The handler's answer is the runtime's decision, and `false` on a request is its cancel.
        let mut destination = PathBuf::from("C:\\temp\\page-check-download.bin");
        let requested = DownloadEvent::Requested {
            url: url::Url::parse("http://127.0.0.1:5173/report.csv").unwrap(),
            destination: &mut destination,
        };
        assert!(
            !refuse_download(requested),
            "a requested download is cancelled"
        );
        // Only a download that was allowed can finish, and none is, so that event cancels nothing.
        let finished = DownloadEvent::Finished {
            url: url::Url::parse("http://127.0.0.1:5173/report.csv").unwrap(),
            path: Some(PathBuf::from("C:\\temp\\page-check-download.bin")),
            success: false,
        };
        assert!(refuse_download(finished));
        assert_eq!(
            destination,
            PathBuf::from("C:\\temp\\page-check-download.bin")
        );
    }

    #[test]
    fn an_image_is_only_kept_for_the_navigation_whose_status_is_reported() {
        // The page still shows the navigation that loaded: the status and the image are of it.
        assert!(still_the_same_document(7, Some(7)));
        // The page started another navigation of its own after that load, so an image taken now is
        // of another document than the status: the job reports neither.
        assert!(!still_the_same_document(7, Some(8)));
        assert!(!still_the_same_document(7, None));
    }

    #[test]
    fn a_move_to_the_blank_document_withdraws_the_status_of_the_load_before_it() {
        // The guard's whole decision, applied as the guard applies it: the page's own navigation
        // records the number the capture proves its image against.
        let mut latest = recorded("http://127.0.0.1:5173/missing", Some(4));
        assert_eq!(latest, Some(4));
        assert!(still_the_same_document(4, latest));
        // The page then moves to the job's blank document: that is not the page's load, so the
        // number the capture would prove goes with it. Keeping that number - the load before the
        // blank one - would prove a blank image against the 404, and the job would report that
        // status with the wrong image.
        latest = recorded(START, Some(5));
        assert_eq!(latest, None);
        assert!(!still_the_same_document(4, latest));
        // The window's own first blank document records nothing either, so its completion never
        // matches a recorded number and is still ignored.
        assert_eq!(recorded(START, Some(1)), None);
        assert_ne!(recorded(START, Some(1)), Some(1));
        // A number the runtime will not give proves nothing: the number before it does not stand in.
        assert_eq!(recorded("http://127.0.0.1:5173/", None), None);
        // The page's next navigation records its own number again: ordinary capture resumes.
        latest = recorded("http://127.0.0.1:5173/again", Some(6));
        assert_eq!(latest, Some(6));
        assert!(still_the_same_document(6, latest));
    }

    #[test]
    fn a_page_that_leaves_while_its_image_is_taken_is_refused() {
        let loaded = || Event::Loaded {
            status: 404,
            navigation: 4,
        };
        // Nothing pending: the load and the image of it answer the job.
        assert!(!left_among(Vec::<Event>::new()));
        assert!(!left_among([loaded()]));
        // A load or a failure reported after the image changes nothing the job already has.
        assert!(!left_among([
            loaded(),
            Event::Failed("The page could not be loaded: it took too long.".to_owned()),
        ]));
        // A frame, or the page, that left this machine while the image was taken is the refusal, and
        // it is found wherever it sits among the events already queued.
        assert!(left_among([Event::Left]));
        assert!(left_among([loaded(), Event::Left]));
        assert!(left_among([Event::Left, loaded()]));
    }

    #[test]
    fn an_answered_page_is_a_load_and_a_failed_navigation_is_not() {
        // A completed HTTP response is a load whatever it answered: the check reports a 404 with its
        // image, so a 404 must not become a failure.
        assert_eq!(
            completion(Some(200), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN),
            Ok(200)
        );
        assert_eq!(
            completion(Some(404), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN),
            Ok(404)
        );
        assert_eq!(
            completion(Some(500), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN),
            Ok(500)
        );
        // Nothing answered: a navigation failure, never a status.
        let failed = completion(None, COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT);
        assert_eq!(
            failed,
            Err(failure(COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT))
        );
        assert_ne!(failed, Err("The page's answer had no status.".to_owned()));
        // A response that carries no status at all is not a load either.
        assert!(completion(Some(0), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN).is_err());
        assert!(completion(Some(-1), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN).is_err());
    }

    #[test]
    fn an_aborted_load_is_a_failure_even_when_it_carried_a_status() {
        // An aborted connection can have delivered the response headers before it stopped, so a
        // status on its own does not say the document arrived: the job answers with the failure.
        let aborted = || Err(failure(COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED));
        assert_eq!(
            completion(Some(200), COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED),
            aborted()
        );
        assert_eq!(
            completion(Some(404), COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED),
            aborted()
        );
        // The same 404 that did arrive is still a load with its status and its image: it is the
        // abort that is refused. The two answers are different answers, so a check can tell a
        // missing page from a load that never finished.
        let arrived = completion(Some(404), COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN);
        assert_eq!(arrived, Ok(404));
        assert_ne!(arrived, aborted());
        // The refusal says the connection was stopped, never that the page answered.
        assert_eq!(
            aborted(),
            Err("The page could not be loaded: the connection was stopped.".to_owned())
        );
    }

    #[test]
    fn a_navigation_failure_says_what_happened() {
        assert_ne!(
            failure(COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT),
            failure(COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT)
        );
        assert!(
            failure(COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT).contains("could not be loaded")
        );
        assert_eq!(
            failure(COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED),
            "The page could not be loaded: that name does not resolve."
        );
    }

    #[test]
    fn a_folder_that_cannot_be_deleted_yet_stays_for_another_attempt() {
        let mut pending = vec![PathBuf::from("held"), PathBuf::from("free")];
        // The first pass removes one folder and cannot remove the other: only the success is
        // forgotten, so the held folder is tried again.
        assert_eq!(sweep(&mut pending, |path| path == Path::new("free")), 1);
        assert_eq!(pending, vec![PathBuf::from("held")]);
        // A later pass - the browser process exit - finally removes it, and only then is it gone
        // from the list.
        assert_eq!(sweep(&mut pending, |_| true), 0);
        assert!(pending.is_empty());
        // A folder that is already gone never stays waiting.
        let mut already_gone = vec![PathBuf::from("gone")];
        assert_eq!(sweep(&mut already_gone, |_| true), 0);
        assert!(already_gone.is_empty());
    }

    #[test]
    fn a_folder_goes_and_leaves_the_list_only_once_it_is_deleted() {
        let dir = std::env::temp_dir().join(format!(
            "orbyn-page-check-{}-pending-bookkeeping",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        remember(&dir);
        // The same folder is remembered once, however often it is reported.
        remember(&dir);
        assert_eq!(
            pending_paths().iter().filter(|held| *held == &dir).count(),
            1
        );
        sweep_pending();
        assert!(!dir.exists(), "the folder was removed");
        assert!(!pending_paths().contains(&dir), "and only then forgotten");
    }

    #[test]
    fn a_folder_that_is_not_there_is_already_deleted() {
        let missing = std::env::temp_dir().join(format!(
            "orbyn-page-check-{}-never-made",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&missing);
        assert!(gone(&missing));
    }

    fn asked(console: bool, metrics: bool, probe: bool) -> Wanted {
        Wanted::of(&Request {
            request_id: "r".to_owned(),
            url: "http://127.0.0.1/".to_owned(),
            viewport: (1280, 800),
            screenshot: false,
            allowed_ms: 1000,
            console_ms: console.then_some(50),
            metrics,
            probe: probe.then(|| "document.title".to_owned()),
        })
        .unwrap()
    }

    #[test]
    fn a_script_result_is_decoded_one_layer_and_only_a_string_is_a_reply() {
        // The runtime hands back JSON: a string result is a JSON string literal around the script's own JSON.
        assert_eq!(
            unwrap_script_result(r#""[\"boom\"]""#),
            Some(r#"["boom"]"#.to_owned())
        );
        assert_eq!(unwrap_script_result(r#""[]""#), Some("[]".to_owned()));
        // `undefined` arrives as `null`; numbers, objects and garbage are not replies either.
        assert_eq!(unwrap_script_result("null"), None);
        assert_eq!(unwrap_script_result("42"), None);
        assert_eq!(unwrap_script_result(r#"{"a":1}"#), None);
        assert_eq!(unwrap_script_result("not json"), None);
        assert_eq!(unwrap_script_result(""), None);
    }

    #[test]
    fn replies_become_only_the_fields_that_were_asked_for() {
        let replies = || Replies {
            console: Some(r#"["boom"]"#.to_owned()),
            measures: Some(
                r#"{"total_bytes":10,"js_bytes":4,"dom_nodes":3,"lcp_ms":null}"#.to_owned(),
            ),
            probe: Some(r#"{"a":1}"#.to_owned()),
        };
        let (console, metrics, probe) = answers_from(&asked(true, true, true), replies()).unwrap();
        assert_eq!(console, Some(vec!["boom".to_owned()]));
        assert_eq!(metrics.unwrap().dom_nodes, Some(3));
        assert_eq!(probe, Some(serde_json::json!({"a": 1})));
        let (console, metrics, probe) =
            answers_from(&asked(false, true, false), replies()).unwrap();
        assert!(console.is_none() && probe.is_none() && metrics.is_some());
        assert_eq!(
            answers_from(&asked(false, false, false), Replies::default()).unwrap(),
            (None, None, None)
        );
    }

    #[test]
    fn a_missing_or_unreadable_reply_fails_with_the_fixed_sentence() {
        assert_eq!(
            answers_from(&asked(true, false, false), Replies::default()),
            Err(CONSOLE_FAILED.to_owned())
        );
        assert_eq!(
            answers_from(
                &asked(true, false, false),
                Replies {
                    console: Some("{}".to_owned()),
                    ..Replies::default()
                }
            ),
            Err(CONSOLE_FAILED.to_owned())
        );
        assert_eq!(
            answers_from(&asked(false, true, false), Replies::default()),
            Err(MEASURES_FAILED.to_owned())
        );
        assert_eq!(
            answers_from(
                &asked(false, true, false),
                Replies {
                    measures: Some("[]".to_owned()),
                    ..Replies::default()
                }
            ),
            Err(MEASURES_FAILED.to_owned())
        );
        assert_eq!(
            answers_from(&asked(false, false, true), Replies::default()),
            Err(PROBE_FAILED.to_owned())
        );
        assert_eq!(
            answers_from(
                &asked(false, false, true),
                Replies {
                    probe: Some("not json".to_owned()),
                    ..Replies::default()
                }
            ),
            Err(PROBE_FAILED.to_owned())
        );
    }

    #[test]
    fn a_probe_that_threw_fails_with_the_fixed_sentence() {
        let threw = |text: &str| {
            answers_from(
                &asked(false, false, true),
                Replies {
                    probe: Some(text.to_owned()),
                    ..Replies::default()
                },
            )
        };
        assert_eq!(
            threw(r#"{"__probe_error":"ReferenceError: x is not defined"}"#),
            Err(PROBE_FAILED.to_owned())
        );
        // A probe's own object without the marker is its value, and a non-object is never the marker.
        assert_eq!(
            threw(r#"{"a":1}"#).unwrap().2,
            Some(serde_json::json!({"a": 1}))
        );
        assert_eq!(threw("[1]").unwrap().2, Some(serde_json::json!([1])));
    }

    #[test]
    fn a_probe_over_its_limit_is_refused_before_a_window_opens() {
        let mut request = Request {
            request_id: "r".to_owned(),
            url: "http://127.0.0.1/".to_owned(),
            viewport: (1280, 800),
            screenshot: false,
            allowed_ms: 1000,
            console_ms: None,
            metrics: false,
            probe: Some("x".repeat(MAX_PROBE_TEXT_BYTES + 1)),
        };
        assert!(matches!(Wanted::of(&request), Err(why) if why == PROBE_FAILED));
        request.probe = None;
        assert!(!Wanted::of(&request).unwrap().any());
    }

    #[test]
    fn the_scripts_run_in_a_fixed_order_and_only_when_asked() {
        let slots: Vec<Slot> = asked(true, true, true)
            .scripts()
            .into_iter()
            .map(|(slot, _)| slot)
            .collect();
        assert_eq!(slots, vec![Slot::Console, Slot::Measures, Slot::Probe]);
        assert!(asked(false, false, false).scripts().is_empty());
        assert!(!asked(false, false, false).any());
    }

    #[test]
    fn the_console_window_never_passes_the_limit_and_keeps_a_margin_for_the_read() {
        let second = Duration::from_secs(1);
        assert_eq!(
            listening_window(Duration::from_millis(100), second),
            Duration::from_millis(100)
        );
        assert_eq!(
            listening_window(Duration::from_secs(10), second),
            second - READ_MARGIN
        );
        assert_eq!(
            listening_window(second, Duration::from_millis(100)),
            Duration::ZERO
        );
    }

    #[test]
    fn listening_refuses_a_page_that_leaves_and_ignores_other_events() {
        let deadline = Instant::now() + Duration::from_secs(5);
        let (events, heard) = mpsc::channel();
        assert!(listen(&heard, None, deadline).is_ok());
        events.send(Event::Failed("x".to_owned())).unwrap();
        assert!(listen(&heard, Some(Duration::from_millis(20)), deadline).is_ok());
        events.send(Event::Left).unwrap();
        assert_eq!(
            listen(&heard, Some(Duration::from_millis(20)), deadline),
            Err(LEFT.to_owned())
        );
        // A limit that has passed is the timeout.
        assert_eq!(
            listen(
                &heard,
                Some(Duration::from_millis(20)),
                Instant::now() - Duration::from_millis(1)
            ),
            Err(TIMEOUT.to_owned())
        );
    }
}
