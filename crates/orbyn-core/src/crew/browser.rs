//! The browser a page check asks for (docs/crew.md, "Check kinds this version does not run"; decision D1, 29 Nov 2026).
//!
//! The verifier never starts a browser. A page check (`screenshot_only`, and the page kinds after it) asks the desktop
//! app's own webview, through one host job, to load a loopback page and answer with plain data. A device with no such host
//! (a headless service, CI, the Linux build box) registers none, and the check reports `skipped` with its recorded limit, so
//! nothing passes where nothing could run. A page probe is the check's own script, carried as plain text in the request and
//! evaluated by the host in the loaded page. A shell says in its answer which of console, metrics and probe it can serve
//! (`caps`); a field whose capability it did not declare is never trusted, and a check that asked for it fails closed. The
//! image the host returns is kept in the run's evidence folder and is read by the person only: its path and bytes never reach
//! the worker or the lead.

use super::evidence_files::{Role, keep};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_contracts::{CheckOutcome, PageParams};
use sha2::{Digest, Sha256};

use super::checks::{Ran, ran};
use crate::app::Core;

/// The viewport every page check loads at: one fixed size, so two runs of one page are comparable.
pub const VIEWPORT: (u32, u32) = (1280, 800);
/// The most a host's image may weigh; a larger answer is an error, never a partial image.
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// The most a host's probe answer may weigh once serialized; a larger answer is an error, never a cut value.
pub const MAX_PROBE_BYTES: usize = 64 * 1024;
/// The deepest a probe answer may nest (arrays and objects); a deeper one is not read.
const MAX_PROBE_DEPTH: usize = 8;
/// The console lines kept from one answer; the rest are counted in one closing line.
const MAX_CONSOLE_LINES: usize = 20;
/// The characters kept of one console line.
const MAX_CONSOLE_LINE_CHARS: usize = 300;
/// The longest the shell is asked to watch the console.
const MAX_CONSOLE_MS: u64 = 10_000;

/// One page job for the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageRequest {
    /// A loopback URL (the check's own type allows no other).
    pub url: String,
    pub viewport: (u32, u32),
    /// Whether to return a PNG of the loaded page.
    pub screenshot: bool,
    /// The most the host may spend on the job.
    pub allowed: Duration,
    /// How long to watch the page's console after load; zero when the check does not read it.
    pub settle: Duration,
    /// Whether to measure the page (`PageReport::metrics`).
    pub metrics: bool,
    /// A script the host evaluates in the loaded page. It is plain text the check owns; the answer
    /// comes back as `PageReport::probe`. None asks for no probe.
    pub probe: Option<String>,
}

/// What the host saw. Plain data: no handle, no page content beyond what is named here and the check's own probe facts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageReport {
    /// The HTTP status of the page's own document.
    pub status: u16,
    /// The PNG, when one was asked for.
    pub png: Option<Vec<u8>>,
    /// The error-level console messages and uncaught exceptions seen during `settle`, one line each. Warnings are never sent.
    pub console_errors: Vec<String>,
    /// The page's measures, when asked for. A value the host could not take is `None`, never zero.
    pub metrics: Option<PageMetrics>,
    /// The plain result of `PageRequest::probe`, when one was asked for.
    pub probe: Option<serde_json::Value>,
}

/// What a load of the page weighed and how long it took to paint. Loopback only: it catches a regression, it is not a field
/// measurement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageMetrics {
    pub total_bytes: Option<u64>,
    pub js_bytes: Option<u64>,
    pub dom_nodes: Option<u64>,
    pub lcp_ms: Option<u64>,
}

/// Why the host could not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostFailure(pub String);

/// The desktop app's webview, as the core sees it.
#[async_trait]
pub trait BrowserHost: Send + Sync {
    async fn page(&self, request: PageRequest) -> Result<PageReport, HostFailure>;
}

/// The desktop app's browser, reached over the shell's line channel. The service cannot
/// drive a webview itself, so one page job is one round trip to the shell that owns one.
pub struct ShellBrowserHost {
    shell: Arc<crate::host::shell::ShellBridge>,
}

impl ShellBrowserHost {
    pub fn new(shell: Arc<crate::host::shell::ShellBridge>) -> Self {
        Self { shell }
    }
}

/// One page job's registration with the shell, given back when this end stops waiting.
///
/// The job's own limit is not the only way a wait ends: the check's deadline can stop it first
/// (the outer timeout starts before this one, so it is the one that passes), and a cancelled run
/// drops the wait outright. Both leave the function at the await, never at the statement after
/// it, so the registration is owned by something that runs on drop. It names the id it was made
/// for and nothing else, so it can only ever give back its own; forgetting a job the shell has
/// already answered is a no-op, because an answer takes its own entry and ids are never reused.
struct PageInFlight {
    shell: Arc<crate::host::shell::ShellBridge>,
    id: String,
}

impl PageInFlight {
    fn new(shell: &Arc<crate::host::shell::ShellBridge>, id: String) -> Self {
        Self {
            shell: Arc::clone(shell),
            id,
        }
    }
}

impl Drop for PageInFlight {
    fn drop(&mut self) {
        // An answer that arrives after this point finds no entry and is dropped.
        self.shell.forget_page(&self.id);
    }
}

/// One page job as the shell reads it: the page, the viewport and the time it may take.
fn request_line(id: &str, request: &PageRequest) -> serde_json::Value {
    let mut line = serde_json::json!({
        "type": "page_check",
        "request_id": id,
        "url": request.url,
        "viewport": [request.viewport.0, request.viewport.1],
        "screenshot": request.screenshot,
        // A hard limit on this side too: the shell stops the load when it passes.
        "allowed_ms": u64::try_from(request.allowed.as_millis()).unwrap_or(u64::MAX),
    });
    // Asked only when the check reads them; a shell that does not know these fields ignores them
    // and says so by declaring no `caps` in its answer.
    if request.settle > Duration::ZERO {
        let ms = u64::try_from(request.settle.as_millis()).unwrap_or(u64::MAX);
        line["console_ms"] = serde_json::Value::from(ms.min(MAX_CONSOLE_MS));
    }
    if request.metrics {
        line["metrics"] = serde_json::Value::Bool(true);
    }
    // Data, never a handle: the host loads the page, evaluates this text there, and answers with
    // the plain value it returned. A request without a probe carries no field at all.
    if let Some(probe) = &request.probe {
        line["probe"] = serde_json::Value::String(probe.clone());
    }
    line
}

/// The image a shell answer carries, decoded, and refused over `limit` rather than kept in part.
fn image(field: &str, limit: usize) -> Result<Vec<u8>, HostFailure> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(field)
        .map_err(|_| HostFailure("The desktop app's image was not readable.".to_owned()))?;
    if bytes.len() > limit {
        return Err(HostFailure(
            "The desktop app's image was larger than the limit.".to_owned(),
        ));
    }
    Ok(bytes)
}

/// Whether the shell declared `name` in the answer's `caps`. A missing or malformed `caps` declares nothing.
fn declared(value: &serde_json::Value, name: &str) -> bool {
    value
        .get("caps")
        .and_then(|caps| caps.get(name))
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}

fn refusal(sentence: &str) -> HostFailure {
    HostFailure(sentence.to_owned())
}

/// The console lines of an answer: strings only, at most `MAX_CONSOLE_LINES` including a closing line that counts
/// what was left out, each cut to `MAX_CONSOLE_LINE_CHARS` characters.
fn console_lines(field: Option<&serde_json::Value>) -> Result<Vec<String>, HostFailure> {
    let unreadable = || refusal("The desktop app's console answer was not readable.");
    let entries = match field {
        None | Some(serde_json::Value::Null) => return Ok(Vec::new()),
        Some(serde_json::Value::Array(entries)) => entries,
        Some(_) => return Err(unreadable()),
    };
    // The closing line counts toward the limit: past it, `MAX_CONSOLE_LINES - 1` messages and the count.
    let kept = if entries.len() > MAX_CONSOLE_LINES {
        MAX_CONSOLE_LINES - 1
    } else {
        entries.len()
    };
    let mut lines = Vec::with_capacity(kept + 1);
    for entry in entries {
        let text = entry.as_str().ok_or_else(unreadable)?;
        if lines.len() < kept {
            lines.push(text.chars().take(MAX_CONSOLE_LINE_CHARS).collect());
        }
    }
    if entries.len() > MAX_CONSOLE_LINES {
        lines.push(format!(
            "{} more console messages were cut.",
            entries.len() - kept
        ));
    }
    Ok(lines)
}

/// The page measures of an answer: each a whole number or absent. A value of any other type is an error, never a zero.
fn page_metrics(field: Option<&serde_json::Value>) -> Result<Option<PageMetrics>, HostFailure> {
    let unreadable = || refusal("The desktop app's page measures were not readable.");
    let object = match field {
        None | Some(serde_json::Value::Null) => return Ok(None),
        Some(serde_json::Value::Object(object)) => object,
        Some(_) => return Err(unreadable()),
    };
    let measure = |key: &str| match object.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(number) => number.as_u64().map(Some).ok_or_else(unreadable),
    };
    Ok(Some(PageMetrics {
        total_bytes: measure("total_bytes")?,
        js_bytes: measure("js_bytes")?,
        dom_nodes: measure("dom_nodes")?,
        lcp_ms: measure("lcp_ms")?,
    }))
}

/// How many levels of array and object `value` nests; a lone scalar is 0. Stops counting past `MAX_PROBE_DEPTH`.
fn depth(value: &serde_json::Value, level: usize) -> usize {
    if level > MAX_PROBE_DEPTH {
        return level;
    }
    match value {
        serde_json::Value::Array(items) => items
            .iter()
            .map(|item| depth(item, level + 1))
            .max()
            .unwrap_or(level + 1),
        serde_json::Value::Object(map) => map
            .values()
            .map(|item| depth(item, level + 1))
            .max()
            .unwrap_or(level + 1),
        _ => level,
    }
}

/// The probe's answer, kept whole when it is plain JSON within the depth and size limits and refused otherwise.
fn probe_answer(
    field: Option<&serde_json::Value>,
) -> Result<Option<serde_json::Value>, HostFailure> {
    let Some(value) = field else {
        return Ok(None);
    };
    if depth(value, 0) > MAX_PROBE_DEPTH {
        return Err(refusal("The desktop app's probe answer was not readable."));
    }
    let size = serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len());
    if size > MAX_PROBE_BYTES {
        return Err(refusal(
            "The desktop app's probe answer was larger than the limit.",
        ));
    }
    Ok(Some(value.clone()))
}

/// The shell's answer to `request` as a report: plain data, or the one sentence saying why it failed.
///
/// A field is read only when the request asked for it, and then only when the shell declared the matching capability in
/// `caps`. An older shell ignores the request's extra fields and declares nothing, so a check that needed them fails
/// closed instead of passing over a console or a probe nobody read.
fn answer(value: &serde_json::Value, request: &PageRequest) -> Result<PageReport, HostFailure> {
    if let Some(why) = value.get("error").and_then(serde_json::Value::as_str) {
        return Err(HostFailure(why.to_owned()));
    }
    let status = value
        .get("status")
        .and_then(serde_json::Value::as_u64)
        .and_then(|number| u16::try_from(number).ok())
        .ok_or_else(|| {
            HostFailure("The desktop app did not say what the page answered.".to_owned())
        })?;
    let asks_console = request.settle > Duration::ZERO;
    if asks_console && !declared(value, "console") {
        return Err(refusal(
            "This desktop build cannot read the page's console yet.",
        ));
    }
    if request.metrics && !declared(value, "metrics") {
        return Err(refusal("This desktop build cannot measure the page yet."));
    }
    if request.probe.is_some() && !declared(value, "probe") {
        return Err(refusal("This desktop build cannot run a page probe yet."));
    }
    let png = match value.get("png_base64").and_then(serde_json::Value::as_str) {
        Some(field) => Some(image(field, MAX_IMAGE_BYTES)?),
        None => None,
    };
    let console_errors = if asks_console {
        console_lines(value.get("console_errors"))?
    } else {
        Vec::new()
    };
    let metrics = if request.metrics {
        page_metrics(value.get("metrics"))?
    } else {
        None
    };
    let probe = if request.probe.is_some() {
        probe_answer(value.get("probe"))?
    } else {
        None
    };
    Ok(PageReport {
        status,
        png,
        console_errors,
        metrics,
        probe,
    })
}

#[async_trait]
impl BrowserHost for ShellBrowserHost {
    async fn page(&self, request: PageRequest) -> Result<PageReport, HostFailure> {
        let id = crate::util::new_id();
        let heard = self
            .shell
            .ask_page(request_line(&id, &request), &id)
            .map_err(|error| HostFailure(error.to_string()))?;
        // From here the job is registered, and this guard gives it back however the wait ends:
        // an answer, the limit below, the check's own deadline that drops this future, or a
        // cancelled run.
        let _in_flight = PageInFlight::new(&self.shell, id);
        // `allowed` is a hard limit: the answer is abandoned when it passes, and the shell
        // stops the load on its own clock at the same moment.
        let answered = tokio::time::timeout(request.allowed, heard).await;
        match answered {
            Ok(Ok(value)) => answer(&value, &request),
            Ok(Err(_)) => Err(HostFailure(
                "The desktop app stopped before it answered.".to_owned(),
            )),
            Err(_) => Err(HostFailure(
                "The page ran out of time and was stopped.".to_owned(),
            )),
        }
    }
}

impl Core {
    /// The desktop host registers its browser here when it starts. A second call replaces the first.
    pub fn set_browser_host(&self, host: Option<Arc<dyn BrowserHost>>) {
        *self
            .browser_host
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = host;
    }

    pub(super) fn browser_host(&self) -> Option<Arc<dyn BrowserHost>> {
        self.browser_host
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Where a task's page evidence is kept: under the data directory, one folder per task.
    ///
    /// The folder is named by the task id's digest alone. A task id is `sha256:` and 64 hex digits, and `:` is
    /// not a legal file name character on Windows, so the id cannot name a folder there. Dropping the prefix
    /// loses nothing: every id that names evidence is built as `sha256:{digest}` (`evidence_files.rs`), so the
    /// id is still recovered from the folder's name. A second hash family would have to appear in the name.
    pub(super) fn crew_page_evidence_dir(&self, task_id: &str) -> PathBuf {
        self.config
            .data_dir
            .join("crew-evidence")
            .join(evidence_folder_name(task_id))
    }
}

/// The name of one task's evidence folder: its id's digest alone. `sha256:` is the same prefix on every id that
/// names evidence, and `:` is not a legal Windows file name character, so the folder drops it.
fn evidence_folder_name(task_id: &str) -> &str {
    task_id.strip_prefix("sha256:").unwrap_or(task_id)
}

/// What a page check needs besides the worktree: the host and where its images go.
pub struct PageHost {
    pub host: Arc<dyn BrowserHost>,
    pub evidence: PathBuf,
}

/// Runs one `screenshot_only` check: the evidence is the image, so it passes when the host captured one and fails when the
/// page did not answer with a success status. It judges nothing about how the page looks.
pub(super) async fn screenshot_only(
    params: &PageParams,
    page: &PageHost,
    deadline: Instant,
    description: String,
    started: Instant,
) -> Ran {
    let allowed = deadline.saturating_duration_since(Instant::now());
    if allowed.is_zero() {
        return unobserved(
            description,
            "The task's time budget ran out before this check could run.",
            started,
        );
    }
    let request = PageRequest {
        url: params.url.as_str().to_owned(),
        viewport: VIEWPORT,
        screenshot: true,
        allowed,
        settle: Duration::ZERO,
        metrics: false,
        probe: None,
    };
    let report = match tokio::time::timeout(allowed, page.host.page(request)).await {
        Ok(Ok(report)) => report,
        Ok(Err(HostFailure(why))) => {
            return unobserved(description, "The browser could not load the page.", started)
                .with_log(why);
        }
        Err(_) => {
            return unobserved(
                description,
                "The browser ran out of time and was stopped.",
                started,
            );
        }
    };
    if !(200..300).contains(&report.status) {
        let mut result = ran(
            CheckOutcome::Fail,
            description,
            format!("GET {} answered {}.", params.url.as_str(), report.status),
            started,
        );
        result.reason = Some(format!("The page answered {}.", report.status));
        return result;
    }
    let Some(png) = report.png.filter(|png| !png.is_empty()) else {
        return unobserved(description, "The browser returned no image.", started);
    };
    if png.len() > MAX_IMAGE_BYTES || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return unobserved(
            description,
            "The browser's image was not a PNG within the size limit.",
            started,
        );
    }
    let digest = hex(&Sha256::digest(&png));
    let artifact = match keep(&page.evidence, &png, Role::Capture) {
        Ok(artifact) => artifact,
        Err(why) => {
            return unobserved(description, "The image could not be kept.", started).with_log(why);
        }
    };
    let log = format!(
        "Captured {} bytes (sha256 {digest}) at {}x{}; kept in the run's evidence for the person.",
        png.len(),
        VIEWPORT.0,
        VIEWPORT.1
    );
    let mut done = ran(CheckOutcome::Pass, description, log, started);
    done.artifacts.push(artifact);
    done
}

pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

pub(super) fn unobserved(description: String, reason: &str, started: Instant) -> Ran {
    let mut result = ran(CheckOutcome::Error, description, reason.to_owned(), started);
    result.reason = Some(reason.to_owned());
    result
}

impl Ran {
    pub(super) fn with_log(mut self, log: String) -> Self {
        self.log = log;
        self
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest-of-image";

    fn ask() -> PageRequest {
        PageRequest {
            url: "http://127.0.0.1:1/".to_owned(),
            viewport: VIEWPORT,
            screenshot: true,
            allowed: Duration::from_secs(30),
            settle: Duration::ZERO,
            metrics: false,
            probe: None,
        }
    }

    fn attached() -> (
        Arc<crate::host::shell::ShellBridge>,
        tokio::sync::mpsc::UnboundedReceiver<Value>,
    ) {
        let bridge = Arc::new(crate::host::shell::ShellBridge::default());
        let (lines, sent) = tokio::sync::mpsc::unbounded_channel();
        bridge.attach(lines);
        (bridge, sent)
    }

    #[test]
    fn the_image_is_refused_over_the_limit_and_never_in_part() {
        use base64::Engine as _;
        let base64 = base64::engine::general_purpose::STANDARD;
        let field = base64.encode(PNG);
        assert_eq!(image(&field, PNG.len()).unwrap(), PNG);
        assert_eq!(
            image(&field, PNG.len() - 1).unwrap_err().0,
            "The desktop app's image was larger than the limit."
        );
        assert!(image("not base64 at all", 1024).is_err());
    }

    #[test]
    fn an_answer_carries_the_status_and_only_an_image_when_one_was_sent() {
        use base64::Engine as _;
        let report = answer(&json!({ "status": 204 }), &ask()).unwrap();
        assert_eq!((report.status, report.png), (204, None));
        let field = base64::engine::general_purpose::STANDARD.encode(PNG);
        let report = answer(&json!({ "status": 200, "png_base64": field }), &ask()).unwrap();
        assert_eq!(report.status, 200);
        assert_eq!(report.png.as_deref(), Some(PNG));
        // The shell's own sentence is the failure, unchanged.
        let why = answer(
            &json!({ "error": "The page tried to leave loopback." }),
            &ask(),
        )
        .unwrap_err();
        assert_eq!(why.0, "The page tried to leave loopback.");
        // A report without a status is not read as 0.
        assert!(answer(&json!({ "png_base64": field }), &ask()).is_err());
        assert!(answer(&json!({ "status": 70000 }), &ask()).is_err());
    }

    const PROBE: &str = "(() => ({ violations: [] }))()";

    fn settling() -> PageRequest {
        PageRequest {
            settle: Duration::from_secs(5),
            ..ask()
        }
    }

    fn measuring() -> PageRequest {
        PageRequest {
            metrics: true,
            ..ask()
        }
    }

    fn probing() -> PageRequest {
        PageRequest {
            probe: Some(PROBE.to_owned()),
            ..ask()
        }
    }

    fn everything() -> PageRequest {
        PageRequest {
            settle: Duration::from_secs(5),
            metrics: true,
            probe: Some(PROBE.to_owned()),
            ..ask()
        }
    }

    fn caps_all() -> Value {
        json!({ "console": true, "metrics": true, "probe": true })
    }

    #[test]
    fn the_request_asks_for_a_console_and_measures_only_when_the_check_reads_them() {
        let plain = request_line("r1", &ask());
        assert!(plain.get("console_ms").is_none());
        assert!(plain.get("metrics").is_none());
        let line = request_line("r1", &everything());
        assert_eq!(line["console_ms"], 5_000);
        assert_eq!(line["metrics"], true);
        let long = PageRequest {
            settle: Duration::from_secs(60),
            ..ask()
        };
        assert_eq!(request_line("r1", &long)["console_ms"], 10_000);
    }

    #[test]
    fn an_old_shell_without_caps_is_refused_for_what_it_cannot_serve() {
        let old = json!({ "status": 200, "console_errors": [], "metrics": {}, "probe": {} });
        assert_eq!(
            answer(&old, &settling()).unwrap_err().0,
            "This desktop build cannot read the page's console yet."
        );
        assert_eq!(
            answer(&old, &measuring()).unwrap_err().0,
            "This desktop build cannot measure the page yet."
        );
        assert_eq!(
            answer(&old, &probing()).unwrap_err().0,
            "This desktop build cannot run a page probe yet."
        );
        // A cap that is false, or `caps` that is not an object, declares nothing.
        let denied = json!({ "status": 200, "caps": { "console": false, "metrics": "yes" } });
        assert!(answer(&denied, &settling()).is_err());
        assert!(answer(&denied, &measuring()).is_err());
        assert!(answer(&json!({ "status": 200, "caps": true }), &probing()).is_err());
        // The plain screenshot job needs none of them.
        assert_eq!(
            answer(&json!({ "status": 200 }), &ask()).unwrap().status,
            200
        );
    }

    #[tokio::test]
    async fn an_old_shell_is_asked_and_its_answer_is_refused_afterwards() {
        let (bridge, mut sent) = attached();
        let host = ShellBrowserHost::new(bridge.clone());
        let waiting = tokio::spawn(async move { host.page(settling()).await });
        let asked = sent.recv().await.unwrap();
        assert_eq!(asked["console_ms"], 5_000);
        bridge.on_line(&answer_line(&asked_id(&asked)));
        assert_eq!(
            waiting.await.unwrap().unwrap_err().0,
            "This desktop build cannot read the page's console yet."
        );
        assert_eq!(bridge.pending_pages(), 0);
    }

    #[test]
    fn a_declared_shell_answers_with_its_console_measures_and_probe() {
        let reported = json!({
            "status": 200,
            "caps": caps_all(),
            "console_errors": ["Uncaught TypeError: x is undefined"],
            "metrics": { "total_bytes": 1200, "js_bytes": 800, "dom_nodes": 42, "lcp_ms": 310,
                "future_key": "ignored" },
            "probe": { "violations": [] },
        });
        let report = answer(&reported, &everything()).unwrap();
        assert_eq!(
            report.console_errors,
            vec!["Uncaught TypeError: x is undefined".to_owned()]
        );
        assert_eq!(
            report.metrics,
            Some(PageMetrics {
                total_bytes: Some(1200),
                js_bytes: Some(800),
                dom_nodes: Some(42),
                lcp_ms: Some(310),
            })
        );
        assert_eq!(report.probe, Some(json!({ "violations": [] })));
    }

    #[test]
    fn a_field_the_request_did_not_ask_for_is_ignored_even_when_present() {
        let reported = json!({
            "status": 200,
            "caps": caps_all(),
            "console_errors": ["boom"],
            "metrics": { "total_bytes": 1 },
            "probe": { "violations": [1] },
        });
        let report = answer(&reported, &ask()).unwrap();
        assert!(report.console_errors.is_empty());
        assert_eq!(report.metrics, None);
        assert_eq!(report.probe, None);
        // Even malformed values for fields nobody asked for do not matter.
        let junk = json!({ "status": 200, "caps": caps_all(), "console_errors": 7, "metrics": -1 });
        assert!(answer(&junk, &ask()).is_ok());
        // Only the asked-for field needs its cap.
        let console_only =
            json!({ "status": 200, "caps": { "console": true }, "console_errors": [] });
        assert!(answer(&console_only, &settling()).is_ok());
        assert!(answer(&console_only, &everything()).is_err());
    }

    #[test]
    fn the_console_is_cut_to_twenty_lines_counting_the_closing_one() {
        let lines: Vec<String> = (0..25).map(|n| format!("error {n}")).collect();
        let reported = json!({ "status": 200, "caps": caps_all(), "console_errors": lines });
        let report = answer(&reported, &settling()).unwrap();
        assert_eq!(report.console_errors.len(), 20);
        assert_eq!(report.console_errors[0], "error 0");
        assert_eq!(report.console_errors[18], "error 18");
        assert_eq!(
            report.console_errors[19],
            "6 more console messages were cut."
        );
        // Exactly twenty is whole.
        let twenty: Vec<String> = (0..20).map(|n| n.to_string()).collect();
        let reported = json!({ "status": 200, "caps": caps_all(), "console_errors": twenty });
        assert_eq!(
            answer(&reported, &settling()).unwrap().console_errors.len(),
            20
        );
    }

    #[test]
    fn a_console_line_is_cut_to_300_characters_without_splitting_one() {
        let long = "é".repeat(400);
        let exact = "x".repeat(300);
        let reported = json!({ "status": 200, "caps": caps_all(),
            "console_errors": [long, exact.clone()] });
        let report = answer(&reported, &settling()).unwrap();
        assert_eq!(report.console_errors[0], "é".repeat(300));
        assert_eq!(report.console_errors[1], exact);
    }

    #[test]
    fn a_console_answer_that_is_not_strings_is_refused() {
        let sentence = "The desktop app's console answer was not readable.";
        for bad in [
            json!([1]),
            json!(["ok", null]),
            json!([["nested"]]),
            json!("text"),
            json!({}),
        ] {
            let reported = json!({ "status": 200, "caps": caps_all(), "console_errors": bad });
            assert_eq!(answer(&reported, &settling()).unwrap_err().0, sentence);
        }
        // Declared but silent is an empty console.
        let silent = json!({ "status": 200, "caps": caps_all() });
        assert!(
            answer(&silent, &settling())
                .unwrap()
                .console_errors
                .is_empty()
        );
    }

    #[test]
    fn a_measure_the_host_could_not_take_is_none_and_never_zero() {
        let reported = json!({ "status": 200, "caps": caps_all(),
            "metrics": { "total_bytes": 10, "js_bytes": null, "dom_nodes": 0 } });
        let metrics = answer(&reported, &measuring()).unwrap().metrics.unwrap();
        assert_eq!(
            metrics,
            PageMetrics {
                total_bytes: Some(10),
                js_bytes: None,
                dom_nodes: Some(0),
                lcp_ms: None,
            }
        );
        let silent = json!({ "status": 200, "caps": caps_all() });
        assert_eq!(answer(&silent, &measuring()).unwrap().metrics, None);
    }

    #[test]
    fn a_measure_of_any_other_type_is_refused() {
        let sentence = "The desktop app's page measures were not readable.";
        for bad in [
            json!({ "total_bytes": -1 }),
            json!({ "js_bytes": 1.5 }),
            json!({ "dom_nodes": "42" }),
            json!({ "lcp_ms": true }),
            json!({ "lcp_ms": [1] }),
            json!("fast"),
            json!(12),
        ] {
            let reported = json!({ "status": 200, "caps": caps_all(), "metrics": bad });
            assert_eq!(answer(&reported, &measuring()).unwrap_err().0, sentence);
        }
    }

    #[test]
    fn a_probe_answer_over_64_kib_is_refused_and_one_at_the_limit_is_kept() {
        // A JSON string costs its length plus two quotes.
        let at_limit = json!("a".repeat(MAX_PROBE_BYTES - 2));
        let reported = json!({ "status": 200, "caps": caps_all(), "probe": at_limit });
        assert_eq!(answer(&reported, &probing()).unwrap().probe, Some(at_limit));
        let over = json!("a".repeat(MAX_PROBE_BYTES - 1));
        let reported = json!({ "status": 200, "caps": caps_all(), "probe": over });
        assert_eq!(
            answer(&reported, &probing()).unwrap_err().0,
            "The desktop app's probe answer was larger than the limit."
        );
    }

    #[test]
    fn a_probe_answer_nested_deeper_than_eight_levels_is_refused() {
        let nested = |levels: usize| {
            (0..levels).fold(json!("leaf"), |inner, level| {
                if level % 2 == 0 {
                    json!([inner])
                } else {
                    json!({ "k": inner })
                }
            })
        };
        let reported = json!({ "status": 200, "caps": caps_all(), "probe": nested(8) });
        assert!(answer(&reported, &probing()).is_ok());
        let reported = json!({ "status": 200, "caps": caps_all(), "probe": nested(9) });
        assert_eq!(
            answer(&reported, &probing()).unwrap_err().0,
            "The desktop app's probe answer was not readable."
        );
        // Scalars of every JSON type are plain data too.
        for scalar in [json!(null), json!(true), json!(3.5), json!("s")] {
            let reported = json!({ "status": 200, "caps": caps_all(), "probe": scalar });
            assert_eq!(answer(&reported, &probing()).unwrap().probe, Some(scalar));
        }
    }

    #[test]
    fn a_probe_is_plain_data_on_the_request_and_its_answer_is_kept_whole() {
        let line = request_line("r1", &probing());
        assert_eq!(line["probe"], PROBE);
        assert!(request_line("r1", &ask()).get("probe").is_none());
        let reported = json!({ "status": 200, "caps": { "probe": true },
            "probe": { "violations": [] } });
        assert_eq!(
            answer(&reported, &probing()).unwrap().probe,
            Some(json!({ "violations": [] }))
        );
    }

    #[tokio::test]
    async fn a_job_answers_with_what_the_shell_saw() {
        use base64::Engine as _;
        let (bridge, mut sent) = attached();
        let host = ShellBrowserHost::new(bridge.clone());
        let waiting = tokio::spawn(async move { host.page(ask()).await });
        let asked = sent.recv().await.unwrap();
        assert_eq!(asked["type"], "page_check");
        assert_eq!(asked["url"], "http://127.0.0.1:1/");
        assert_eq!(asked["viewport"], json!([VIEWPORT.0, VIEWPORT.1]));
        assert_eq!(asked["allowed_ms"], 30_000);
        assert_eq!(asked["screenshot"], true);
        let id = asked["request_id"].as_str().unwrap().to_owned();
        let field = base64::engine::general_purpose::STANDARD.encode(PNG);
        bridge.on_line(
            &json!({ "type": "page_check_answer", "request_id": id, "status": 200,
                "png_base64": field })
            .to_string(),
        );
        let report = waiting.await.unwrap().unwrap();
        assert_eq!((report.status, report.png.as_deref()), (200, Some(PNG)));
        // The answer took the job's registration; giving it back again is a no-op.
        assert_eq!(bridge.pending_pages(), 0);
    }

    /// The id the shell was asked to work on, as it reads it back.
    fn asked_id(asked: &Value) -> String {
        asked["request_id"].as_str().unwrap().to_owned()
    }

    fn answer_line(id: &str) -> String {
        json!({ "type": "page_check_answer", "request_id": id, "status": 200 }).to_string()
    }

    #[tokio::test]
    async fn a_wait_the_checks_own_deadline_stops_gives_its_registration_back() {
        let (bridge, mut sent) = attached();
        let host = ShellBrowserHost::new(bridge.clone());
        // The check's deadline starts before the job's own limit inside, so it is the one
        // that passes: the wait is dropped at its await, before anything after it runs.
        let stopped = tokio::time::timeout(Duration::from_millis(20), host.page(ask())).await;
        assert!(stopped.is_err());
        let asked = sent.try_recv().unwrap();
        assert_eq!(bridge.pending_pages(), 0);
        // An answer for the abandoned job is still accepted and goes nowhere.
        assert!(bridge.on_line(&answer_line(&asked_id(&asked))));
        assert_eq!(bridge.pending_pages(), 0);
    }

    #[tokio::test]
    async fn a_cancelled_wait_does_not_leave_a_registration_behind() {
        let (bridge, mut sent) = attached();
        let host = ShellBrowserHost::new(bridge.clone());
        let waiting = tokio::spawn(async move { host.page(ask()).await });
        let id = asked_id(&sent.recv().await.unwrap());
        waiting.abort();
        assert!(waiting.await.unwrap_err().is_cancelled());
        assert_eq!(bridge.pending_pages(), 0);
        assert!(bridge.on_line(&answer_line(&id)));
        assert_eq!(bridge.pending_pages(), 0);
    }

    #[tokio::test]
    async fn a_cancelled_wait_gives_back_only_its_own_registration() {
        let (bridge, mut sent) = attached();
        let abandoned_host = ShellBrowserHost::new(bridge.clone());
        let kept_host = ShellBrowserHost::new(bridge.clone());
        let abandoned = tokio::spawn(async move { abandoned_host.page(ask()).await });
        let abandoned_id = asked_id(&sent.recv().await.unwrap());
        let kept = tokio::spawn(async move { kept_host.page(ask()).await });
        let kept_id = asked_id(&sent.recv().await.unwrap());
        assert_ne!(abandoned_id, kept_id);
        abandoned.abort();
        assert!(abandoned.await.unwrap_err().is_cancelled());
        // One job ended, so one registration went back: the other is still waiting.
        assert_eq!(bridge.pending_pages(), 1);
        assert!(bridge.on_line(&answer_line(&kept_id)));
        assert_eq!(kept.await.unwrap().unwrap().status, 200);
        assert_eq!(bridge.pending_pages(), 0);
    }

    #[tokio::test]
    async fn a_shell_that_never_answers_stops_at_the_limit() {
        let (bridge, mut sent) = attached();
        let host = ShellBrowserHost::new(bridge.clone());
        let short = PageRequest {
            allowed: Duration::from_millis(50),
            ..ask()
        };
        let started = Instant::now();
        let why = host.page(short).await.unwrap_err();
        assert_eq!(why.0, "The page ran out of time and was stopped.");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(sent.try_recv().is_ok());
        // Stopped by the job's own limit: the job is no longer registered either.
        assert_eq!(bridge.pending_pages(), 0);
    }
}
