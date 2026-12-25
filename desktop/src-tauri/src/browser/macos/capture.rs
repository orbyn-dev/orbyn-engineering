use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use tauri::{AppHandle, WebviewUrl, WebviewWindowBuilder};

use super::super::page_js::wrap_probe;
use super::super::policy::{checked_capture, lock_unpoisoned, stopped};
use super::super::{Captured, MAX_PNG_BYTES, Request, TIMEOUT, time_left, window_label};
use super::delegate::load;
use super::read::read_page;
use super::snapshot::snapshot;
use super::state::{CheckWindow, NEXT_JOB, TEARDOWNS};
use super::{Event, Job, LEFT, MOVED, Progress, START};

/// Loads `url` in a hidden window and answers with the status its document answered and the PNG of
/// what it shows. The answer is published before the window is torn down, so a finished capture is
/// never turned into the timeout by its own cleanup.
pub(crate) fn capture(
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
                let progress = lock_unpoisoned(&job.progress);
                if let Some(why) = progress.failure(generation) {
                    return Err(why);
                }
            }
            Some(checked_capture(png, request.viewport, MAX_PNG_BYTES)?)
        } else {
            None
        };
        // The console, measures and probe are read from the same navigation as the status, and the
        // page is judged again after them: a second navigation or a way off this machine while the
        // scripts ran is the job's failure, never a read of another document.
        let reads = read_page(&client, request, probe.as_deref(), generation, &job, &heard)?;
        {
            let progress = lock_unpoisoned(&job.progress);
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
