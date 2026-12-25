//! The approved Counterexamples runner boundary.
//!
//! A runner is configured by the person (or a test) and speaks one bounded JSON request per
//! schedule. A scenario can never name a program, path, URL, selector or command: only the
//! allowlisted fixture, synthetic items, steps and generated schedule cross this boundary.
//! Without a configured, capability-verified runner nothing can pass.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{RunnerCapabilities, RunnerRequest, RunnerResponse};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

const MAX_CAPABILITIES_BYTES: usize = 256 * 1024;
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 64 * 1024;
pub(crate) const CAPABILITIES_TIMEOUT: Duration = Duration::from_secs(15);
/// Grace after SIGTERM so the runner can stop its own child tree and remove its temp folder
/// before the owned process tree is killed outright.
const TERMINATE_GRACE: Duration = Duration::from_secs(3);

/// Removes the core-owned temp root on every exit path, including a killed wrapper.
struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Where the approved runner executable is. Person-configured; `None` means Counterexamples
/// cannot execute and reports unavailable, never a pass.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CounterexampleRunnerConfig {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    /// Optional SHA-256 digest pin: the runner's reported capability digest must equal it, or the
    /// runner is reported unavailable and no run can execute.
    #[serde(default)]
    pub digest: Option<String>,
}

impl CounterexampleRunnerConfig {
    /// Reads `ORBYN_COUNTEREXAMPLES_RUNNER`: JSON `{program, args, cwd, digest}` or a bare program path.
    pub fn from_env_value(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        if value.starts_with('{') {
            serde_json::from_str(value).ok()
        } else {
            Some(Self {
                program: value.to_owned(),
                args: Vec::new(),
                cwd: None,
                digest: None,
            })
        }
    }

    /// The configured runner digest pin, trimmed and lower-cased when present and non-empty.
    pub fn pinned_digest(&self) -> Option<String> {
        self.digest
            .as_deref()
            .map(|digest| digest.trim().to_ascii_lowercase())
            .filter(|digest| !digest.is_empty())
    }
}

/// Why a runner call produced no observation. None of these is a pass.
#[derive(Debug)]
pub struct RunnerFailure {
    pub reason: String,
    pub timed_out: bool,
}

/// Fold control characters and whitespace to one line and cap a diagnostic at the runner boundary.
fn diagnostic(raw: &str, max: usize) -> String {
    let folded: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    folded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

fn failed(reason: impl Into<String>) -> RunnerFailure {
    RunnerFailure {
        reason: reason.into(),
        timed_out: false,
    }
}

/// The injectable runner. Production configures [`ProcessRunner`]; tests inject a deterministic
/// double to exercise scheduling, judging, shrinking and cancellation without a browser.
#[async_trait]
pub trait ScenarioRunner: Send + Sync {
    async fn capabilities(&self) -> Result<RunnerCapabilities, RunnerFailure>;
    async fn run(
        &self,
        request: &RunnerRequest,
        timeout: Duration,
        cancel: watch::Receiver<bool>,
    ) -> Result<RunnerResponse, RunnerFailure>;
}

/// Runs the configured executable out of process with a scrubbed environment, bounded output
/// and bounded time. The executable and its arguments come from configuration only.
pub struct ProcessRunner {
    config: CounterexampleRunnerConfig,
}

impl ProcessRunner {
    pub fn new(config: CounterexampleRunnerConfig) -> Self {
        Self { config }
    }

    async fn exchange(
        &self,
        capabilities: bool,
        input: Option<Vec<u8>>,
        timeout: Duration,
        limit: usize,
        mut cancel: Option<watch::Receiver<bool>>,
    ) -> Result<Vec<u8>, RunnerFailure> {
        if self.config.program.trim().is_empty() {
            return Err(failed("The Counterexamples runner program is empty."));
        }
        let mut command = tokio::process::Command::new(&self.config.program);
        crate::host::child_env::for_tool(command.as_std_mut());
        let temp_root = std::env::temp_dir().join(format!(
            "orbyn-counterexample-core-{}",
            crate::util::new_id()
        ));
        std::fs::create_dir_all(&temp_root).map_err(|error| {
            failed(format!(
                "Could not create the Counterexamples temp folder: {error}."
            ))
        })?;
        let _temp_root = TempRoot(temp_root.clone());
        command.env("ORBYN_COUNTEREXAMPLE_TEMP_ROOT", &temp_root);
        command.args(&self.config.args);
        if capabilities {
            command.arg("--capabilities");
        }
        if let Some(cwd) = &self.config.cwd {
            command.current_dir(cwd);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // ManagedChild owns the whole runner process tree (process group on Unix, job object on
        // Windows). A timeout, cancellation or dropped future ends nested Playwright/Chromium
        // processes as well as the wrapper, never only the direct child.
        let mut child = crate::host::process::ManagedChild::spawn(command).map_err(|error| {
            failed(format!(
                "Could not start the Counterexamples runner: {error}."
            ))
        })?;
        let stdin = child.child_mut().stdin.take();
        let stdout = child
            .child_mut()
            .stdout
            .take()
            .ok_or_else(|| failed("The Counterexamples runner has no output pipe."))?;
        let stderr = child
            .child_mut()
            .stderr
            .take()
            .ok_or_else(|| failed("The Counterexamples runner has no error pipe."))?;
        let write = tokio::spawn(async move {
            if let Some(mut pipe) = stdin {
                if let Some(bytes) = input {
                    if pipe.write_all(&bytes).await.is_err() {
                        return;
                    }
                    let _ = pipe.write_all(b"\n").await;
                }
                let _ = pipe.shutdown().await;
            }
        });
        let out = tokio::spawn(read_bounded(stdout, limit));
        let err = tokio::spawn(read_bounded(stderr, MAX_STDERR_BYTES));
        enum Waited {
            Exit(std::io::Result<std::process::ExitStatus>),
            Timeout,
            Cancelled,
        }
        let waited = tokio::select! {
            waited = tokio::time::timeout(timeout, child.wait()) => match waited {
                Ok(status) => Waited::Exit(status),
                Err(_) => Waited::Timeout,
            },
            _ = wait_cancelled(cancel.as_mut()) => Waited::Cancelled,
        };
        let status = match waited {
            Waited::Exit(Ok(status)) => {
                // End any descendant still holding an output pipe after the leader exited.
                drop(child);
                status
            }
            Waited::Exit(Err(error)) => {
                child.terminate();
                drop(child);
                out.abort();
                err.abort();
                write.abort();
                return Err(failed(format!(
                    "The Counterexamples runner could not be waited on: {error}."
                )));
            }
            Waited::Timeout => {
                child.terminate();
                let _ = tokio::time::timeout(TERMINATE_GRACE, child.wait()).await;
                drop(child);
                out.abort();
                err.abort();
                write.abort();
                return Err(RunnerFailure {
                    reason: "The Counterexamples replay exceeded its time limit.".into(),
                    timed_out: true,
                });
            }
            Waited::Cancelled => {
                child.terminate();
                let _ = tokio::time::timeout(TERMINATE_GRACE, child.wait()).await;
                drop(child);
                out.abort();
                err.abort();
                write.abort();
                return Err(failed("The replay was cancelled."));
            }
        };
        let (stdout, overflow) = out.await.unwrap_or((Vec::new(), false));
        let (stderr, _) = err.await.unwrap_or((Vec::new(), false));
        let _ = write.await;
        if overflow {
            return Err(failed(
                "The Counterexamples runner answered with more data than allowed.",
            ));
        }
        if !status.success() {
            let detail = String::from_utf8_lossy(&stderr);
            let detail = diagnostic(detail.trim(), 4096);
            let tail: String = detail
                .chars()
                .rev()
                .take(240)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            return Err(failed(if tail.is_empty() {
                "The Counterexamples runner exited without an answer.".to_owned()
            } else {
                format!("The Counterexamples runner failed: {tail}")
            }));
        }
        Ok(stdout)
    }
}

#[async_trait]
impl ScenarioRunner for ProcessRunner {
    async fn capabilities(&self) -> Result<RunnerCapabilities, RunnerFailure> {
        let raw = self
            .exchange(
                true,
                None,
                CAPABILITIES_TIMEOUT,
                MAX_CAPABILITIES_BYTES,
                None,
            )
            .await?;
        let capabilities: RunnerCapabilities = serde_json::from_slice(&raw).map_err(|_| {
            failed("The Counterexamples runner returned an unreadable capability list.")
        })?;
        if capabilities.name.trim().is_empty() || capabilities.version.trim().is_empty() {
            return Err(failed(
                "The Counterexamples runner capability list is incomplete.",
            ));
        }
        Ok(capabilities)
    }

    async fn run(
        &self,
        request: &RunnerRequest,
        timeout: Duration,
        cancel: watch::Receiver<bool>,
    ) -> Result<RunnerResponse, RunnerFailure> {
        let input = serde_json::to_vec(request)
            .map_err(|_| failed("The replay request could not be encoded."))?;
        let raw = self
            .exchange(
                false,
                Some(input),
                timeout,
                MAX_RESPONSE_BYTES,
                Some(cancel),
            )
            .await?;
        let response: RunnerResponse = serde_json::from_slice(&raw).map_err(|_| {
            failed("The Counterexamples runner returned an unreadable observation.")
        })?;
        if response.fixture != request.fixture {
            return Err(failed(
                "The Counterexamples runner answered for another fixture.",
            ));
        }
        if !response.ok {
            let error = response
                .error
                .as_deref()
                .map(|text| diagnostic(text, 240))
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| "The fixture could not be observed.".into());
            return Err(failed(error));
        }
        Ok(response)
    }
}

async fn wait_cancelled(cancel: Option<&mut watch::Receiver<bool>>) {
    let Some(receiver) = cancel else {
        std::future::pending::<()>().await;
        return;
    };
    loop {
        if *receiver.borrow() {
            return;
        }
        if receiver.changed().await.is_err() {
            std::future::pending::<()>().await;
            return;
        }
    }
}

async fn read_bounded(mut reader: impl AsyncRead + Unpin, limit: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => return (out, false),
            Ok(n) => {
                if out.len() + n > limit {
                    return (out, true);
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(_) => return (out, false),
        }
    }
}
