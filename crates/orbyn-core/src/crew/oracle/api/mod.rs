//! Independent oracle service API, read-only runner, and merge-gate integration (#2745).
//!
//! Default is `Off` per project. When opted in, the oracle runs read-only after author checks pass,
//! supporting either a distinct second engine or a mutation/property test runner.
//! Missing tools or engines report neutral `"Oracle tool not installed"` with a setup hint.
//! Merge blocking applies ONLY when the area's effective mode is `Full` or `On` with oracle gating enabled.

mod mutation;
mod run;
mod second_engine;
mod state;

use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts as wire;

#[cfg(any(test, feature = "test-support"))]
use super::gate::MutationGate;
use super::gate::{Check, Gate, GateStop};
use super::key::Independence;
use super::settings::{ProjectOracleSettings, RunnerKind};
#[cfg(any(test, feature = "test-support"))]
use super::tools::Language;
use crate::store::OracleRunRecord;

const ORACLE_CHECK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const ORACLE_OUTPUT_CAP: usize = 512 * 1024;

/// Test hook allowing unit and route tests to substitute tool probes and gate execution.
pub trait OracleRunnerHook: Send + Sync {
    /// Optional override for probing whether a tool/command is installed: `Some(version)` or `None`.
    fn probe_tool(&self, _program: &str, _project_root: &Path) -> Option<Option<String>> {
        None
    }

    /// Runs the scripted/test oracle gate for a task.
    fn run(
        &self,
        settings: &ProjectOracleSettings,
        task_id: &str,
        commit: &str,
        checks: &[Check],
    ) -> std::result::Result<Gate, GateStop>;
}

/// Optional test hook stored on `Core`.
#[derive(Default)]
pub(crate) struct Slot {
    inner: Mutex<Option<Arc<dyn OracleRunnerHook>>>,
}

impl Slot {
    pub(super) fn get(&self) -> Option<Arc<dyn OracleRunnerHook>> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    fn set(&self, hook: Option<Arc<dyn OracleRunnerHook>>) {
        *self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = hook;
    }
}

/// A [`MutationGate`] backed oracle hook for tests.
#[cfg(any(test, feature = "test-support"))]
pub struct GateHook<G: MutationGate + Send + Sync> {
    pub language: Language,
    pub gate: G,
    pub installed_version: Option<String>,
}

#[cfg(any(test, feature = "test-support"))]
impl<G: MutationGate + Send + Sync> OracleRunnerHook for GateHook<G> {
    fn probe_tool(&self, _program: &str, _project_root: &Path) -> Option<Option<String>> {
        Some(self.installed_version.clone())
    }

    fn run(
        &self,
        _settings: &ProjectOracleSettings,
        _task_id: &str,
        _commit: &str,
        checks: &[Check],
    ) -> std::result::Result<Gate, GateStop> {
        self.gate.run(self.language, checks)
    }
}

pub(super) fn runner_kind_wire(kind: RunnerKind) -> wire::OracleRunnerKind {
    match kind {
        RunnerKind::SecondEngine => wire::OracleRunnerKind::SecondEngine,
        RunnerKind::MutationRunner => wire::OracleRunnerKind::MutationRunner,
    }
}

pub(super) fn runner_kind_core(kind: wire::OracleRunnerKind) -> RunnerKind {
    match kind {
        wire::OracleRunnerKind::SecondEngine => RunnerKind::SecondEngine,
        wire::OracleRunnerKind::MutationRunner => RunnerKind::MutationRunner,
    }
}

fn status_wire(status: &str) -> wire::OracleRunStatus {
    match status {
        "passed" => wire::OracleRunStatus::Passed,
        "failed" => wire::OracleRunStatus::Failed,
        "not_installed" => wire::OracleRunStatus::NotInstalled,
        "not_measured" => wire::OracleRunStatus::NotMeasured,
        "stopped" => wire::OracleRunStatus::Stopped,
        "running" => wire::OracleRunStatus::Running,
        _ => wire::OracleRunStatus::Skipped,
    }
}

fn independence_wire(value: Option<&str>) -> Option<wire::OracleIndependence> {
    match value? {
        "another_vendor" => Some(wire::OracleIndependence::AnotherVendor),
        "same_vendor" => Some(wire::OracleIndependence::SameVendor),
        "same_engine" => Some(wire::OracleIndependence::SameEngine),
        "no_second_engine" => Some(wire::OracleIndependence::NoSecondEngine),
        _ => None,
    }
}

pub(super) fn independence_name(value: Independence) -> &'static str {
    match value {
        Independence::AnotherVendor => "another_vendor",
        Independence::SameVendor => "same_vendor",
        Independence::SameEngine => "same_engine",
        Independence::NoSecondEngine => "no_second_engine",
    }
}

pub(super) fn is_doc_only_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md")
        || lower.ends_with(".mdx")
        || lower.ends_with(".txt")
        || lower.ends_with(".rst")
        || lower.starts_with("docs/")
}

fn run_blocks_merge(run: &OracleRunRecord, oracle_gating_active: bool) -> bool {
    if !oracle_gating_active {
        return false;
    }
    match run.status.as_str() {
        "failed" | "stopped" | "running" => true,
        "passed" => run.survived > 0,
        _ => false,
    }
}

pub(super) async fn run_direct_oracle_command(
    resolved: &Path,
    args: &[String],
    worktree: &Path,
) -> std::result::Result<(bool, String), String> {
    let mut cmd = tokio::process::Command::new(resolved);
    cmd.args(args)
        .current_dir(worktree)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::host::child_env::for_tool(cmd.as_std_mut());
    let child = crate::host::process::ManagedChild::spawn(cmd)
        .map_err(|why| format!("Oracle command could not start: {}", why.public_message()))?;
    let done = match tokio::time::timeout(
        ORACLE_CHECK_TIMEOUT,
        child.output_capped(ORACLE_OUTPUT_CAP, ORACLE_OUTPUT_CAP),
    )
    .await
    {
        Ok(Ok(done)) => done,
        Ok(Err(crate::host::process::CappedOutputError::TooLarge)) => {
            return Err("The oracle command printed too much output and was stopped.".to_owned());
        }
        Ok(Err(crate::host::process::CappedOutputError::Io(why))) => {
            return Err(format!("Oracle command failed: {why}"));
        }
        Err(_) => {
            return Err("The oracle command ran out of time and was stopped.".to_owned());
        }
    };
    if done.status.success() {
        return Ok((true, "Property/oracle runner passed.".to_owned()));
    }
    let stderr = String::from_utf8_lossy(&done.stderr);
    let stdout = String::from_utf8_lossy(&done.stdout);
    let raw = if !stderr.trim().is_empty() {
        stderr.trim()
    } else {
        stdout.trim()
    };
    let tail: String = raw
        .chars()
        .rev()
        .take(500)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let msg = if tail.is_empty() {
        done.status.code().map_or_else(
            || "Oracle runner stopped by signal.".to_owned(),
            |code| format!("Oracle runner exited with status {code}."),
        )
    } else {
        tail
    };
    Ok((false, msg))
}

pub(super) fn run_wire(run: OracleRunRecord, oracle_gating_active: bool) -> wire::OracleRun {
    let blocks_merge = run_blocks_merge(&run, oracle_gating_active);
    let status = status_wire(&run.status);
    let independence = independence_wire(run.independence.as_deref());
    wire::OracleRun {
        id: run.id,
        project: run.project_id,
        task_id: run.task_id,
        commit: run.commit_sha,
        runner_kind: runner_kind_wire(run.runner_kind),
        status,
        tool_name: run.tool_name,
        tool_version: run.tool_version,
        author_engine: run.author_engine,
        author_family: run.author_family,
        author_model: run.author_model,
        builder_engine: run.builder_engine,
        builder_family: run.builder_family,
        builder_model: run.builder_model,
        independence,
        made: run.made,
        killed: run.killed,
        survived: run.survived,
        round: run.round,
        max_rounds: run.max_rounds,
        summary: run.summary,
        setup_hint: run.setup_hint,
        survivors: run
            .survivors
            .into_iter()
            .map(|s| wire::OracleMutantSurvivor {
                id: s.id,
                file: s.file,
                line: s.line,
                change: s.change,
            })
            .collect(),
        checks: run
            .checks
            .into_iter()
            .map(|c| wire::OracleCheckKill {
                id: c.id,
                text: c.text,
                file: c.file,
                killed: c.killed,
            })
            .collect(),
        blocks_merge,
        created_unix: run.created_unix,
        finished_unix: run.finished_unix,
    }
}
