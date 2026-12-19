use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use webview2_com::ExecuteScriptCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use windows::core::HSTRING;

use super::super::policy::{
    CONSOLE_FAILED, LEFT, MOVED, Read, Replies, Slot, Wanted, answers_from, listening_window,
    lock_unpoisoned, stopped, unwrap_script_result,
};
use super::super::{TIMEOUT, time_left};
use super::events::Event;
use super::guard::still_the_same_document;

/// Waits out the console window on the job's own thread, watching what the page's window reports:
/// a page that leaves this machine while it is listened to is refused, any other event is noise.
pub(super) fn listen(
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
pub(super) fn read_page(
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
