//! Pure read-only CLI runner for `orbyn-harness` upstream monitoring.
//!
//! Reads `crates/orbyn-harness/UPSTREAM.md`, an observed JSON snapshot, and an optional
//! deduplication state JSON file; evaluates drift via `run_monitor_pass`; and renders
//! a single actionable Markdown review record. Never executes upstream code, never performs
//! network calls, and never mutates `UPSTREAM.md`.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use orbyn_harness::upstream_monitor::{
    DeduplicationState, SnapshotSourceClient, UpstreamSnapshot, parse_upstream_register,
    render_review_record, run_monitor_pass,
};
use serde::Serialize;

#[derive(Debug)]
struct CliArgs {
    register: PathBuf,
    snapshot: PathBuf,
    state: Option<PathBuf>,
    write_state: Option<PathBuf>,
    out: Option<PathBuf>,
    json_summary: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct RunSummary {
    alert_required: bool,
    has_failures: bool,
    license_drift_detected: bool,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("orbyn-harness-upstream error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args = parse_args(env::args().skip(1))?;

    let register_md = fs::read_to_string(&args.register)
        .map_err(|e| format!("failed to read register `{}`: {e}", args.register.display()))?;
    let entries = parse_upstream_register(&register_md)
        .map_err(|e| format!("failed to parse register: {e}"))?;

    let snapshot_raw = fs::read_to_string(&args.snapshot)
        .map_err(|e| format!("failed to read snapshot `{}`: {e}", args.snapshot.display()))?;
    let snapshot: UpstreamSnapshot = serde_json::from_str(&snapshot_raw)
        .map_err(|e| format!("failed to parse snapshot JSON: {e}"))?;

    let prior_state = match &args.state {
        Some(path) if path.exists() => {
            let raw = fs::read_to_string(path)
                .map_err(|e| format!("failed to read state `{}`: {e}", path.display()))?;
            if raw.trim().is_empty() {
                DeduplicationState::default()
            } else {
                serde_json::from_str(&raw)
                    .map_err(|e| format!("failed to parse state JSON: {e}"))?
            }
        }
        _ => DeduplicationState::default(),
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(|e| format!("failed to initialize runtime: {e}"))?;

    let client = SnapshotSourceClient::new(snapshot);
    let report = rt.block_on(run_monitor_pass(&entries, &client, &prior_state));
    let markdown = render_review_record(&report);

    if let Some(out_path) = &args.out {
        write_file_creating_parent(out_path, &markdown)?;
    } else {
        print!("{markdown}");
    }

    if let Some(write_state_path) = &args.write_state {
        let state_json = serde_json::to_string_pretty(&report.next_state)
            .map_err(|e| format!("failed to serialize deduplication state: {e}"))?;
        write_file_creating_parent(write_state_path, &format!("{state_json}\n"))?;
    }

    if let Some(summary_path) = &args.json_summary {
        let summary = RunSummary {
            alert_required: report.alert_required,
            has_failures: report.has_failures,
            license_drift_detected: report.license_drift_detected,
        };
        let summary_json = serde_json::to_string_pretty(&summary)
            .map_err(|e| format!("failed to serialize summary: {e}"))?;
        write_file_creating_parent(summary_path, &format!("{summary_json}\n"))?;
    }

    Ok(())
}

fn write_file_creating_parent(path: &PathBuf, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory `{}`: {e}", parent.display()))?;
    }
    fs::write(path, content).map_err(|e| format!("failed to write `{}`: {e}", path.display()))
}

fn parse_args<I: IntoIterator<Item = String>>(iter: I) -> Result<CliArgs, String> {
    let mut register = PathBuf::from("crates/orbyn-harness/UPSTREAM.md");
    let mut snapshot: Option<PathBuf> = None;
    let mut state: Option<PathBuf> = None;
    let mut write_state: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut json_summary: Option<PathBuf> = None;

    let mut args = iter.into_iter();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--register" => {
                register = PathBuf::from(next_value(&mut args, "--register")?);
            }
            "--snapshot" => {
                snapshot = Some(PathBuf::from(next_value(&mut args, "--snapshot")?));
            }
            "--state" => {
                state = Some(PathBuf::from(next_value(&mut args, "--state")?));
            }
            "--write-state" => {
                write_state = Some(PathBuf::from(next_value(&mut args, "--write-state")?));
            }
            "--out" => {
                out = Some(PathBuf::from(next_value(&mut args, "--out")?));
            }
            "--json-summary" => {
                json_summary = Some(PathBuf::from(next_value(&mut args, "--json-summary")?));
            }
            "--help" | "-h" => {
                return Err(usage().to_owned());
            }
            other => {
                return Err(format!("unknown argument `{other}`\n\n{}", usage()));
            }
        }
    }

    let snapshot =
        snapshot.ok_or_else(|| format!("missing required `--snapshot <path>`\n\n{}", usage()))?;

    Ok(CliArgs {
        register,
        snapshot,
        state,
        write_state,
        out,
        json_summary,
    })
}

fn next_value<I: Iterator<Item = String>>(args: &mut I, flag: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("missing value for `{flag}`"))
}

fn usage() -> &'static str {
    "Usage: orbyn-harness-upstream --snapshot <path> [--register <path>] [--state <path>] [--write-state <path>] [--out <path>] [--json-summary <path>]"
}
