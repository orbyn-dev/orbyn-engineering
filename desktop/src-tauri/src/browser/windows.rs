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

use super::page_js::INSTALL;
use super::policy::{
    CONSOLE_FAILED, LEFT, MOVED, Read, Replies, START, Slot, Wanted, answers_from, checked_capture,
    http_status, listening_window, lock_unpoisoned, loopback_text, stopped, unwrap_script_result,
};
use super::{Captured, MAX_PNG_BYTES, Request, TIMEOUT, profile_dir, time_left, window_label};
mod events;
mod exit;
mod folder;
mod guard;
use events::{Event, refuse_download};
use exit::{Watching, watch_exit};
use folder::*;
use guard::*;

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
            Some(checked_capture(png, request.viewport, MAX_PNG_BYTES)?)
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
    if !still_the_same_document(navigation, *lock_unpoisoned(page)) {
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
    if !still_the_same_document(navigation, *lock_unpoisoned(page)) {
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

/// The job's window, gone however the job ends.
struct Window(tauri::WebviewWindow);

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.0.destroy();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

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
        let temp = crate::testing::TempDir::new("page-check-pending");
        let dir = temp.path().to_path_buf();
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
        let temp = crate::testing::TempDir::new("page-check-missing");
        let missing = temp.path().join("never-made");
        assert!(gone(&missing));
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
