//! The browser a page check asks for (docs/crew.md, "Check kinds this version does not run"; decision D1, 29 Nov 2026).
//!
//! The verifier never starts a browser. A page check (`screenshot_only`, and the page kinds after it) asks the desktop
//! app's own webview, through one host job, to load a loopback page and answer with plain data. A device with no such host
//! (a headless service, CI, the Linux build box) registers none, and the check reports `skipped` with its recorded limit, so
//! nothing passes where nothing could run. A page probe is the check's own script, carried as plain text in the request and
//! evaluated by the host in the loaded page; a build whose shell cannot evaluate one refuses the job before a page loads. The
//! image the host returns is kept in the run's evidence folder and is read by the person only: its path and bytes never reach
//! the worker or the lead.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_contracts::{CheckOutcome, CrewCheck, PageParams};
use sha2::{Digest, Sha256};

use super::checks::{Ran, ran};
use crate::app::Core;

/// The viewport every page check loads at: one fixed size, so two runs of one page are comparable.
pub const VIEWPORT: (u32, u32) = (1280, 800);
/// The most a host's image may weigh; a larger answer is an error, never a partial image.
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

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

/// The shell's answer as a report: plain data, or the one sentence saying why it failed.
fn answer(value: &serde_json::Value) -> Result<PageReport, HostFailure> {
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
    let png = match value.get("png_base64").and_then(serde_json::Value::as_str) {
        Some(field) => Some(image(field, MAX_IMAGE_BYTES)?),
        None => None,
    };
    Ok(PageReport {
        status,
        png,
        console_errors: Vec::new(),
        metrics: None,
        probe: value.get("probe").cloned(),
    })
}

#[async_trait]
impl BrowserHost for ShellBrowserHost {
    async fn page(&self, request: PageRequest) -> Result<PageReport, HostFailure> {
        // A probe this build cannot make is refused before a page loads, so a check that
        // reads a console nobody watched can never pass.
        if request.settle > Duration::ZERO {
            return Err(HostFailure(
                "This desktop build cannot read the page's console yet.".to_owned(),
            ));
        }
        if request.metrics {
            return Err(HostFailure(
                "This desktop build cannot measure the page yet.".to_owned(),
            ));
        }
        // The shell's page job still answers only a status and an image. The probe field is
        // carried on the request for the host change that evaluates it; until that lands, a probe
        // job fails closed here instead of passing over a page nobody read.
        if request.probe.is_some() {
            return Err(HostFailure(
                "This desktop build cannot run a page probe yet.".to_owned(),
            ));
        }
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
            Ok(Ok(value)) => answer(&value),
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
    pub(super) fn crew_page_evidence_dir(&self, task_id: &str) -> PathBuf {
        self.config.data_dir.join("crew-evidence").join(task_id)
    }
}

/// What a page check needs besides the worktree: the host and where its images go.
pub struct PageHost {
    pub host: Arc<dyn BrowserHost>,
    pub evidence: PathBuf,
}

/// Runs one `screenshot_only` check: the evidence is the image, so it passes when the host captured one and fails when the
/// page did not answer with a success status. It judges nothing about how the page looks.
pub(super) async fn screenshot_only(
    check: &CrewCheck,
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
    let kept = keep(&page.evidence, check.id.as_str(), &png);
    let log = match kept {
        Ok(()) => format!(
            "Captured {} bytes (sha256 {digest}) at {}x{}; kept in the run's evidence for the person.",
            png.len(),
            VIEWPORT.0,
            VIEWPORT.1,
        ),
        Err(why) => {
            return unobserved(description, "The image could not be kept.", started).with_log(why);
        }
    };
    ran(CheckOutcome::Pass, description, log, started)
}

/// Writes the image to `<dir>/<check id>.png`, replacing an earlier capture of the same check.
pub(super) fn keep(dir: &Path, check_id: &str, png: &[u8]) -> Result<(), String> {
    if check_id.is_empty()
        || !check_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("the check id is not a plain name".into());
    }
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    std::fs::write(dir.join(format!("{check_id}.png")), png).map_err(|error| error.to_string())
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
        let report = answer(&json!({ "status": 204 })).unwrap();
        assert_eq!((report.status, report.png), (204, None));
        let field = base64::engine::general_purpose::STANDARD.encode(PNG);
        let report = answer(&json!({ "status": 200, "png_base64": field })).unwrap();
        assert_eq!(report.status, 200);
        assert_eq!(report.png.as_deref(), Some(PNG));
        // The shell's own sentence is the failure, unchanged.
        let why = answer(&json!({ "error": "The page tried to leave loopback." })).unwrap_err();
        assert_eq!(why.0, "The page tried to leave loopback.");
        // A report without a status is not read as 0.
        assert!(answer(&json!({ "png_base64": field })).is_err());
        assert!(answer(&json!({ "status": 70000 })).is_err());
    }

    #[tokio::test]
    async fn a_probe_this_build_cannot_make_is_refused_before_the_shell_is_asked() {
        let (bridge, mut sent) = attached();
        let host = ShellBrowserHost::new(bridge);
        let settling = PageRequest {
            settle: Duration::from_secs(5),
            ..ask()
        };
        assert_eq!(
            host.page(settling).await.unwrap_err().0,
            "This desktop build cannot read the page's console yet."
        );
        let measuring = PageRequest {
            metrics: true,
            ..ask()
        };
        assert_eq!(
            host.page(measuring).await.unwrap_err().0,
            "This desktop build cannot measure the page yet."
        );
        let probing = PageRequest {
            probe: Some("(() => ({ violations: [] }))()".to_owned()),
            ..ask()
        };
        assert_eq!(
            host.page(probing).await.unwrap_err().0,
            "This desktop build cannot run a page probe yet."
        );
        assert!(sent.try_recv().is_err());
    }

    #[test]
    fn a_probe_is_plain_data_on_the_request_and_its_answer_is_kept_whole() {
        let probing = PageRequest {
            probe: Some("(() => ({ violations: [] }))()".to_owned()),
            ..ask()
        };
        let line = request_line("r1", &probing);
        assert_eq!(line["probe"], "(() => ({ violations: [] }))()");
        assert!(request_line("r1", &ask()).get("probe").is_none());
        let reported = json!({ "status": 200, "probe": { "violations": [] } });
        assert_eq!(
            answer(&reported).unwrap().probe,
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
