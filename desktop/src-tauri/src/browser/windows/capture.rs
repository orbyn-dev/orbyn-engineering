use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use tauri::{AppHandle, WebviewUrl, WebviewWindowBuilder};

use super::super::policy::{LEFT, START, Wanted, checked_capture, stopped};
use super::super::{
    Captured, MAX_PNG_BYTES, Request, TIMEOUT, profile_dir, time_left, window_label,
};
use super::events::{Event, refuse_download};
use super::exit::Watching;
use super::folder::{Folder, may_open, sweep_pending};
use super::guard::{PageStart, left_among, start, take};
use super::read::{listen, read_page};

/// Loads `url` in a hidden window and answers with the status its document answered and the PNG of
/// what it shows.
///
/// The answer is published here, while the window and the folder are still held, rather than
/// returned to be published after them: `Folder::drop` may spend the rest of the job's limit
/// waiting for the browser process to release the folder, and a finished capture must not be turned
/// into the timeout by that wait.
pub(crate) fn capture(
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

/// The job's window, gone however the job ends.
struct Window(tauri::WebviewWindow);

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.0.destroy();
    }
}
