//! The desktop app's side of Crew's page checks (issue #1912; `docs/crew.md`, "Page checks with a
//! desktop browser"). The service owns no browser, so it asks the shell: this loads one loopback
//! page in a hidden webview with a profile of its own, reads the status the page's own document
//! answered and captures a PNG at the viewport. Nothing else crosses back — no handle, no cookie,
//! no page content — and a failure is one plain sentence.
//!
//! The same crate runs on macOS, where this build has no capture path yet, so the platform part
//! lives in `windows.rs` and `stub.rs`; the rules below are plain Rust and are tested on every OS.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::Deserialize;
use tauri::AppHandle;
use url::Url;

/// The most one image may weigh: the service's own limit, repeated here so an oversized capture
/// is refused before it crosses the channel.
pub const MAX_PNG_BYTES: usize = 16 * 1024 * 1024;

/// The answer's own type on the shell's line channel.
const ANSWER: &str = "page_check_answer";
/// What a job says when its wall clock ran out, whether or not the page was still loading.
const TIMEOUT: &str = "The page ran out of time and was stopped.";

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
}

/// What one job answered. Plain data: a status, an image when one was asked for, or one sentence
/// saying why there is neither.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Report { status: u16, png: Option<Vec<u8>> },
    Failed(String),
}

impl Answer {
    /// The line the service reads, for this job and no other.
    pub fn line(&self, request_id: &str) -> serde_json::Value {
        match self {
            Answer::Report { status, png } => {
                let mut line = serde_json::json!({
                    "type": ANSWER,
                    "request_id": request_id,
                    "status": status,
                });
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

/// Loads one page for the service and answers it. The work runs on a thread of its own: a webview
/// hands its callbacks to the thread that owns it, so the caller never waits here.
pub fn on_request(app: &AppHandle, request: Request) {
    let app = app.clone();
    std::thread::spawn(move || {
        let answer = run(&app, &request);
        crate::tell_core(&app, answer.line(&request.request_id));
    });
}

/// One job, from the address to the answer: refuse anything that is not this machine, read the
/// status the address answered, then load and capture the page if the image was asked for.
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
    let status = match document_status(&url, deadline) {
        Ok(status) => status,
        Err(why) => return Answer::Failed(why),
    };
    let png = if request.screenshot {
        match capture(app, &url, request, deadline) {
            Ok(png) => Some(png),
            Err(why) => return Answer::Failed(why),
        }
    } else {
        None
    };
    Answer::Report { status, png }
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

/// The status the page's own document answered: one plain GET to the same loopback URL, sent once,
/// following no redirect, so the status read is the one that address gave. It runs inside the job's
/// hard limit, so a page that never answers costs the job no more than the limit.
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
    let _ = stream.set_read_timeout(Some(left));
    let _ = stream.set_write_timeout(Some(left));
    let path = if url.path().is_empty() {
        "/"
    } else {
        url.path()
    };
    let query = url
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let host = url
        .host_str()
        .ok_or_else(|| "The page's address has no host.".to_owned())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "The page's address has no port.".to_owned())?;
    let authority = if matches!(url.host(), Some(url::Host::Ipv6(_))) {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let request =
        format!("GET {path}{query} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|_| "The page did not answer.".to_owned())?;
    // The head only: the body is the page the webview loads, and nobody reads it twice.
    let mut head = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => break,
        }
    }
    let text = String::from_utf8_lossy(&head);
    let line = text.lines().next().unwrap_or_default();
    let status = line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| "The page's answer had no status.".to_owned())?;
    (100..600)
        .contains(&status)
        .then_some(status)
        .ok_or_else(|| "The page's answer had no status.".to_owned())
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
pub fn profile_dir(request_id: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "orbyn-page-check-{}-{}",
        std::process::id(),
        plain_id(request_id)
    ))
}

/// The name a job's window carries: plain, unique, and never empty.
pub fn window_label(request_id: &str) -> String {
    format!("page-check-{}", plain_id(request_id))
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

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use self::windows::capture;

#[cfg(not(windows))]
mod stub;
#[cfg(not(windows))]
use self::stub::capture;

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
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
        };
        let line = report.line("a1");
        assert_eq!(line["type"], "page_check_answer");
        assert_eq!(line["request_id"], "a1");
        assert_eq!(line["status"], 200);
        assert!(line["png_base64"].as_str().is_some());
        assert_eq!(line.as_object().unwrap().len(), 4);
        let failed = Answer::Failed("The page did not answer.".to_owned());
        let line = failed.line("a2");
        assert_eq!(line["error"], "The page did not answer.");
        assert!(line.get("png_base64").is_none());
        let report = Answer::Report {
            status: 500,
            png: None,
        };
        assert!(report.line("a3").get("png_base64").is_none());
    }

    #[test]
    fn a_job_with_no_time_left_never_opens_a_page() {
        assert!(time_left(Instant::now() - Duration::from_millis(1)).is_none());
        assert!(time_left(Instant::now() + Duration::from_secs(1)).is_some());
    }
}
