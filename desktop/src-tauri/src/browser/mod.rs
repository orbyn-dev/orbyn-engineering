//! The desktop app's side of Crew's page checks (issue #1912; `docs/crew.md`, "Page checks with a
//! desktop browser"). The service owns no browser, so it asks the shell: this loads one loopback
//! page in a hidden webview with a profile of its own, reads the status that navigation was
//! answered with — the status and the image come from the one navigation — and captures a PNG at
//! the viewport. A job that asks for no image reads the document's status on its own. Nothing else
//! crosses back — no handle, no cookie, no page content — and a failure is one plain sentence.
//!
//! The same crate runs on macOS, where this build has no capture path yet, so the platform part
//! lives in `windows.rs` and `stub.rs`; the rules below are plain Rust and are tested on every OS.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use url::Url;

mod page_js;

/// The most one image may weigh: the service's own limit, repeated here so an oversized capture
/// is refused before it crosses the channel.
pub const MAX_PNG_BYTES: usize = 16 * 1024 * 1024;

/// The answer's own type on the shell's line channel.
const ANSWER: &str = "page_check_answer";
/// What a job says when its wall clock ran out, whether or not the page was still loading.
const TIMEOUT: &str = "The page ran out of time and was stopped.";
/// The most response head one status read may hold, across every block it reads.
const MAX_HEAD_BYTES: usize = 8192;
/// The prefix every page-check window's label carries. The window-state plugin is filtered by it: a
/// check window the plugin restored would be shown and focused over the user's work.
const CHECK_WINDOW: &str = "page-check-";

/// One page job as the service asks for it.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Request {
    /// Names this job, and the answer that answers it.
    pub request_id: String,
    /// A loopback URL; anything else is refused before a page opens.
    pub url: String,
    /// The viewport the page loads at.
    pub viewport: (u32, u32),
    /// Whether the answer carries a PNG.
    pub screenshot: bool,
    /// The job's hard time limit, in milliseconds.
    pub allowed_ms: u64,
    /// How long to listen for console errors after load, in milliseconds; none means the check does
    /// not read the console. Use `console_window`, which clamps it.
    #[serde(default)]
    pub console_ms: Option<u64>,
    /// Whether the answer carries the page's measures.
    #[serde(default)]
    pub metrics: bool,
    /// A script to evaluate in the page, whose JSON value the answer carries.
    #[serde(default)]
    pub probe: Option<String>,
}

/// The longest console listening window a request may ask for, in milliseconds.
pub const MAX_CONSOLE_MS: u64 = 10_000;

impl Request {
    /// The console listening window, clamped to `MAX_CONSOLE_MS`; none when the console is not read.
    #[allow(dead_code)] // the OS capture slices read it
    pub fn console_window(&self) -> Option<Duration> {
        self.console_ms
            .map(|ms| Duration::from_millis(ms.min(MAX_CONSOLE_MS)))
    }
}

/// What this build can serve beyond status and image. The OS capture code decides these; the
/// answer always declares them so the service can tell "not read" from "nothing found".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    pub console: bool,
    pub metrics: bool,
    pub probe: bool,
}

/// The page's measures. A value the page does not expose is `None` and travels as `null`, never `0`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PageMeasures {
    pub total_bytes: Option<u64>,
    pub js_bytes: Option<u64>,
    pub dom_nodes: Option<u64>,
    pub lcp_ms: Option<u64>,
}

/// What one job answered. Plain data: a status, an image when one was asked for, or one sentence
/// saying why there is neither.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Report {
        status: u16,
        png: Option<Vec<u8>>,
        /// What this build can serve; always written.
        caps: Caps,
        /// Written only when present.
        console_errors: Option<Vec<String>>,
        metrics: Option<PageMeasures>,
        probe: Option<serde_json::Value>,
    },
    Failed(String),
}

impl Answer {
    /// The line the service reads, for this job and no other.
    pub fn line(&self, request_id: &str) -> serde_json::Value {
        match self {
            Answer::Report {
                status,
                png,
                caps,
                console_errors,
                metrics,
                probe,
            } => {
                let mut line = serde_json::json!({
                    "type": ANSWER,
                    "request_id": request_id,
                    "status": status,
                    "caps": {
                        "console": caps.console,
                        "metrics": caps.metrics,
                        "probe": caps.probe,
                    },
                });
                if let Some(console_errors) = console_errors {
                    line["console_errors"] = serde_json::json!(console_errors);
                }
                if let Some(metrics) = metrics {
                    line["metrics"] = serde_json::json!(metrics);
                }
                if let Some(probe) = probe {
                    line["probe"] = probe.clone();
                }
                if let Some(png) = png {
                    use base64::Engine;
                    line["png_base64"] = serde_json::Value::String(
                        base64::engine::general_purpose::STANDARD.encode(png),
                    );
                }
                line
            }
            Answer::Failed(why) => serde_json::json!({
                "type": ANSWER,
                "request_id": request_id,
                "error": why,
            }),
        }
    }
}

/// What one capture gave back: the status the page's own navigation was answered with, and the
/// image of that same navigation.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Captured {
    /// The status the navigation was answered with; a `404` is an answer, not a failure.
    pub status: u16,
    /// The PNG, within the job's cap; none when the job did not ask for an image.
    pub png: Option<Vec<u8>>,
    /// The console lines, read from the same navigation; none unless the job asked for them.
    pub console: Option<Vec<String>>,
    /// The page's measures, read from the same navigation; none unless the job asked for them.
    pub metrics: Option<PageMeasures>,
    /// The probe's value, read from the same navigation; none unless the job asked for it.
    pub probe: Option<serde_json::Value>,
}

impl Captured {
    /// A status and an image and nothing else: what the Windows capture gives (and the tests).
    #[cfg(any(windows, test))]
    pub(super) fn with_png(status: u16, png: Vec<u8>) -> Self {
        Self {
            status,
            png: Some(png),
            console: None,
            metrics: None,
            probe: None,
        }
    }
}

/// What this build can serve beyond status and image, declared in every answer. Only the macOS
/// capture reads the console, the measures and the probe; elsewhere nothing is promised.
fn served_caps() -> Caps {
    let served = cfg!(target_os = "macos");
    Caps {
        console: served,
        metrics: served,
        probe: served,
    }
}

/// Whether a job needs a page window: an image always does, and so does any page read this build
/// can serve. A job with none of these keeps the plain document read.
fn needs_page(request: &Request, serves_page_reads: bool) -> bool {
    request.screenshot
        || (serves_page_reads
            && (request.console_ms.is_some() || request.metrics || request.probe.is_some()))
}

/// Loads one page for the service and answers it. The work runs on a thread of its own: a webview
/// hands its callbacks to the thread that owns it, so the caller never waits here.
pub fn on_request(app: &AppHandle, request: Request) {
    let app = app.clone();
    std::thread::spawn(move || {
        let answer = run(&app, &request);
        crate::tell_core(&app, answer.line(&request.request_id));
    });
}

/// One job, from the address to the answer: refuse anything that is not this machine, then read
/// the answer from one navigation — the image's own when one was asked for, and a plain document
/// read when only the status was.
fn run(app: &AppHandle, request: &Request) -> Answer {
    let url = match Url::parse(&request.url) {
        Ok(url) => url,
        Err(_) => return Answer::Failed("The page's address is not a URL.".to_owned()),
    };
    if !is_loopback(&url) {
        return Answer::Failed("The page's address is not on this machine.".to_owned());
    }
    let Some(left) = time_left(deadline(request.allowed_ms)) else {
        return Answer::Failed(TIMEOUT.to_owned());
    };
    let deadline = Instant::now() + left;
    // The status is the one the page's own navigation was answered with. When an image or a page
    // read is asked for, that navigation is the capture's: a second load of the same address could
    // answer with another status and describe a page that is not the one in the image or the read.
    let caps = served_caps();
    if needs_page(request, caps.console) {
        return match capture_within(app, &url, request, deadline) {
            Ok(captured) => Answer::Report {
                status: captured.status,
                png: captured.png,
                caps,
                console_errors: captured.console,
                metrics: captured.metrics,
                probe: captured.probe,
            },
            Err(why) => Answer::Failed(why),
        };
    }
    match document_status(&url, deadline) {
        Ok(status) => Answer::Report {
            status,
            png: None,
            caps,
            console_errors: None,
            metrics: None,
            probe: None,
        },
        Err(why) => Answer::Failed(why),
    }
}

/// The moment this job's hard limit passes, counted from now.
fn deadline(allowed_ms: u64) -> Instant {
    Instant::now() + Duration::from_millis(allowed_ms)
}

/// The time left before the hard limit, or none once it has passed.
fn time_left(deadline: Instant) -> Option<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    (!left.is_zero()).then_some(left)
}

/// Runs the capture beside the job and answers at the hard limit whatever the capture is doing.
///
/// Window creation waits for WebView2 to hand back a controller, and waits with no timeout of its
/// own (`wry 0.57.1`, `wait_with_pump`), so a job that answered only once `build()` returned could
/// sit past its limit with nothing bounding it. The capture therefore runs on a thread of its own
/// and the job answers at the deadline: the limit is the answer's, not the native call's.
///
/// The capture is not cancelled - a native call already inside the runtime cannot be - but it is
/// told the job has answered, and the work it queued for the window's thread asks that again before
/// it loads or captures: a page nobody reads is not loaded, and no image of it is taken. The answer
/// is published before the window and the folder are torn down, because that teardown may spend the
/// rest of the limit waiting for the browser process: a finished capture is never turned into the
/// timeout by its own cleanup. Cleanup therefore *starts* when the creation call returns: until
/// then the folder is held by the runtime process, and `Folder::drop` has not even run to put it on
/// the list. From that point it is attempted again
/// rather than promised: the folder `Folder::drop` cannot remove is remembered on `PENDING`, and
/// every later image job and every browser-process exit whose callback is still registered tries
/// again, so a removal can stay pending past the answer and an attempt can still fail; an exit whose
/// callback has been removed is not observed and starts no sweep. A creation call that never returns
/// at all is the one case neither the answer's guard nor a later attempt can reach; the window and
/// the folder then go when the process does (stated in the pull request, not worked around).
fn capture_within(
    app: &AppHandle,
    url: &Url,
    request: &Request,
    deadline: Instant,
) -> Result<Captured, String> {
    let (answers, answered) = mpsc::channel();
    let ended = Arc::new(AtomicBool::new(false));
    let abandoned = ended.clone();
    let app = app.clone();
    let url = url.clone();
    let request = request.clone();
    std::thread::spawn(move || {
        // The capture publishes its own answer, while it still holds the window and the folder: that
        // teardown may spend the rest of the job's limit waiting for the browser process.
        capture(&app, &url, &request, deadline, abandoned, &answers);
    });
    let Some(left) = time_left(deadline) else {
        ended.store(true, Ordering::SeqCst);
        return Err(TIMEOUT.to_owned());
    };
    match answered.recv_timeout(left) {
        Ok(answer) => captured_in_time(answer, deadline, &ended),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            ended.store(true, Ordering::SeqCst);
            Err(TIMEOUT.to_owned())
        }
        // The capture thread ended without an answer: it panicked, and no page was read.
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            ended.store(true, Ordering::SeqCst);
            Err("The page's window closed before it answered.".to_owned())
        }
    }
}

/// The answer the job reports for a capture that has already answered: the capture's own, unless the
/// limit passed before the job read it.
///
/// The receive can still find a message a capture queued after the deadline - `recv_timeout` looks
/// for a queued message before it notices its wait ran out - so the wait alone does not bound what is
/// reported. A capture read past the deadline is the limit's answer, not the job's success, and the
/// capture is told to stop exactly as the timeout path tells it. A failure is kept as the capture
/// wrote it: it claims no success, and the reason it names is still worth reading.
fn captured_in_time(
    answer: Result<Captured, String>,
    deadline: Instant,
    ended: &AtomicBool,
) -> Result<Captured, String> {
    if answer.is_ok() && time_left(deadline).is_none() {
        ended.store(true, Ordering::SeqCst);
        return Err(TIMEOUT.to_owned());
    }
    answer
}

/// The socket timeout for a wait of `left`: never zero, which the socket reads as "no timeout at
/// all". A remainder under a millisecond is rounded up to one, so every read comes back.
fn socket_time(left: Duration) -> Duration {
    left.max(Duration::from_millis(1))
}

/// True for a window this module made for a page check. The window-state plugin keeps application
/// windows' state and must leave these alone: its restore ends in `show()` and `set_focus()`, which
/// is exactly what a hidden check window must never do.
pub fn is_check_window(label: &str) -> bool {
    label.starts_with(CHECK_WINDOW)
}

/// True for a page the check may load: plain HTTP on this machine, and nothing else. Loopback is
/// an address, not a name that looks like one: `127.0.0.1.example.com` is someone else's host.
pub fn is_loopback(url: &Url) -> bool {
    if url.scheme() != "http" {
        return false;
    }
    match url.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// The status the page's own document answered, for the job that asks for no image: one plain GET
/// to the same loopback URL, sent once, following no redirect, so the status read is the one that
/// address gave. A job that wants an image reads its status from its own capture's navigation
/// instead, so the status always describes the page in the image. It runs inside the job's hard
/// limit, so a page that never answers costs the job no more than the limit.
fn document_status(url: &Url, deadline: Instant) -> Result<u16, String> {
    if time_left(deadline).is_none() {
        return Err(TIMEOUT.to_owned());
    }
    let addresses = url
        .socket_addrs(|| None)
        .map_err(|_| "The page's address cannot be read.".to_owned())?;
    let mut stream = None;
    for address in addresses {
        let Some(left) = time_left(deadline) else {
            return Err(TIMEOUT.to_owned());
        };
        if let Ok(connected) = TcpStream::connect_timeout(&address, left) {
            stream = Some(connected);
            break;
        }
    }
    let mut stream = stream.ok_or_else(|| "The page did not answer.".to_owned())?;
    let left = time_left(deadline).ok_or_else(|| TIMEOUT.to_owned())?;
    let _ = stream.set_read_timeout(Some(socket_time(left)));
    let _ = stream.set_write_timeout(Some(socket_time(left)));
    let path = if url.path().is_empty() {
        "/"
    } else {
        url.path()
    };
    let query = url
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let authority = host_header(url).ok_or_else(|| "The page's address has no host.".to_owned())?;
    let request =
        format!("GET {path}{query} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|_| "The page did not answer.".to_owned())?;
    // The head only: the body is the page the webview loads, and nobody reads it twice. A server
    // may send informational blocks before the final one, so read block by block; the job's limit
    // and the size bound hold across every block.
    let mut head = Vec::with_capacity(512);
    let mut block = 0;
    let mut byte = [0u8; 1];
    loop {
        while !head[block..].ends_with(b"\r\n\r\n") {
            if head.len() >= MAX_HEAD_BYTES {
                return Err("The page's answer had no status.".to_owned());
            }
            // The limit is the job's own, not the socket's: no read may outlive it, and a peer
            // that trickles one byte at a time cannot stretch the loop past it.
            let left = time_left(deadline).ok_or_else(|| TIMEOUT.to_owned())?;
            let _ = stream.set_read_timeout(Some(socket_time(left)));
            match stream.read(&mut byte) {
                Ok(1) => head.push(byte[0]),
                // A socket timer is not the job's limit. Windows can fire one a moment before the
                // `Instant` deadline passes, and the answer belongs to the deadline: asking again
                // leaves the decision to the check above, which no timer can move. Nothing is
                // pushed, so a read that ran out reads as if it never happened.
                Err(waited)
                    if matches!(waited.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    continue;
                }
                // The peer finished, or the connection broke: nothing final came.
                _ => break,
            }
        }
        if !head[block..].ends_with(b"\r\n\r\n") {
            // The peer stopped, or a read ran out with the job's limit: nothing final came.
            return Err(if time_left(deadline).is_none() {
                TIMEOUT.to_owned()
            } else {
                "The page's answer had no status.".to_owned()
            });
        }
        let status = status_of(&head[block..])?;
        if (100..200).contains(&status) {
            // An informational block is not the answer: the final block follows it.
            block = head.len();
            continue;
        }
        return in_time(status, deadline);
    }
}

/// The `Host` header for this address: the host exactly as the URL spells it — an IPv6 host comes
/// back from `host_str()` already inside its brackets — then the port. A second bracket pair would
/// name a different host to any server that checks the header.
fn host_header(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    let port = url.port_or_known_default()?;
    Some(format!("{host}:{port}"))
}

/// The status one complete response block announces.
fn status_of(block: &[u8]) -> Result<u16, String> {
    let text = String::from_utf8_lossy(block);
    let line = text.lines().next().unwrap_or_default();
    line.split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .filter(|status| (100..600).contains(status))
        .ok_or_else(|| "The page's answer had no status.".to_owned())
}

/// The status the job may report, or the limit once it has passed: an answer that arrives after
/// the limit is no answer any more.
fn in_time(status: u16, deadline: Instant) -> Result<u16, String> {
    time_left(deadline)
        .map(|_| status)
        .ok_or_else(|| TIMEOUT.to_owned())
}

/// The request id cut to plain characters, so it can name a folder and a window and nothing else.
fn plain_id(request_id: &str) -> String {
    let plain: String = request_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(64)
        .collect();
    if plain.is_empty() {
        "job".to_owned()
    } else {
        plain
    }
}

/// The profile one job gets: a folder of its own, so no cookie, cache or storage outlives the job
/// that made it. The id is cut to plain characters, so a request cannot name a folder elsewhere.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn profile_dir(request_id: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "orbyn-page-check-{}-{}",
        std::process::id(),
        plain_id(request_id)
    ))
}

/// The name a job's window carries: plain, unique, and never empty.
pub fn window_label(request_id: &str) -> String {
    format!("{CHECK_WINDOW}{}", plain_id(request_id))
}

/// The width and height a PNG announces in its own header, so a capture of another size than the
/// viewport the check named is refused rather than kept as evidence.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((width, height))
}

/// The image the service may keep: a real PNG within the limit, and never a partial one.
pub fn checked_png(bytes: Vec<u8>, limit: usize) -> Result<Vec<u8>, String> {
    if bytes.len() > limit {
        return Err("The page's image was larger than the limit.".to_owned());
    }
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("The page's image was not a PNG.".to_owned());
    }
    Ok(bytes)
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use self::macos::capture;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use self::windows::capture;

#[cfg(not(any(windows, target_os = "macos")))]
mod stub;
#[cfg(not(any(windows, target_os = "macos")))]
use self::stub::capture;

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn only_a_page_check_window_is_kept_out_of_the_window_state() {
        // The predicate the window-state plugin is configured with: the job's own hidden window is
        // left out, and every application window keeps its saved state.
        assert!(is_check_window(&window_label("job-1")));
        assert!(window_label("job-1").starts_with("page-check-"));
        assert!(!is_check_window("main"));
        assert!(!is_check_window("preview-746872656164-746162"));
        assert!(!is_check_window(""));
    }

    #[test]
    fn a_socket_wait_is_never_open_ended() {
        // A zero timeout is the socket's "wait forever", so every wait is at least a millisecond: a
        // read always comes back and the deadline, not the socket, decides the answer.
        assert_eq!(socket_time(Duration::ZERO), Duration::from_millis(1));
        assert_eq!(
            socket_time(Duration::from_micros(200)),
            Duration::from_millis(1)
        );
        assert_eq!(socket_time(Duration::from_secs(2)), Duration::from_secs(2));
    }

    #[test]
    fn only_plain_http_on_this_machine_loads() {
        assert!(is_loopback(&url("http://127.0.0.1:5173/")));
        assert!(is_loopback(&url("http://127.5.5.5:1/index.html")));
        assert!(is_loopback(&url("http://localhost:8080/x?y=1")));
        assert!(is_loopback(&url("http://[::1]:9/")));
        // A name that looks loopback is someone else's host, and https is not this check's.
        assert!(!is_loopback(&url("http://127.0.0.1.evil.com/")));
        assert!(!is_loopback(&url("http://10.0.0.1:80/")));
        assert!(!is_loopback(&url("https://127.0.0.1:443/")));
        assert!(!is_loopback(&url("file:///etc/passwd")));
        assert!(!is_loopback(&url("about:blank")));
    }

    #[test]
    fn a_redirect_that_leaves_this_machine_is_refused() {
        // The navigation rule, applied to what a page would be redirected to.
        let landing = url("https://example.com/landing");
        assert!(!is_loopback(&landing));
        assert!(is_loopback(&url("http://127.0.0.1:5173/landing")));
    }

    #[test]
    fn the_status_is_the_one_that_address_answered() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for answer in [
                "HTTP/1.1 204 No Content\r\n\r\n",
                "HTTP/1.1 301 Moved\r\n\r\n",
            ] {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut request = [0u8; 1024];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        assert_eq!(
            document_status(&url(&format!("http://127.0.0.1:{port}/page")), deadline),
            Ok(204)
        );
        // The redirect is not followed: the status is the one this address gave.
        assert_eq!(
            document_status(&url(&format!("http://127.0.0.1:{port}/moved")), deadline),
            Ok(301)
        );
    }

    #[test]
    fn a_page_nobody_answers_is_a_failure_and_never_a_status() {
        // Port 1 on loopback: nothing listens there on a test machine.
        let deadline = Instant::now() + Duration::from_secs(2);
        let outcome = document_status(&url("http://127.0.0.1:1/"), deadline);
        assert!(outcome.is_err(), "{outcome:?}");
        // A limit that has already passed is the limit, not a request.
        let past = Instant::now() - Duration::from_millis(1);
        assert_eq!(
            document_status(&url("http://127.0.0.1:1/"), past),
            Err(TIMEOUT.to_owned())
        );
    }

    #[test]
    fn an_image_over_the_limit_is_refused_whole() {
        const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest-of-image";
        assert_eq!(checked_png(PNG.to_vec(), PNG.len()), Ok(PNG.to_vec()));
        assert!(checked_png(PNG.to_vec(), PNG.len() - 1).is_err());
        assert!(checked_png(b"not a png".to_vec(), MAX_PNG_BYTES).is_err());
    }

    #[test]
    fn the_image_size_is_read_from_the_png_header() {
        let header = |width: u32, height: u32| {
            let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
            bytes.extend_from_slice(&13u32.to_be_bytes());
            bytes.extend_from_slice(b"IHDR");
            bytes.extend_from_slice(&width.to_be_bytes());
            bytes.extend_from_slice(&height.to_be_bytes());
            bytes
        };
        assert_eq!(png_size(&header(1280, 800)), Some((1280, 800)));
        assert_eq!(png_size(&header(1, 2)), Some((1, 2)));
        assert!(png_size(b"not a png at all, not even close").is_none());
    }

    #[test]
    fn a_refused_page_still_carries_its_status_and_the_image_of_that_navigation() {
        // A 404 is the page's answer, not a failure: the status travels with the image of the same
        // navigation. Only a transport failure is reported as one, and it carries no status.
        let answer = Answer::Report {
            status: 404,
            png: Some(b"\x89PNG\r\n\x1a\nx".to_vec()),
            caps: Caps::default(),
            console_errors: None,
            metrics: None,
            probe: None,
        };
        let line = answer.line("a4");
        assert_eq!(line["status"], 404);
        assert!(line["png_base64"].as_str().is_some());
        let failed = Answer::Failed("The page's window could not be opened.".to_owned());
        let line = failed.line("a5");
        assert!(line.get("status").is_none());
        assert!(line.get("png_base64").is_none());
    }

    #[test]
    fn every_job_gets_a_profile_of_its_own_and_never_one_outside_the_temp_folder() {
        let first = profile_dir("01j0");
        let second = profile_dir("01j1");
        assert_ne!(first, second);
        assert_eq!(first.parent(), Some(std::env::temp_dir().as_path()));
        // A request cannot name a folder elsewhere.
        let hostile = profile_dir("../../windows/system32");
        assert_eq!(hostile.parent(), Some(std::env::temp_dir().as_path()));
        let unnamed = profile_dir("");
        assert_eq!(
            unnamed.file_name().unwrap().to_string_lossy(),
            format!("orbyn-page-check-{}-job", std::process::id())
        );
    }

    #[test]
    fn an_answer_names_its_own_job_and_carries_nothing_else() {
        let report = Answer::Report {
            status: 200,
            png: Some(b"\x89PNG\r\n\x1a\nx".to_vec()),
            caps: Caps::default(),
            console_errors: None,
            metrics: None,
            probe: None,
        };
        let line = report.line("a1");
        assert_eq!(line["type"], "page_check_answer");
        assert_eq!(line["request_id"], "a1");
        assert_eq!(line["status"], 200);
        assert!(line["png_base64"].as_str().is_some());
        assert_eq!(line.as_object().unwrap().len(), 5);
        let failed = Answer::Failed("The page did not answer.".to_owned());
        let line = failed.line("a2");
        assert_eq!(line["error"], "The page did not answer.");
        assert!(line.get("png_base64").is_none());
        let report = Answer::Report {
            status: 500,
            png: None,
            caps: Caps::default(),
            console_errors: None,
            metrics: None,
            probe: None,
        };
        assert!(report.line("a3").get("png_base64").is_none());
    }

    fn bare(caps: Caps) -> Answer {
        Answer::Report {
            status: 200,
            png: None,
            caps,
            console_errors: None,
            metrics: None,
            probe: None,
        }
    }

    #[test]
    fn caps_are_always_written_and_optional_fields_only_when_present() {
        let line = bare(Caps::default()).line("c1");
        assert_eq!(
            line["caps"],
            serde_json::json!({"console": false, "metrics": false, "probe": false})
        );
        for key in ["console_errors", "metrics", "probe", "png_base64"] {
            assert!(line.get(key).is_none(), "{key} must be absent");
        }
        let full = Answer::Report {
            status: 200,
            png: None,
            caps: Caps {
                console: true,
                metrics: true,
                probe: true,
            },
            console_errors: Some(vec![]),
            metrics: Some(PageMeasures {
                total_bytes: Some(10),
                js_bytes: None,
                dom_nodes: Some(3),
                lcp_ms: None,
            }),
            probe: Some(serde_json::json!({"ok": true})),
        };
        let line = full.line("c2");
        assert_eq!(line["caps"]["console"], true);
        assert_eq!(line["console_errors"], serde_json::json!([]));
        assert_eq!(line["probe"], serde_json::json!({"ok": true}));
        assert_eq!(line["metrics"]["total_bytes"], 10);
        assert_eq!(line["metrics"]["dom_nodes"], 3);
    }

    #[test]
    fn an_unknown_measure_travels_as_null_never_zero() {
        let report = Answer::Report {
            status: 200,
            png: None,
            caps: Caps::default(),
            console_errors: None,
            metrics: Some(PageMeasures::default()),
            probe: None,
        };
        let line = report.line("c3");
        for key in ["total_bytes", "js_bytes", "dom_nodes", "lcp_ms"] {
            assert!(line["metrics"][key].is_null(), "{key} must be null");
        }
    }

    #[test]
    fn a_request_without_the_new_fields_still_reads_and_the_console_window_is_clamped() {
        let old: Request = serde_json::from_str(
            r#"{"request_id":"r","url":"http://127.0.0.1/","viewport":[1,2],"screenshot":false,"allowed_ms":5}"#,
        )
        .unwrap();
        assert_eq!(old.console_ms, None);
        assert!(!old.metrics);
        assert_eq!(old.probe, None);
        assert_eq!(old.console_window(), None);
        let asked: Request = serde_json::from_str(
            r#"{"request_id":"r","url":"http://127.0.0.1/","viewport":[1,2],"screenshot":false,"allowed_ms":5,"console_ms":99999,"metrics":true,"probe":"1+1"}"#,
        )
        .unwrap();
        assert_eq!(asked.console_window(), Some(Duration::from_millis(10_000)));
        assert!(asked.metrics);
        assert_eq!(asked.probe.as_deref(), Some("1+1"));
    }

    #[test]
    fn a_page_read_needs_a_window_only_where_it_can_be_served() {
        let request = |screenshot, console_ms, metrics, probe: Option<&str>| Request {
            request_id: "r".to_owned(),
            url: "http://127.0.0.1/".to_owned(),
            viewport: (1280, 800),
            screenshot,
            allowed_ms: 5,
            console_ms,
            metrics,
            probe: probe.map(str::to_owned),
        };
        // A plain job keeps the plain document read everywhere.
        assert!(!needs_page(&request(false, None, false, None), true));
        assert!(!needs_page(&request(false, None, false, None), false));
        // An image always needs the window.
        assert!(needs_page(&request(true, None, false, None), false));
        assert!(needs_page(&request(true, None, false, None), true));
        // Each page read needs it where this build serves them, and keeps today's path elsewhere.
        for asked in [
            request(false, Some(0), false, None),
            request(false, None, true, None),
            request(false, None, false, Some("1")),
        ] {
            assert!(needs_page(&asked, true));
            assert!(!needs_page(&asked, false));
        }
    }

    #[test]
    fn caps_declare_what_this_build_serves() {
        let caps = served_caps();
        let served = cfg!(target_os = "macos");
        assert_eq!(
            (caps.console, caps.metrics, caps.probe),
            (served, served, served)
        );
    }

    #[test]
    fn a_job_with_no_time_left_never_opens_a_page() {
        assert!(time_left(Instant::now() - Duration::from_millis(1)).is_none());
        assert!(time_left(Instant::now() + Duration::from_secs(1)).is_some());
    }

    #[test]
    fn the_host_header_names_the_host_and_the_port_for_every_shape() {
        // An IPv6 host comes back from `host_str()` already bracketed; a second pair would name a
        // different host to any server that checks the header.
        assert_eq!(
            host_header(&url("http://[::1]:5173/")),
            Some("[::1]:5173".to_owned())
        );
        assert_eq!(
            host_header(&url("http://127.0.0.1:5173/")),
            Some("127.0.0.1:5173".to_owned())
        );
        assert_eq!(
            host_header(&url("http://localhost:8080/index.html")),
            Some("localhost:8080".to_owned())
        );
    }

    #[test]
    fn the_request_names_the_address_it_asks_for_in_its_host_header() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (requests, heard) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = [0u8; 1024];
            let read = stream.read(&mut request).unwrap_or(0);
            let _ = requests.send(String::from_utf8_lossy(&request[..read]).into_owned());
            let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\n\r\n");
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        assert_eq!(
            document_status(&url(&format!("http://127.0.0.1:{port}/page?x=1")), deadline),
            Ok(204)
        );
        let request = heard.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            request.starts_with("GET /page?x=1 HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(
            request.contains(&format!("Host: 127.0.0.1:{port}\r\n")),
            "{request}"
        );
    }

    #[test]
    fn an_informational_block_is_read_past_to_the_final_status() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for answer in [
                "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
                // Informational only: no final answer came, so there is no status to report.
                "HTTP/1.1 103 Early Hints\r\n\r\n",
            ] {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut request = [0u8; 1024];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        assert_eq!(
            document_status(&url(&format!("http://127.0.0.1:{port}/page")), deadline),
            Ok(200)
        );
        assert_eq!(
            document_status(&url(&format!("http://127.0.0.1:{port}/hints")), deadline),
            Err("The page's answer had no status.".to_owned())
        );
    }

    #[test]
    fn a_peer_that_trickles_past_the_deadline_is_the_timeout() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            // One byte every 20 ms: each gap is far shorter than the job's limit, so only a limit
            // checked before every read stops the loop reading the whole answer and reporting it.
            let mut answer = b"HTTP/1.1 200 OK\r\n".to_vec();
            for pad in 0..20 {
                answer.extend_from_slice(format!("X-Pad-{pad}: {}\r\n", "p".repeat(16)).as_bytes());
            }
            answer.extend_from_slice(b"\r\n");
            for byte in answer {
                if stream.write_all(&[byte]).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let deadline = Instant::now() + Duration::from_millis(300);
        assert_eq!(
            document_status(&url(&format!("http://127.0.0.1:{port}/")), deadline),
            Err(TIMEOUT.to_owned())
        );
    }

    #[test]
    fn a_status_that_arrives_after_the_limit_is_never_reported() {
        // The decision point: a parsed status is reported only while the job still has time.
        assert_eq!(
            in_time(200, Instant::now() + Duration::from_secs(1)),
            Ok(200)
        );
        assert_eq!(
            in_time(200, Instant::now() - Duration::from_millis(1)),
            Err(TIMEOUT.to_owned())
        );
        // A peer that answers only after the limit is that limit, not the status it sent. The order
        // is this test's, not the clock's: the peer sends its status only once this side has already
        // answered, so no socket timer and no deadline can decide the answer by firing first.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (send_status, late) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            // Nothing goes out while the job runs: the status waits for this side's answer.
            let _ = late.recv_timeout(Duration::from_secs(10));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
        });
        let deadline = Instant::now() + Duration::from_millis(100);
        assert_eq!(
            document_status(&url(&format!("http://127.0.0.1:{port}/")), deadline),
            Err(TIMEOUT.to_owned())
        );
        let _ = send_status.send(());
    }

    #[test]
    fn a_capture_read_after_the_limit_is_never_reported_as_a_success() {
        // The whole capture is a native webview, so the decision the job makes about its answer is
        // fixed here: the receive can return a message a capture queued after the deadline, and a
        // report read then must not be the job's success.
        let captured = || Captured::with_png(200, b"\x89PNG\r\n\x1a\nx".to_vec());
        // Time left when the answer arrived: the capture's own answer, as it always was.
        let ended = AtomicBool::new(false);
        assert_eq!(
            captured_in_time(
                Ok(captured()),
                Instant::now() + Duration::from_secs(1),
                &ended
            ),
            Ok(captured())
        );
        assert!(!ended.load(Ordering::SeqCst));
        // The limit passed before the answer was read: the job reports its own limit instead, and
        // leaves the state the timeout path leaves so the abandoned capture starts no more work.
        let ended = AtomicBool::new(false);
        assert_eq!(
            captured_in_time(
                Ok(captured()),
                Instant::now() - Duration::from_millis(1),
                &ended
            ),
            Err(TIMEOUT.to_owned())
        );
        assert!(ended.load(Ordering::SeqCst));
        // A failure claims no success, so it keeps its own words whenever it was read.
        let left = "The page tried to leave this machine.";
        let ended = AtomicBool::new(false);
        assert_eq!(
            captured_in_time(
                Err(left.to_owned()),
                Instant::now() - Duration::from_millis(1),
                &ended
            ),
            Err(left.to_owned())
        );
        assert!(!ended.load(Ordering::SeqCst));
    }

    #[test]
    fn a_peer_that_stops_before_the_limit_has_no_status() {
        // The other outcome of the same read, fixed the same way: the peer closes while the job still
        // has ten seconds, so neither a socket timer nor the deadline can turn this into the timeout,
        // and the only answer left is that no status ever came. A check can tell the two apart.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            // Closed without a byte of answer.
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        assert_eq!(
            document_status(&url(&format!("http://127.0.0.1:{port}/")), deadline),
            Err("The page's answer had no status.".to_owned())
        );
    }
}
