//! Independent gate verification for Counterexamples ↔ Reality.
//!
//! The browser runner measures only functional behavior. Existing tests, migration compatibility
//! and security are verified by this separate pass with person-configured commands, executed at
//! the exact candidate commit/tree in the bound physical workspace; required accessibility,
//! offline, latency, memory and primary metric values must come from real configured commands.
//! Raw command output is never stored: receipts keep the command, exit code, duration and output
//! SHA-256/size. The pass is independent of the runner and of the repair owner's claims.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use orbyn_store::{GateCommandReceipt, RealityCandidateBinding};
use serde::{Deserialize, Serialize};

use super::workspace_state;
use crate::crew::guard::find_secret;
use crate::error::{CoreError, Result};
use crate::util::sha256_hex;

pub const GATE_VERIFIER: &str = "core:counterexamples-gates-v1";
const MAX_ARG_CHARS: usize = 1_024;
const MAX_ARGS: usize = 64;
const MAX_GATE_STREAM: usize = 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GateCommand {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    pub timeout_secs: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GateMetricsCommand {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    pub timeout_secs: u64,
}

/// Person-configured independent checks. The program and arguments never come from a scenario,
/// candidate label or repository file; placeholders are limited to frozen ids and paths.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GateProfile {
    /// The person confirms both the comparison and its checks use no paid services.
    pub unmetered: bool,
    pub tests: GateCommand,
    pub migration: GateCommand,
    pub security: GateCommand,
    #[serde(default)]
    pub offline: Option<GateCommand>,
    #[serde(default)]
    pub accessibility: Option<GateCommand>,
    #[serde(default)]
    pub metrics: Option<GateMetricsCommand>,
}

#[derive(Default)]
struct Placeholders<'a> {
    base: &'a str,
    commit: &'a str,
    tree: &'a str,
    workspace: &'a str,
    candidate_id: &'a str,
    comparison_id: &'a str,
    reality_run_id: &'a str,
}

fn safe_text(text: &str, max: usize, field: &str) -> Result<()> {
    if text.trim().is_empty() || text.chars().count() > max {
        return Err(CoreError::Invalid(format!("{field} is empty or too long.")));
    }
    if text
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(CoreError::Invalid(format!(
            "{field} contains control characters."
        )));
    }
    if find_secret(&serde_json::json!(text)).is_some()
        || !crate::redaction::Redactor::locked().spans(text).is_empty()
    {
        return Err(CoreError::Invalid(format!(
            "{field} cannot contain secrets."
        )));
    }
    Ok(())
}

fn validate_placeholders(text: &str, field: &str) -> Result<()> {
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            return Err(CoreError::Invalid(format!(
                "{field} has an unclosed placeholder."
            )));
        };
        let name = &after[..end];
        if !matches!(
            name,
            "base"
                | "commit"
                | "tree"
                | "workspace"
                | "candidate_id"
                | "comparison_id"
                | "reality_run_id"
        ) {
            return Err(CoreError::Invalid(format!(
                "{field} uses an unknown placeholder {{{name}}}."
            )));
        }
        rest = &after[end + 1..];
    }
    Ok(())
}

fn validate_common(
    program: &str,
    args: &[String],
    cwd: Option<&str>,
    timeout_secs: u64,
    field: &str,
) -> Result<()> {
    safe_text(program, 512, &format!("{field}.program"))?;
    if program.starts_with('-') || program.contains('\0') {
        return Err(CoreError::Invalid(format!(
            "{field}.program is not executable."
        )));
    }
    // The verifier never uses a shell. Reject interpreters that would turn arguments back into
    // shell words; call the real program directly instead.
    let base = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(program)
        .to_ascii_lowercase();
    if matches!(
        base.as_str(),
        "sh" | "bash"
            | "zsh"
            | "dash"
            | "fish"
            | "cmd"
            | "cmd.exe"
            | "powershell"
            | "pwsh"
            | "powershell.exe"
            | "pwsh.exe"
    ) {
        return Err(CoreError::Invalid(format!(
            "{field}.program must be a direct program, not a shell interpreter."
        )));
    }
    if args.len() > MAX_ARGS {
        return Err(CoreError::Invalid(format!(
            "{field} accepts at most {MAX_ARGS} arguments."
        )));
    }
    for (index, arg) in args.iter().enumerate() {
        safe_text(arg, MAX_ARG_CHARS, &format!("{field}.args[{index}]"))?;
        validate_placeholders(arg, &format!("{field}.args[{index}]"))?;
    }
    if let Some(cwd) = cwd {
        safe_text(cwd, 256, &format!("{field}.cwd"))?;
        let path = Path::new(cwd);
        if path.is_absolute() || cwd.split(['/', '\\']).any(|segment| segment == "..") {
            return Err(CoreError::Invalid(format!(
                "{field}.cwd must be a relative directory inside the candidate workspace."
            )));
        }
    }
    if !(1..=300).contains(&timeout_secs) {
        return Err(CoreError::Invalid(format!(
            "{field}.timeoutSecs must be between 1 and 300."
        )));
    }
    Ok(())
}

impl GateProfile {
    pub fn validate(&self) -> Result<()> {
        if !self.unmetered {
            return Err(CoreError::Invalid(
                "Metered verification requires spend receipts and is unavailable.".into(),
            ));
        }
        validate_common(
            &self.tests.program,
            &self.tests.args,
            self.tests.cwd.as_deref(),
            self.tests.timeout_secs,
            "tests",
        )?;
        validate_common(
            &self.migration.program,
            &self.migration.args,
            self.migration.cwd.as_deref(),
            self.migration.timeout_secs,
            "migration",
        )?;
        validate_common(
            &self.security.program,
            &self.security.args,
            self.security.cwd.as_deref(),
            self.security.timeout_secs,
            "security",
        )?;
        if let Some(command) = &self.offline {
            validate_common(
                &command.program,
                &command.args,
                command.cwd.as_deref(),
                command.timeout_secs,
                "offline",
            )?;
        }
        if let Some(command) = &self.accessibility {
            validate_common(
                &command.program,
                &command.args,
                command.cwd.as_deref(),
                command.timeout_secs,
                "accessibility",
            )?;
        }
        if let Some(command) = &self.metrics {
            validate_common(
                &command.program,
                &command.args,
                command.cwd.as_deref(),
                command.timeout_secs,
                "metrics",
            )?;
        }
        Ok(())
    }

    /// Stable digest of the configured verifier and commands; stored in each receipt.
    pub fn digest(&self) -> String {
        let bytes =
            serde_json::to_vec(&("orbyn.counterexample.gate-profile.v1", GATE_VERIFIER, self))
                .unwrap_or_default();
        sha256_hex(&bytes)
    }
}

fn render(template: &str, values: &Placeholders<'_>) -> String {
    // Single pass: a value that itself contains braces is inserted literally and never expanded
    // again (a workspace path or identifier is data, not a template).
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        let value = match name {
            "base" => values.base,
            "commit" => values.commit,
            "tree" => values.tree,
            "workspace" => values.workspace,
            "candidate_id" => values.candidate_id,
            "comparison_id" => values.comparison_id,
            "reality_run_id" => values.reality_run_id,
            _ => {
                out.push('{');
                out.push_str(name);
                out.push('}');
                rest = &after[end + 1..];
                continue;
            }
        };
        out.push_str(value);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn relative_cwd(workspace: &Path, cwd: Option<&str>) -> Result<PathBuf> {
    let Some(relative) = cwd else {
        return Ok(workspace.to_path_buf());
    };
    let joined = workspace.join(relative);
    let canonical = crate::util::canonicalize(&joined).map_err(|_| {
        CoreError::Invalid(format!(
            "The gate cwd '{relative}' does not exist in the candidate workspace."
        ))
    })?;
    if !canonical.starts_with(workspace) {
        return Err(CoreError::Invalid(
            "The gate cwd escapes the candidate workspace.".into(),
        ));
    }
    Ok(canonical)
}

async fn run_command(
    workspace: &Path,
    temp_dir: &Path,
    command: &GateCommand,
    gate: &str,
    values: &Placeholders<'_>,
) -> Result<(GateCommandReceipt, Vec<u8>)> {
    let cwd = relative_cwd(workspace, command.cwd.as_deref())?;
    let args: Vec<String> = command.args.iter().map(|arg| render(arg, values)).collect();
    let program = render(&command.program, values);
    let started = std::time::Instant::now();
    let mut process = tokio::process::Command::new(&program);
    crate::host::child_env::for_tool(process.as_std_mut());
    process
        .args(&args)
        .current_dir(&cwd)
        .env("HOME", temp_dir)
        .env("TMPDIR", temp_dir)
        .env("CI", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A ManagedChild owns the whole process tree (process group on Unix, job object on
    // Windows). Dropping it on timeout or over-cap output stops descendants as well as the
    // leader, so a test runner cannot keep running or dirty the workspace after the gate ends.
    let child = crate::host::process::ManagedChild::spawn(process).map_err(|error| {
        CoreError::Invalid(format!("The {gate} gate command could not start: {error}."))
    })?;
    let output = tokio::time::timeout(
        Duration::from_secs(command.timeout_secs),
        child.output_capped(MAX_GATE_STREAM, MAX_GATE_STREAM),
    )
    .await;
    let duration_ms = started.elapsed().as_millis() as u64;
    let (exit_code, timed_out, stdout, stderr) = match output {
        Ok(Ok(capped)) => (capped.status.code(), false, capped.stdout, capped.stderr),
        Ok(Err(crate::host::process::CappedOutputError::TooLarge)) => {
            return Err(CoreError::Invalid(format!(
                "The {gate} gate produced more output than the verifier allows; its process tree was stopped."
            )));
        }
        Ok(Err(crate::host::process::CappedOutputError::Io(error))) => {
            return Err(CoreError::Invalid(format!(
                "The {gate} gate output could not be read: {error}."
            )));
        }
        Err(_) => (None, true, Vec::new(), Vec::new()),
    };
    let metrics_stdout = stdout.clone();
    let mut digest_input = stdout;
    digest_input.extend_from_slice(b"\n---stderr---\n");
    digest_input.extend_from_slice(&stderr);
    Ok((
        GateCommandReceipt {
            gate: gate.to_owned(),
            program,
            args,
            cwd: command.cwd.clone().unwrap_or_else(|| ".".into()),
            exit_code,
            timed_out,
            duration_ms,
            output_sha256: sha256_hex(&digest_input),
            output_bytes: digest_input.len() as u64,
        },
        metrics_stdout,
    ))
}

fn passed(receipt: &GateCommandReceipt) -> bool {
    !receipt.timed_out && receipt.exit_code == Some(0)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetricsOutput {
    #[serde(default)]
    latency_p95_ms: Option<u32>,
    #[serde(default)]
    memory_peak_mb: Option<u32>,
    #[serde(default)]
    metrics: BTreeMap<String, f64>,
}

fn parse_metrics(output: &[u8]) -> Option<MetricsOutput> {
    let parsed: MetricsOutput = serde_json::from_slice(output).ok()?;
    if parsed.metrics.len() > 32
        || parsed.metrics.keys().any(|key| {
            key.is_empty() || key.chars().count() > 80 || key.chars().any(char::is_control)
        })
        || parsed.metrics.values().any(|value| !value.is_finite())
    {
        return None;
    }
    Some(parsed)
}

fn verify_workspace_unchanged(
    state: &(String, String, bool),
    entry: &RealityCandidateBinding,
) -> Result<()> {
    if state.0 != entry.commit || state.1 != entry.tree || !state.2 {
        return Err(CoreError::Stale(
            "The candidate workspace changed while its gates were being verified.".into(),
        ));
    }
    Ok(())
}

mod verify;
pub use verify::{gates_for, receipt_is_consistent, verify_gates};
