//! The `preview` check kind (decision D2, 29 Nov 2026): the answer key's own `serve` command serves a loopback page, the
//! desktop browser loads it once, and the check passes with an HTTP 200 and no error-level console message or uncaught
//! exception within [`SETTLE`] after load. Warnings never fail. The serve command runs in the task's worktree like a `command`
//! check, is waited for with the readiness rule of `http_probe` (any HTTP answer within [`READY`]), and is stopped on every path
//! out. What the verifier stores is redacted like any check output.

use std::time::{Duration, Instant};

use orbyn_contracts::{CheckOutcome, PreviewParams};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::crew::browser::{
    HostFailure, MAX_IMAGE_BYTES, PageHost, PageRequest, VIEWPORT, hex, unobserved,
};
use crate::crew::checks::{Ran, Site, ran, tail};
use crate::crew::evidence_files::{Role, keep};

/// How long the page's console is watched after load.
pub(in crate::crew) const SETTLE: Duration = Duration::from_secs(5);
/// How long the served URL may take to answer its first request.
const READY: Duration = Duration::from_secs(60);
/// The most kept of the serve command's output, per stream.
const KEPT: usize = 8 * 1024;
/// The most console lines named in the record.
const CONSOLE_LINES: usize = 20;

pub(in crate::crew) async fn preview(
    params: &PreviewParams,
    page: &PageHost,
    site: &Site<'_>,
    description: String,
    started: Instant,
) -> Ran {
    let mut served = match Served::start(&params.serve, site) {
        Ok(served) => served,
        Err(reason) => return unobserved(description, &reason, started),
    };
    let result = observe(params, page, site, &mut served.child, &description, started).await;
    served.finish(result, description, started).await
}

/// A serve command that is running for one check. Dropping it stops its whole process tree.
pub(in crate::crew) struct Served {
    pub(in crate::crew) child: crate::host::process::ManagedChild,
    out: tokio::task::JoinHandle<String>,
    err: tokio::task::JoinHandle<String>,
}

impl Served {
    /// Starts `serve` in the task's worktree like a `command` check. An `Err` is the reason it could not start.
    pub(in crate::crew) fn start(serve: &str, site: &Site<'_>) -> Result<Self, String> {
        if site
            .deadline
            .saturating_duration_since(Instant::now())
            .is_zero()
        {
            return Err("The task's time budget ran out before this check could run.".into());
        }
        let (program, args) = crate::host::terminal::shell_command(serve);
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(site.worktree)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        crate::host::child_env::for_tool(command.as_std_mut());
        let mut child = crate::host::process::ManagedChild::spawn(command).map_err(|why| {
            format!(
                "{} {}",
                crate::crew::checks::COULD_NOT_START,
                why.public_message()
            )
        })?;
        let out = drain(child.child_mut().stdout.take());
        let err = drain(child.child_mut().stderr.take());
        Ok(Self { child, out, err })
    }

    /// Waits for the URL to answer (any HTTP answer within [`READY`]).
    pub(in crate::crew) async fn ready(
        &mut self,
        url: &str,
        site: &Site<'_>,
    ) -> Result<(), String> {
        let left = site.deadline.saturating_duration_since(Instant::now());
        wait_ready(url, READY.min(left), &mut self.child).await
    }

    /// Stops the serve command, then builds the result: a pass is returned as it is, anything else carries the serve
    /// output's tail, and an `Err` becomes an `error` result.
    pub(in crate::crew) async fn finish(
        self,
        result: Result<Ran, String>,
        description: String,
        started: Instant,
    ) -> Ran {
        let Self { child, out, err } = self;
        // Every way out stops the serve command, and its tree, before the result is built.
        drop(child);
        let served = format!(
            "{}{}",
            out.await.unwrap_or_default(),
            err.await.unwrap_or_default()
        );
        match result {
            Ok(mut done) => {
                if done.outcome != CheckOutcome::Pass && !served.trim().is_empty() {
                    done.log.push_str("\n--- serve output ---\n");
                    done.log.push_str(&tail(&served, 2000));
                }
                done
            }
            Err(reason) => {
                let mut done = unobserved(description, &reason, started);
                if !served.trim().is_empty() {
                    done.log = tail(&served, 2000);
                }
                done
            }
        }
    }
}

/// Reads one stream of the serve command to its end and keeps the last [`KEPT`] bytes.
fn drain<R>(stream: Option<R>) -> tokio::task::JoinHandle<String>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let Some(mut stream) = stream else {
            return String::new();
        };
        let mut kept: Vec<u8> = Vec::new();
        let mut chunk = [0_u8; 4096];
        while let Ok(read) = stream.read(&mut chunk).await {
            if read == 0 {
                break;
            }
            kept.extend_from_slice(&chunk[..read]);
            if kept.len() > KEPT {
                kept.drain(..kept.len() - KEPT);
            }
        }
        String::from_utf8_lossy(&kept).into_owned()
    })
}

/// Waits for the page, loads it once and judges it. An `Err` is a check that observed nothing (an error, never a pass).
async fn observe(
    params: &PreviewParams,
    page: &PageHost,
    site: &Site<'_>,
    child: &mut crate::host::process::ManagedChild,
    description: &str,
    started: Instant,
) -> Result<Ran, String> {
    let url = params.url.as_str();
    let left = || site.deadline.saturating_duration_since(Instant::now());
    wait_ready(url, READY.min(left()), child).await?;
    let allowed = left().saturating_sub(SETTLE);
    if allowed.is_zero() {
        return Err("The task's time budget ran out before the page could be loaded.".into());
    }
    let wanted = params.screenshot.unwrap_or(false);
    let request = PageRequest {
        url: url.to_owned(),
        viewport: VIEWPORT,
        screenshot: wanted,
        allowed: allowed + SETTLE,
        settle: SETTLE,
        metrics: false,
        probe: None,
    };
    let report = match tokio::time::timeout(allowed + SETTLE, page.host.page(request)).await {
        Ok(Ok(report)) => report,
        Ok(Err(HostFailure(why))) => {
            return Ok(unobserved(
                description.to_owned(),
                "The browser could not load the page.",
                started,
            )
            .with_log(why));
        }
        Err(_) => return Err("The browser ran out of time and was stopped.".into()),
    };
    let mut problems: Vec<String> = Vec::new();
    if report.status != 200 {
        problems.push(format!(
            "The page answered {}, and it should answer 200.",
            report.status
        ));
    }
    let lines: Vec<String> = report
        .console_errors
        .iter()
        .take(CONSOLE_LINES)
        .map(|line| format!("console error: {}", tail(line.trim(), 300)))
        .collect();
    if !report.console_errors.is_empty() {
        problems.push(format!(
            "The page logged {} console error(s) within {} seconds of loading.",
            report.console_errors.len(),
            SETTLE.as_secs()
        ));
    }
    let mut log = format!("GET {url} answered {}.", report.status);
    if !lines.is_empty() {
        log.push('\n');
        log.push_str(&lines.join("\n"));
    }
    let mut artifacts = Vec::new();
    if wanted {
        match report.png.filter(|png| !png.is_empty()) {
            Some(png) if png.len() <= MAX_IMAGE_BYTES && png.starts_with(b"\x89PNG\r\n\x1a\n") => {
                let digest = hex(&<sha2::Sha256 as sha2::Digest>::digest(&png));
                match keep(&page.evidence, &png, Role::Capture) {
                    Ok(artifact) => {
                        artifacts.push(artifact);
                        log.push_str(&format!(
                        "\nCaptured {} bytes (sha256 {digest}); kept in the run's evidence for the person.",
                        png.len()
                    ));
                    }
                    Err(why) => return Err(format!("The image could not be kept: {why}")),
                }
            }
            _ => return Err("The browser returned no usable image.".into()),
        }
    }
    let detail = orbyn_contracts::PageDetail::Preview {
        status: Some(report.status),
        console_errors: u32::try_from(report.console_errors.len()).unwrap_or(u32::MAX),
        first_errors: report
            .console_errors
            .iter()
            .take(orbyn_contracts::PAGE_ERRORS_MAX)
            .map(|line| line.trim().to_owned())
            .collect(),
        truncated: false,
    };
    if problems.is_empty() {
        let mut done = ran(CheckOutcome::Pass, description.to_owned(), log, started);
        done.page = Some(detail);
        done.artifacts = artifacts;
        return Ok(done);
    }
    let mut done = ran(CheckOutcome::Fail, description.to_owned(), log, started);
    done.page = Some(detail);
    done.artifacts = artifacts;
    done.names = report
        .console_errors
        .iter()
        .take(CONSOLE_LINES)
        .map(|line| tail(line.trim(), 120))
        .collect();
    if report.status != 200 {
        done.names.push(format!("status: {}", report.status));
    }
    done.reason = Some(problems.join(" "));
    Ok(done)
}

/// Waits until the URL answers any HTTP response (the readiness rule of `http_probe`), the serve command exits, or `within` runs out.
async fn wait_ready(
    url: &str,
    within: Duration,
    child: &mut crate::host::process::ManagedChild,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "The readiness client could not be built.".to_owned())?;
    let until = Instant::now() + within;
    loop {
        if client.get(url).send().await.is_ok() {
            return Ok(());
        }
        if let Ok(Some(status)) = child.child_mut().try_wait() {
            return Err(format!(
                "The serve command exited ({status}) before the page was ready."
            ));
        }
        if Instant::now() >= until {
            return Err(format!(
                "The page was not ready within {} seconds.",
                within.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
