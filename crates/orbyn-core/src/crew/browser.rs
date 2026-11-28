//! The browser a page check asks for (docs/crew.md, "Check kinds this version does not run"; decision D1, 29 Nov 2026).
//!
//! The verifier never starts a browser. A page check (`screenshot_only`, and the page kinds after it) asks the desktop
//! app's own webview, through one host job, to load a loopback page and answer with plain data. A device with no such host
//! (a headless service, CI, the Linux build box) registers none, and the check reports `skipped` with its recorded limit, so
//! nothing passes where nothing could run. The image the host returns is kept in the run's evidence folder and is read by the
//! person only: its path and bytes never reach the worker or the lead.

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
}

/// What the host saw. Plain data: no handle, no page content beyond what is named here.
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
