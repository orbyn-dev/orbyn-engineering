use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, COREWEBVIEW2_WEB_ERROR_STATUS,
    COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT, COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED,
    COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE, COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT,
    COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN, ICoreWebView2, ICoreWebView2Controller3,
    ICoreWebView2NavigationCompletedEventArgs, ICoreWebView2NavigationCompletedEventArgs2,
    ICoreWebView2NavigationStartingEventArgs,
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CapturePreviewCompletedHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    ScriptDialogOpeningEventHandler,
};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{
    CoTaskMemFree, IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{HSTRING, Interface as _, PWSTR};

use super::super::TIMEOUT;
use super::super::page_js::INSTALL;
use super::super::policy::{
    CONSOLE_FAILED, MOVED, START, http_status, lock_unpoisoned, loopback_text, stopped,
};
use super::events::Event;
use super::exit::watch_exit;

/// One page's job context, handed to the window's own thread as one value: the webview to guard, the
/// address to ask it for, the limit, the channels the guards answer on and the job's own names.
pub(super) struct PageStart<'a> {
    pub(super) webview: &'a tauri::webview::PlatformWebview,
    pub(super) url: &'a url::Url,
    pub(super) viewport: (u32, u32),
    pub(super) deadline: Instant,
    pub(super) ended: Arc<AtomicBool>,
    pub(super) events: mpsc::Sender<Event>,
    pub(super) process: mpsc::Sender<()>,
    pub(super) job: u64,
    pub(super) closed: Arc<AtomicBool>,
    pub(super) latest: Arc<Mutex<Option<u64>>>,
    pub(super) record_console: bool,
}

/// Puts the guards and the page's own area in place on the window's own thread, and only then asks
/// for the page.
pub(super) fn start(setup: PageStart<'_>) -> Result<(), String> {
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
        *lock_unpoisoned(&recording) = recorded(&uri, read);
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
        if *lock_unpoisoned(&watched) != Some(id) {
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
pub(super) fn navigation_allowed(uri: &str) -> bool {
    uri == START || loopback_text(uri)
}

/// The number the page's guard records for a navigation that just started, or none when that
/// navigation is not the page's own load. The job's blank document - the window's first one and any
/// later one the page moves to - is not the page, so it records nothing and withdraws the number
/// recorded before it: a capture proved against a blank document would otherwise be given the status
/// of the document before it. A number the runtime will not give is no number either, for the same
/// reason: nothing is proved by a number that was not read.
pub(super) fn recorded(uri: &str, id: Option<u64>) -> Option<u64> {
    if uri == START { None } else { id }
}

/// True while the page still shows the navigation whose load the job reported: the image the runtime
/// takes is of that navigation, and the status reported with it describes that same document. A page
/// that started another navigation of its own has left it, so the two would describe different
/// documents and the job has neither.
pub(super) fn still_the_same_document(reported: u64, latest: Option<u64>) -> bool {
    latest == Some(reported)
}

/// The refusal waiting for the job after its image: any `Left` the page reported while the image was
/// being taken. A load or a failure reported in that window changes nothing - the job already has a
/// status and an image for those - and only leaving this machine turns the answer into a refusal.
pub(super) fn left_among(events: impl IntoIterator<Item = Event>) -> bool {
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
pub(super) fn completion(
    response: Option<i32>,
    error: COREWEBVIEW2_WEB_ERROR_STATUS,
) -> Result<u16, String> {
    // The headers arrived and the load was stopped anyway, so the number is a status without its
    // document: reporting it would give the image of a document the status does not belong to.
    if matches!(error, COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED) {
        return Err(failure(error));
    }
    response
        .and_then(|c| http_status(i64::from(c)).ok())
        .ok_or_else(|| failure(error))
}

/// Why the browser could not load the page, in one plain sentence.
pub(super) fn failure(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> String {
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
pub(super) fn take(
    webview: &tauri::webview::PlatformWebview,
    viewport: (u32, u32),
    navigation: u64,
    page: Arc<Mutex<Option<u64>>>,
    deadline: Instant,
    ended: Arc<AtomicBool>,
    answer: mpsc::Sender<Result<Vec<u8>, String>>,
) -> Result<(), String> {
    // The status is of the navigation that loaded; an image of any other document would contradict it.
    if !still_the_same_document(navigation, *lock_unpoisoned(&page)) {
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
        let same_document = still_the_same_document(navigation, *lock_unpoisoned(&page));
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
