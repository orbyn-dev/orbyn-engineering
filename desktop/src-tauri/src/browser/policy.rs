//! Pure navigation, capture, and page-read policies shared across the browser capture backends.
//!
//! Plain Rust, compiled on every target and covered by unit tests on both macOS and Windows.

#[cfg(any(target_os = "macos", windows, test))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(target_os = "macos", windows, test))]
use std::sync::{Mutex, MutexGuard};
#[cfg(any(target_os = "macos", windows, test))]
use std::time::Duration;
#[cfg(any(target_os = "macos", windows, test))]
use std::time::Instant;

use url::Url;

#[cfg(any(windows, test))]
use super::page_js::{
    MAX_PROBE_TEXT_BYTES, MEASURE, READ_CONSOLE, parse_console, parse_measures, parse_probe,
    wrap_probe,
};
#[cfg(any(windows, test))]
use super::{PageMeasures, Request};
#[cfg(any(target_os = "macos", windows, test))]
use super::{checked_png, png_size, time_left};

/// The document the job's window opens on: no host, no network, and the only navigation that is not
/// the page's own.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) const START: &str = "about:blank";

/// What a job says when it was stopped because a navigation, or a frame's, left this machine.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) const LEFT: &str = "The page tried to leave this machine.";

/// What a job says when the page navigated again after the load it reports and before its image:
/// the image would show a document the status does not belong to.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) const MOVED: &str = "The page navigated again before its image could be taken.";

/// What a job says when an HTTP response names no usable status.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) const NO_STATUS: &str = "The page's answer had no status.";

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

/// True for a URL that is plain HTTP on this machine. The navigation rule, in one place.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) fn loopback_text(text: &str) -> bool {
    Url::parse(text)
        .map(|url| is_loopback(&url))
        .unwrap_or(false)
}

/// Where a redirect points, resolved against the address that answered it. A `Location` that cannot
/// be read, or cannot be resolved, is no loopback target: the redirect is refused.
#[cfg(any(target_os = "macos", test))]
pub(super) fn redirect_target(from: Option<&str>, location: &str) -> Option<Url> {
    Url::parse(from?).ok()?.join(location).ok()
}

/// True when a redirect from `from` to `location` stays on this machine.
#[cfg(any(target_os = "macos", test))]
pub(super) fn redirect_allowed(from: Option<&str>, location: &str) -> bool {
    redirect_target(from, location).is_some_and(|target| is_loopback(&target))
}

/// The status an HTTP response announces, or the one plain sentence for a response without one.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) fn http_status(code: i64) -> Result<u16, String> {
    if (100..600).contains(&code) {
        u16::try_from(code).map_err(|_| NO_STATUS.to_owned())
    } else {
        Err(NO_STATUS.to_owned())
    }
}

/// The bytes of the image the job may keep: whole, within the limit, and exactly the viewport the
/// check named. An empty or oversized image is refused with one sentence, never passed on in part.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) fn checked_capture(
    png: Vec<u8>,
    viewport: (u32, u32),
    limit: usize,
) -> Result<Vec<u8>, String> {
    if png.is_empty() {
        return Err("The page's image could not be read.".to_owned());
    }
    let png = checked_png(png, limit)?;
    let size = png_size(&png);
    if size != Some(viewport) {
        return Err(format!(
            "The page was captured at {}x{} instead of {}x{}.",
            size.map_or(0, |size| size.0),
            size.map_or(0, |size| size.1),
            viewport.0,
            viewport.1,
        ));
    }
    Ok(png)
}

/// True once the job's answer has gone or its limit has passed: work started now is read by nobody.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) fn stopped(deadline: Instant, ended: &AtomicBool) -> bool {
    ended.load(Ordering::SeqCst) || time_left(deadline).is_none()
}

/// Acquires a mutex guard even if a prior holder panicked: used only for plain state machines and
/// lists where no invariant can be left half-written.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What a job says when the page's console could not be read.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) const CONSOLE_FAILED: &str = "The page's console could not be read.";
/// What a job says when the page could not be measured.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) const MEASURES_FAILED: &str = "The page could not be measured.";
/// What a job says when the probe could not run, or was refused for its size.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) const PROBE_FAILED: &str = "The page probe could not run.";

/// The time the job keeps back from its limit for reading the page after the console window, so a
/// window as long as the limit cannot leave the read with nothing.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) const READ_MARGIN: Duration = Duration::from_millis(500);

/// What the job reads from the page after its load, decided once from the request.
#[cfg(any(windows, test))]
pub(super) struct Wanted {
    /// How long to listen for console errors, already clamped; none means the console is not read.
    pub(super) console: Option<Duration>,
    pub(super) metrics: bool,
    /// The probe wrapped as one guarded expression.
    pub(super) probe: Option<String>,
}

#[cfg(any(windows, test))]
impl Wanted {
    /// A probe over its limit is refused here, before a window is opened.
    pub(super) fn of(request: &Request) -> Result<Self, String> {
        let probe = match request.probe.as_deref() {
            Some(text) => Some(wrap_probe(text).map_err(|_| PROBE_FAILED.to_owned())?),
            None => None,
        };
        Ok(Self {
            console: request.console_window(),
            metrics: request.metrics,
            probe,
        })
    }

    pub(super) fn any(&self) -> bool {
        self.console.is_some() || self.metrics || self.probe.is_some()
    }

    /// The fixed scripts to run, in the order they are asked.
    pub(super) fn scripts(&self) -> Vec<(Slot, String)> {
        let mut scripts = Vec::new();
        if self.console.is_some() {
            scripts.push((Slot::Console, READ_CONSOLE.to_owned()));
        }
        if self.metrics {
            scripts.push((Slot::Measures, MEASURE.to_owned()));
        }
        if let Some(probe) = &self.probe {
            scripts.push((Slot::Probe, probe.clone()));
        }
        scripts
    }
}

/// Which script a reply belongs to.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    Console,
    Measures,
    Probe,
}

/// The replies to the fixed scripts, each already decoded to the script's own JSON text, or none
/// when the script failed, was never answered or returned anything but a string.
#[cfg(any(windows, test))]
#[derive(Debug, Default)]
pub(super) struct Replies {
    pub(super) console: Option<String>,
    pub(super) measures: Option<String>,
    pub(super) probe: Option<String>,
}

#[cfg(any(windows, test))]
pub(super) type Read = (
    Option<Vec<String>>,
    Option<PageMeasures>,
    Option<serde_json::Value>,
);

/// The longest window the job listens for console errors: the one the request named, never past its
/// limit, and with the read's margin kept back.
#[cfg(any(target_os = "macos", windows, test))]
pub(super) fn listening_window(window: Duration, left: Duration) -> Duration {
    window.min(left.saturating_sub(READ_MARGIN))
}

/// The one layer WebView2 adds around a script's result: it hands back the result as JSON, so a
/// script that returns a string arrives as a JSON string literal holding that string. Anything that
/// is not a string literal - `null` for `undefined`, a number, an object - is no reply.
#[cfg(any(windows, test))]
pub(super) fn unwrap_script_result(raw: &str) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(raw).ok()? {
        serde_json::Value::String(text) => Some(text),
        _ => None,
    }
}

/// The answer's fields from the scripts' replies, each only when asked for. A reply that is missing,
/// or that the page's own parser refuses, fails the job with that script's fixed sentence.
#[cfg(any(windows, test))]
pub(super) fn answers_from(wanted: &Wanted, replies: Replies) -> Result<Read, String> {
    let console = if wanted.console.is_some() {
        let text = replies.console.ok_or_else(|| CONSOLE_FAILED.to_owned())?;
        // The console is a JSON array of lines; anything else is not the recorder's answer.
        if !serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|value| value.is_array()) {
            return Err(CONSOLE_FAILED.to_owned());
        }
        Some(parse_console(&text))
    } else {
        None
    };
    let metrics = if wanted.metrics {
        let text = replies.measures.ok_or_else(|| MEASURES_FAILED.to_owned())?;
        if !serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|value| value.is_object()) {
            return Err(MEASURES_FAILED.to_owned());
        }
        Some(parse_measures(&text))
    } else {
        None
    };
    let probe = if wanted.probe.is_some() {
        let text = replies.probe.ok_or_else(|| PROBE_FAILED.to_owned())?;
        let value =
            parse_probe(&text, MAX_PROBE_TEXT_BYTES).ok_or_else(|| PROBE_FAILED.to_owned())?;
        // The wrapper's own marker: the probe threw, so no result was read.
        if value.get("__probe_error").is_some() {
            return Err(PROBE_FAILED.to_owned());
        }
        Some(value)
    } else {
        None
    };
    Ok((console, metrics, probe))
}

#[cfg(test)]
mod tests {
    use super::super::MAX_PNG_BYTES;
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.push(0);
        bytes
    }

    fn asked(console: bool, metrics: bool, probe: bool) -> Wanted {
        Wanted::of(&Request {
            request_id: "r".to_owned(),
            url: "http://127.0.0.1/".to_owned(),
            viewport: (1280, 800),
            screenshot: false,
            allowed_ms: 1000,
            console_ms: console.then_some(50),
            metrics,
            probe: probe.then(|| "document.title".to_owned()),
        })
        .unwrap()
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
    fn only_plain_http_on_this_machine_is_a_navigation() {
        assert!(loopback_text("http://127.0.0.1:5173/"));
        assert!(loopback_text("http://127.0.0.1/"));
        // `is_loopback` accepts the whole 127.0.0.0/8 block, not just one address.
        assert!(loopback_text("http://127.5.5.5:1/"));
        assert!(loopback_text("http://localhost:8080/page"));
        assert!(loopback_text("http://localhost/"));
        assert!(loopback_text("http://[::1]:9/"));
        assert!(loopback_text("http://[::1]/"));
        assert!(!loopback_text("https://127.0.0.1:443/"));
        assert!(!loopback_text("http://127.0.0.1.example.com/"));
        // User info before an `@` names a different host, however loopback it looks.
        assert!(!loopback_text("http://127.0.0.1:80@evil.com/"));
        assert!(!loopback_text("http://localhost:80@evil.com/"));
        assert!(!loopback_text("http://localhostx/"));
        assert!(!loopback_text("https://example.com/"));
        assert!(!loopback_text("http://10.0.0.1/"));
        assert!(!loopback_text("file:///etc/passwd"));
        assert!(!loopback_text("about:blank"));
        assert!(!loopback_text(""));
    }

    #[test]
    fn a_redirect_is_judged_by_where_it_goes_not_where_it_started() {
        let from = Some("http://127.0.0.1:5173/start");
        assert_eq!(
            redirect_target(from, "/next"),
            Some(url("http://127.0.0.1:5173/next"))
        );
        assert!(redirect_allowed(from, "next"));
        assert!(redirect_allowed(Some("http://localhost:8080/"), "/x"));
        // An absolute or protocol-relative redirect off this machine is refused, as is a scheme
        // the check never loads.
        assert!(!redirect_allowed(from, "https://example.com/landing"));
        assert!(!redirect_allowed(from, "//example.com/landing"));
        assert!(!redirect_allowed(from, "https://127.0.0.1:443/"));
        assert!(!redirect_allowed(from, "file:///etc/passwd"));
        // A redirect with nowhere to resolve, or a base that is not a URL, has no allowed target.
        assert!(!redirect_allowed(None, "/next"));
        assert!(!redirect_allowed(Some("not a url"), "/next"));
    }

    #[test]
    fn an_http_status_must_be_in_range() {
        assert_eq!(http_status(200), Ok(200));
        assert_eq!(http_status(404), Ok(404));
        assert_eq!(http_status(99), Err(NO_STATUS.to_owned()));
        assert_eq!(http_status(600), Err(NO_STATUS.to_owned()));
        assert_eq!(http_status(1000), Err(NO_STATUS.to_owned()));
    }

    #[test]
    fn a_capture_is_kept_whole_and_only_at_the_viewport() {
        let image = png(1280, 800);
        assert_eq!(
            checked_capture(image.clone(), (1280, 800), image.len()),
            Ok(image.clone())
        );
        // One byte over the cap is refused whole, never handed on in part.
        assert_eq!(
            checked_capture(image.clone(), (1280, 800), image.len() - 1),
            Err("The page's image was larger than the limit.".to_owned())
        );
        // An empty or non-PNG capture is not an image.
        assert_eq!(
            checked_capture(Vec::new(), (1280, 800), MAX_PNG_BYTES),
            Err("The page's image could not be read.".to_owned())
        );
        assert_eq!(
            checked_capture(b"not a png".to_vec(), (1280, 800), MAX_PNG_BYTES),
            Err("The page's image was not a PNG.".to_owned())
        );
        // An image of another size is refused rather than kept as evidence for this viewport.
        assert_eq!(
            checked_capture(png(640, 400), (1280, 800), MAX_PNG_BYTES),
            Err("The page was captured at 640x400 instead of 1280x800.".to_owned())
        );
    }

    #[test]
    fn a_job_that_has_answered_or_run_out_loads_nothing_and_takes_no_image() {
        // The decision both queued callbacks make for themselves, because the answer is made on
        // another thread while they wait: a job with time left and no answer keeps working.
        assert!(!stopped(
            Instant::now() + Duration::from_secs(5),
            &AtomicBool::new(false)
        ));
        // The job has answered - the caller stopped waiting - so nothing started now is read.
        assert!(stopped(
            Instant::now() + Duration::from_secs(5),
            &AtomicBool::new(true)
        ));
        // The limit passed while the callback was queued: the same, with time left in neither.
        assert!(stopped(
            Instant::now() - Duration::from_millis(1),
            &AtomicBool::new(false)
        ));
    }

    #[test]
    fn a_script_result_is_decoded_one_layer_and_only_a_string_is_a_reply() {
        // The runtime hands back JSON: a string result is a JSON string literal around the script's own JSON.
        assert_eq!(
            unwrap_script_result(r#""[\"boom\"]""#),
            Some(r#"["boom"]"#.to_owned())
        );
        assert_eq!(unwrap_script_result(r#""[]""#), Some("[]".to_owned()));
        // `undefined` arrives as `null`; numbers, objects and garbage are not replies either.
        assert_eq!(unwrap_script_result("null"), None);
        assert_eq!(unwrap_script_result("42"), None);
        assert_eq!(unwrap_script_result(r#"{"a":1}"#), None);
        assert_eq!(unwrap_script_result("not json"), None);
        assert_eq!(unwrap_script_result(""), None);
    }

    #[test]
    fn replies_become_only_the_fields_that_were_asked_for() {
        let replies = || Replies {
            console: Some(r#"["boom"]"#.to_owned()),
            measures: Some(
                r#"{"total_bytes":10,"js_bytes":4,"dom_nodes":3,"lcp_ms":null}"#.to_owned(),
            ),
            probe: Some(r#"{"a":1}"#.to_owned()),
        };
        let (console, metrics, probe) = answers_from(&asked(true, true, true), replies()).unwrap();
        assert_eq!(console, Some(vec!["boom".to_owned()]));
        assert_eq!(metrics.unwrap().dom_nodes, Some(3));
        assert_eq!(probe, Some(serde_json::json!({"a": 1})));
        let (console, metrics, probe) =
            answers_from(&asked(false, true, false), replies()).unwrap();
        assert!(console.is_none() && probe.is_none() && metrics.is_some());
        assert_eq!(
            answers_from(&asked(false, false, false), Replies::default()).unwrap(),
            (None, None, None)
        );
    }

    #[test]
    fn a_missing_or_unreadable_reply_fails_with_the_fixed_sentence() {
        assert_eq!(
            answers_from(&asked(true, false, false), Replies::default()),
            Err(CONSOLE_FAILED.to_owned())
        );
        assert_eq!(
            answers_from(
                &asked(true, false, false),
                Replies {
                    console: Some("{}".to_owned()),
                    ..Replies::default()
                }
            ),
            Err(CONSOLE_FAILED.to_owned())
        );
        assert_eq!(
            answers_from(&asked(false, true, false), Replies::default()),
            Err(MEASURES_FAILED.to_owned())
        );
        assert_eq!(
            answers_from(
                &asked(false, true, false),
                Replies {
                    measures: Some("[]".to_owned()),
                    ..Replies::default()
                }
            ),
            Err(MEASURES_FAILED.to_owned())
        );
        assert_eq!(
            answers_from(&asked(false, false, true), Replies::default()),
            Err(PROBE_FAILED.to_owned())
        );
        assert_eq!(
            answers_from(
                &asked(false, false, true),
                Replies {
                    probe: Some("not json".to_owned()),
                    ..Replies::default()
                }
            ),
            Err(PROBE_FAILED.to_owned())
        );
    }

    #[test]
    fn a_probe_that_threw_fails_with_the_fixed_sentence() {
        let threw = |text: &str| {
            answers_from(
                &asked(false, false, true),
                Replies {
                    probe: Some(text.to_owned()),
                    ..Replies::default()
                },
            )
        };
        assert_eq!(
            threw(r#"{"__probe_error":"ReferenceError: x is not defined"}"#),
            Err(PROBE_FAILED.to_owned())
        );
        // A probe's own object without the marker is its value, and a non-object is never the marker.
        assert_eq!(
            threw(r#"{"a":1}"#).unwrap().2,
            Some(serde_json::json!({"a": 1}))
        );
        assert_eq!(threw("[1]").unwrap().2, Some(serde_json::json!([1])));
    }

    #[test]
    fn a_probe_over_its_limit_is_refused_before_a_window_opens() {
        let mut request = Request {
            request_id: "r".to_owned(),
            url: "http://127.0.0.1/".to_owned(),
            viewport: (1280, 800),
            screenshot: false,
            allowed_ms: 1000,
            console_ms: None,
            metrics: false,
            probe: Some("x".repeat(MAX_PROBE_TEXT_BYTES + 1)),
        };
        assert!(matches!(Wanted::of(&request), Err(why) if why == PROBE_FAILED));
        request.probe = None;
        assert!(!Wanted::of(&request).unwrap().any());
    }

    #[test]
    fn the_scripts_run_in_a_fixed_order_and_only_when_asked() {
        let slots: Vec<Slot> = asked(true, true, true)
            .scripts()
            .into_iter()
            .map(|(slot, _)| slot)
            .collect();
        assert_eq!(slots, vec![Slot::Console, Slot::Measures, Slot::Probe]);
        assert!(asked(false, false, false).scripts().is_empty());
        assert!(!asked(false, false, false).any());
    }

    #[test]
    fn the_console_window_never_passes_the_limit_and_keeps_a_margin_for_the_read() {
        let second = Duration::from_secs(1);
        assert_eq!(
            listening_window(Duration::from_millis(100), second),
            Duration::from_millis(100)
        );
        assert_eq!(
            listening_window(Duration::from_secs(10), second),
            second - READ_MARGIN
        );
        assert_eq!(
            listening_window(second, Duration::from_millis(100)),
            Duration::ZERO
        );
    }
}
