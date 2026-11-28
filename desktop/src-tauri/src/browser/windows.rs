//! Windows: one hidden WebView2 window per job, captured with the runtime's own `CapturePreview`.
//! The job gets a profile folder of its own and a rasterisation scale of one, so the image is
//! exactly the viewport the check named; window and folder are both gone when the job ends.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, WebviewUrl, WebviewWindowBuilder};
use webview2_com::CapturePreviewCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, ICoreWebView2, ICoreWebView2Controller3,
};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::Interface as _;

use super::{
    MAX_PNG_BYTES, Request, TIMEOUT, checked_png, is_loopback, png_size, profile_dir, time_left,
    window_label,
};

/// What the page's window reports while it loads.
enum Event {
    /// The page's own document finished loading.
    Loaded,
    /// The page tried to go somewhere that is not this machine.
    Left,
}

/// Loads `url` in a hidden window and returns the PNG of what it shows.
pub(super) fn capture(
    app: &AppHandle,
    url: &url::Url,
    request: &Request,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    let profile = profile_dir(&request.request_id);
    // Declared before the window, so the window goes first and the folder can then be removed.
    let _folder = Folder(profile.clone());
    std::fs::create_dir_all(&profile)
        .map_err(|error| format!("The page's profile folder could not be made: {error}."))?;
    let (events, heard) = mpsc::channel::<Event>();
    let (leaving, navigated) = (events.clone(), events);
    let window = WebviewWindowBuilder::new(
        app,
        window_label(&request.request_id),
        WebviewUrl::External(url.clone()),
    )
    .title("Page check")
    .inner_size(f64::from(request.viewport.0), f64::from(request.viewport.1))
    .visible(false)
    .focused(false)
    .decorations(false)
    .skip_taskbar(true)
    // Nothing the page stored survives the job, and a second job never sees the first one's.
    .incognito(true)
    .data_directory(profile)
    .on_navigation(move |url| {
        let inside = is_loopback(url);
        if !inside {
            let _ = leaving.send(Event::Left);
        }
        inside
    })
    .on_page_load(move |_window, payload| {
        if payload.event() == tauri::webview::PageLoadEvent::Finished {
            let _ = navigated.send(Event::Loaded);
        }
    })
    .build()
    .map_err(|error| format!("The page's window could not be opened: {error}."))?;
    let _window = Window(window);

    // The hard limit: whichever comes first ends the job, and the window is destroyed with it.
    let Some(left) = time_left(deadline) else {
        return Err(TIMEOUT.to_owned());
    };
    match heard.recv_timeout(left) {
        Ok(Event::Loaded) => {}
        Ok(Event::Left) => return Err("The page tried to leave this machine.".to_owned()),
        Err(_) => return Err(TIMEOUT.to_owned()),
    }
    let Some(left) = time_left(deadline) else {
        return Err(TIMEOUT.to_owned());
    };
    let (images, taken) = mpsc::channel::<Result<Vec<u8>, String>>();
    let failed = images.clone();
    let viewport = request.viewport;
    _window
        .0
        .with_webview(move |webview| {
            if let Err(why) = take(&webview, viewport, images) {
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
    Ok(png)
}

/// Starts one capture. The runtime answers on the thread it is called on, so this returns at once
/// and the image arrives through `answer`.
fn take(
    webview: &tauri::webview::PlatformWebview,
    viewport: (u32, u32),
    answer: mpsc::Sender<Result<Vec<u8>, String>>,
) -> Result<(), String> {
    let controller = webview.controller();
    // The page's own area, in device pixels, set here rather than derived from the window: the
    // window carries a frame and the app's menu bar, and neither belongs to the page. One image
    // pixel per CSS pixel, so two machines capture the same page at the same viewport.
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
    let core: ICoreWebView2 = unsafe { controller.CoreWebView2() }
        .map_err(|error| format!("The page's browser is not ready: {error}."))?;
    let stream = unsafe { SHCreateMemStream(None) }
        .ok_or_else(|| "The page's image had nowhere to go.".to_owned())?;
    let read_back = stream.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |outcome| {
        let png = match outcome {
            Ok(()) => unsafe { stream_bytes(&read_back) }
                .ok_or_else(|| "The page's image could not be read.".to_owned()),
            Err(error) => Err(format!("The page's image could not be taken: {error}.")),
        };
        let _ = answer.send(png);
        Ok(())
    }));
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

/// The job's profile folder, removed however the job ends. The runtime may hold it open for a
/// moment after its window is destroyed, so a locked folder is tried again briefly.
struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        for attempt in 0..5 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            if attempt < 4 {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}
