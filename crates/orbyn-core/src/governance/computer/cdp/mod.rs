//! Chrome DevTools Protocol against an installed Chrome or Edge, using a
//! dedicated profile directory so the user's own browser data is never touched.
//! Starting the process and waiting for its debugging endpoint lives in `start`.

mod start;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
#[cfg(test)]
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use super::browser_stderr::BrowserStderr;
use crate::error::{CoreError, Result};
use crate::host::process::ManagedChild;

mod connection;
use connection::Connection;

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const LOAD_TIMEOUT: Duration = Duration::from_secs(20);
/// A capture is normally a few milliseconds. One sent as the page swaps documents can go
/// unanswered, so preview captures get a short limit independent of other calls.
const FRAME_TIMEOUT: Duration = Duration::from_secs(3);
/// A step in history is usually instant, and a same-page entry fires no load at all.
const HISTORY_LOAD_TIMEOUT: Duration = Duration::from_secs(5);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn failed(text: impl std::fmt::Display) -> CoreError {
    CoreError::Computer(format!("Browser control failed: {text}"))
}

pub use crate::util::primitives::normalize_url;

/// The first installed Chrome or Edge.
pub fn find_browser() -> Option<PathBuf> {
    candidates().into_iter().find(|path| path.is_file())
}

#[cfg(target_os = "macos")]
fn candidates() -> Vec<PathBuf> {
    [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ]
    .iter()
    .map(PathBuf::from)
    .collect()
}

#[cfg(windows)]
fn candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for root in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(root) {
            let root = PathBuf::from(root);
            paths.push(root.join(r"Google\Chrome\Application\chrome.exe"));
            paths.push(root.join(r"Microsoft\Edge\Application\msedge.exe"));
        }
    }
    paths
}

#[cfg(not(any(target_os = "macos", windows)))]
fn candidates() -> Vec<PathBuf> {
    [
        "google-chrome",
        "chromium",
        "chromium-browser",
        "microsoft-edge",
    ]
    .iter()
    .filter_map(|name| crate::host::process::resolve(name).map(|command| command.path))
    .collect()
}

/// The extra switches a browser needs. The headless shell's separate GPU process exits
/// once a page composites on macOS and Linux, which ends the browser, so that work stays
/// in-process there. `forced` covers a shell behind a wrapper or another name.
fn launch_flags(path: &Path, headless: bool, forced: bool) -> Vec<&'static str> {
    let name = path
        .file_stem()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let shell = name.contains("headless") && name.contains("shell");
    let mut flags = Vec::new();
    if headless && !shell {
        flags.push("--headless=new");
    }
    if forced || (shell && !cfg!(windows)) {
        flags.push("--in-process-gpu");
    }
    flags
}

/// How to start a browser.
#[derive(Clone, Copy, Debug, Default)]
pub struct LaunchOptions {
    pub headless: bool,
    pub in_process_gpu: bool,
}

/// Where a tab stands in its history. Only web pages count, so the blank page every
/// browser starts on is not somewhere to go back to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryState {
    pub url: String,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    back: Option<i64>,
    forward: Option<i64>,
}

fn is_web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Reads `Page.getNavigationHistory`.
fn read_history(reply: &Value) -> HistoryState {
    let empty = Vec::new();
    let entries = reply
        .get("entries")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let current = reply
        .get("currentIndex")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .unwrap_or(0);
    fn url_of(entry: &Value) -> &str {
        entry.get("url").and_then(Value::as_str).unwrap_or("")
    }
    let id_of = |entry: &Value| entry.get("id").and_then(Value::as_i64);
    let back = entries
        .iter()
        .take(current)
        .rev()
        .find(|entry| is_web(url_of(entry)))
        .and_then(id_of);
    let forward = entries
        .iter()
        .skip(current + 1)
        .find(|entry| is_web(url_of(entry)))
        .and_then(id_of);
    HistoryState {
        url: entries.get(current).map(url_of).unwrap_or("").to_owned(),
        can_go_back: back.is_some(),
        can_go_forward: forward.is_some(),
        back,
        forward,
    }
}

/// Tracks real main-document lifecycle, including same-URL reloads.
#[derive(Default)]
struct Document {
    frame: String,
    generation: u64,
    /// An `alert`, `confirm` or `prompt` holds the page; its scripts wait on it.
    dialog: bool,
    /// The main frame has started a navigation or load that has not stopped yet.
    loading: bool,
    /// The isolated world made for the document of this generation.
    world: Option<(u64, i64)>,
}

impl Document {
    fn note(&mut self, event: &Value) -> bool {
        let method = event
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = &event["params"];
        match method {
            "Page.javascriptDialogOpening" => self.dialog = true,
            "Page.javascriptDialogClosed" => self.dialog = false,
            _ => {}
        }
        let main =
            !self.frame.is_empty() && params["frameId"].as_str() == Some(self.frame.as_str());
        match method {
            "Page.frameStartedLoading" | "Page.frameStartedNavigating" if main => {
                self.loading = true
            }
            // A change inside the document has no stop of its own.
            "Page.frameStoppedLoading" | "Page.navigatedWithinDocument" if main => {
                self.loading = false
            }
            _ => {}
        }
        let changed =
            if method == "Page.frameNavigated" && params["frame"].get("parentId").is_none() {
                if let Some(id) = params["frame"]["id"].as_str() {
                    self.frame = id.to_owned();
                }
                self.dialog = false;
                true
            } else {
                matches!(
                    method,
                    "Page.frameStartedLoading"
                        | "Page.frameStartedNavigating"
                        | "Page.navigatedWithinDocument"
                ) && !self.frame.is_empty()
                    && params["frameId"].as_str() == Some(self.frame.as_str())
            };
        if changed {
            self.generation = self.generation.saturating_add(1);
        }
        changed
    }
}

pub struct BrowserSession {
    connection: Connection,
    session_id: String,
    _child: Option<ManagedChild>,
    _stderr: Option<BrowserStderr>,
}

/// The events a preview's bridge reads: file chooser, downloads and console logs.
const KEPT_EVENTS: [&str; 6] = [
    "Page.fileChooserOpened",
    "Browser.downloadWillBegin",
    "Browser.downloadProgress",
    "Runtime.consoleAPICalled",
    "Runtime.exceptionThrown",
    "Log.entryAdded",
];
/// Bounds the kept events; progress of one download only keeps its latest.
const MAX_KEPT: usize = 256;

/// Keeps one bridge event. A download's progress replaces its earlier progress, so a
/// large file cannot fill the list, and past the bound the oldest console event goes
/// first so a console flood cannot evict pending file-chooser or download events.
fn is_console_event(event: &Value) -> bool {
    matches!(
        event.get("method").and_then(Value::as_str),
        Some("Runtime.consoleAPICalled" | "Runtime.exceptionThrown" | "Log.entryAdded")
    )
}

fn keep_event(kept: &mut Vec<Value>, event: Value) {
    let method = event.get("method").and_then(Value::as_str).unwrap_or("");
    if !KEPT_EVENTS.contains(&method) {
        return;
    }
    if method == "Browser.downloadProgress" {
        let guid = event.pointer("/params/guid").cloned();
        kept.retain(|old| {
            old.get("method").and_then(Value::as_str) != Some(method)
                || old.pointer("/params/guid").cloned() != guid
        });
    }
    if kept.len() >= MAX_KEPT {
        let evict = kept.iter().position(is_console_event).unwrap_or(0);
        kept.remove(evict);
    }
    kept.push(event);
}

/// Follows one `Page.navigate` to its `load`. A page may redirect before that load (a
/// `location.replace`, a meta refresh, an auth bounce), so a main-frame commit with a newer
/// loader moves the wait to that loader; the first loader would never load.
struct NavigationWait {
    frame: String,
    /// None for a same-document navigation, which ends on `Page.navigatedWithinDocument`.
    loader: Option<String>,
    /// Earlier queued commits cannot redirect a navigation that has not committed yet.
    requested_committed: bool,
}

impl NavigationWait {
    fn new(frame: &str, loader: Option<&str>) -> Self {
        Self {
            frame: frame.to_owned(),
            loader: loader.map(str::to_owned),
            requested_committed: false,
        }
    }

    /// Whether this event says the navigation is ready.
    fn observe(&mut self, event: &Value) -> bool {
        let params = &event["params"];
        match event["method"].as_str() {
            Some("Page.frameNavigated") => {
                let frame = &params["frame"];
                if self.loader.is_some()
                    && frame.get("parentId").is_none()
                    && frame["id"].as_str() == Some(self.frame.as_str())
                    && let Some(loader) = frame["loaderId"].as_str()
                {
                    if self.loader.as_deref() == Some(loader) {
                        self.requested_committed = true;
                    } else if self.requested_committed {
                        self.loader = Some(loader.to_owned());
                    }
                }
                false
            }
            Some("Page.lifecycleEvent") => {
                params["frameId"].as_str() == Some(self.frame.as_str())
                    && params["name"] == "load"
                    && self.loader.is_some()
                    && params["loaderId"].as_str() == self.loader.as_deref()
            }
            Some("Page.navigatedWithinDocument") => {
                self.loader.is_none() && params["frameId"].as_str() == Some(self.frame.as_str())
            }
            _ => false,
        }
    }
}

mod session;

#[cfg(test)]
mod frame_tests;

#[cfg(test)]
mod dispatch_tests;

#[cfg(test)]
mod tests;
