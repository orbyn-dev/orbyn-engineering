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

use crate::crew::evidence_files::{Role, keep};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_contracts::{CheckOutcome, PageParams};
use sha2::{Digest, Sha256};

use crate::app::Core;
use crate::crew::checks::{Ran, ran};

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

    pub(in crate::crew) fn browser_host(&self) -> Option<Arc<dyn BrowserHost>> {
        self.browser_host
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Where a task's page evidence is kept: under the data directory, one folder per task.
    pub(in crate::crew) fn crew_page_evidence_dir(&self, task_id: &str) -> PathBuf {
        self.config
            .data_dir
            .join("crew-evidence")
            .join(evidence_folder_name(task_id))
    }
}

/// The folder one task's evidence is kept in. A task is named by its object id (`sha256:<hex>`), and
/// `:` cannot name a folder on Windows, so Windows encodes it the way a worker home name is encoded
/// (`host::confine::codex::home_name`); POSIX keeps the id verbatim, so evidence already on disk stays
/// where this one function looks for it.
fn evidence_folder_name(task_id: &str) -> String {
    #[cfg(windows)]
    {
        task_id.replace(':', "%3A")
    }
    #[cfg(not(windows))]
    {
        task_id.to_owned()
    }
}

/// What a page check needs besides the worktree: the host and where its images go.
pub struct PageHost {
    pub host: Arc<dyn BrowserHost>,
    pub evidence: PathBuf,
}

/// Runs one `screenshot_only` check: the evidence is the image, so it passes when the host captured one and fails when the
/// page did not answer with a success status. It judges nothing about how the page looks.
pub(in crate::crew) async fn screenshot_only(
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

pub(in crate::crew) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

pub(in crate::crew) fn unobserved(description: String, reason: &str, started: Instant) -> Ran {
    let mut result = ran(CheckOutcome::Error, description, reason.to_owned(), started);
    result.reason = Some(reason.to_owned());
    result
}

impl Ran {
    pub(in crate::crew) fn with_log(mut self, log: String) -> Self {
        self.log = log;
        self
    }
}

#[cfg(test)]
#[cfg(test)]
mod tests;
