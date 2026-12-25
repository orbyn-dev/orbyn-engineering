use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};

use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSError, NSString};
use tauri::WebviewWindow;

use super::super::page_js::{MEASURE, READ_CONSOLE, parse_console, parse_measures, parse_probe};
use super::super::policy::{
    CONSOLE_FAILED, MEASURES_FAILED, PROBE_FAILED, listening_window, lock_unpoisoned,
};
use super::super::{PageMeasures, Request, TIMEOUT, time_left};
use super::delegate::view;
use super::{Event, Job, MAX_PROBE_RESULT, Progress};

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
        let progress = lock_unpoisoned(&job.progress);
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
        let progress = lock_unpoisoned(progress);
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
pub(super) fn read_page(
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
        let wait = listening_window(window, left);
        if !wait.is_zero() {
            let _ = heard.recv_timeout(wait);
        }
        if time_left(job.deadline).is_none() {
            return Err(TIMEOUT.to_owned());
        }
    }
    let mut reads = PageReads::default();
    if request.console_ms.is_some() {
        let json = run_script(
            client,
            READ_CONSOLE.to_owned(),
            generation,
            CONSOLE_FAILED,
            job,
        )?;
        reads.console = Some(parse_console(&json));
    }
    if request.metrics {
        let json = run_script(client, MEASURE.to_owned(), generation, MEASURES_FAILED, job)?;
        reads.metrics = Some(parse_measures(&json));
    }
    if let Some(text) = probe {
        let json = run_script(client, text.to_owned(), generation, PROBE_FAILED, job)?;
        let value = parse_probe(&json, MAX_PROBE_RESULT).ok_or_else(|| PROBE_FAILED.to_owned())?;
        // The wrapper's own marker: the probe threw, so no result was read.
        if value.get("__probe_error").is_some() {
            return Err(PROBE_FAILED.to_owned());
        }
        reads.probe = Some(value);
    }
    Ok(reads)
}

/// The page reads one job asked for; each is none unless it was asked for.
#[derive(Default)]
pub(super) struct PageReads {
    pub(super) console: Option<Vec<String>>,
    pub(super) metrics: Option<PageMeasures>,
    pub(super) probe: Option<serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::listening_window;
    use crate::browser::policy::READ_MARGIN;
    use std::time::Duration;

    #[test]
    fn macos_console_wait_reserves_read_margin() {
        let ten_secs = Duration::from_secs(10);
        let left = READ_MARGIN + Duration::from_millis(300);
        assert_eq!(listening_window(ten_secs, left), Duration::from_millis(300));
        assert_eq!(
            listening_window(
                ten_secs,
                READ_MARGIN.saturating_sub(Duration::from_millis(1))
            ),
            Duration::ZERO
        );
    }
}
