//! Every other target: this build has no capture path yet, so one job answers with the sentence
//! that says so. The service registers no host there (`crates/orbynd/src/main.rs`), so a page
//! check stays `skipped`; if one were asked anyway, it errors instead of passing.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Instant;

use tauri::AppHandle;

use super::{Captured, Request};

pub(super) fn capture(
    _app: &AppHandle,
    _url: &url::Url,
    _request: &Request,
    _deadline: Instant,
    _ended: Arc<AtomicBool>,
    answers: &mpsc::Sender<Result<Captured, String>>,
) {
    let _ = answers.send(Err("This build cannot load a page for a check.".to_owned()));
}
