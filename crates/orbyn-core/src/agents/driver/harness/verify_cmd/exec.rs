//! Bounded child-process execution, host confinement wrapping, minimal environment
//! scrubbing, and cross-platform process-tree termination via `orbyn-host`.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::sync::CancellationToken;

use super::{ApprovedVerificationProfile, VerificationOutcome};
use crate::agents::driver::harness::receipts::redact_and_bound_result;
use crate::host::child_env::is_account_name;
use crate::host::confine::Confinement;
use crate::host::process::{ManagedChild, resolve};

const PIPE_READ_CHUNK_BYTES: usize = 4096;
const POST_KILL_DRAIN_MS: u64 = 500;

/// Explicit allowlist of non-secret environment variables forwarded to verification commands.
const SAFE_ENV_ALLOWLIST: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "TMPDIR",
    "TEMP",
    "TMP",
    "TZ",
    "NO_COLOR",
    "CI",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "SYSTEMROOT",
    "WINDIR",
    "PATHEXT",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
];

/// Builds the minimal allowlisted environment for a verification command, stripping
/// ambient secrets, account variables, and empty/relative `PATH` entries.
pub(crate) fn build_minimal_env(
    inherited: &[(OsString, OsString)],
    widened_path: Option<&OsStr>,
) -> Vec<(OsString, OsString)> {
    let mut kept = Vec::new();
    for (name, value) in inherited {
        let name_str = name.to_string_lossy();
        if is_account_name(&name_str) {
            continue;
        }
        let allowed = SAFE_ENV_ALLOWLIST.iter().any(|allowed| {
            if cfg!(windows) {
                name_str.eq_ignore_ascii_case(allowed)
            } else {
                name_str.as_ref() == *allowed
            }
        });
        if allowed {
            kept.push((name.clone(), value.clone()));
        }
    }
    if let Some(path) = widened_path {
        let abs_entries: Vec<PathBuf> = std::env::split_paths(path)
            .filter(|entry| !entry.as_os_str().is_empty() && entry.is_absolute())
            .collect();
        if let Ok(joined) = std::env::join_paths(&abs_entries)
            && !joined.is_empty()
        {
            kept.push((OsString::from("PATH"), joined));
        }
    }
    kept.push((OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("1")));
    kept
}

enum SpawnFailure {
    ConfineDenied(String),
    ExecFailed(String),
}

fn resolve_confine_data_dir(data_dir: Option<&Path>) -> Result<PathBuf, String> {
    let dir = match data_dir {
        Some(dir) => dir.to_path_buf(),
        None => std::env::temp_dir().join("orbyn-verify-confine-data"),
    };
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("failed to prepare confinement data dir: {err}"))?;
    Ok(dir)
}

fn spawn_confined_verification_command(
    profile: &ApprovedVerificationProfile,
    checkout: &Path,
    data_dir: Option<&Path>,
) -> Result<ManagedChild, SpawnFailure> {
    let mut resolved = resolve(&profile.executable).ok_or_else(|| {
        SpawnFailure::ExecFailed(format!(
            "verification executable '{}' not found",
            profile.executable
        ))
    })?;

    let confine_data = resolve_confine_data_dir(data_dir).map_err(SpawnFailure::ConfineDenied)?;
    let confinement = Confinement::new(&confine_data, checkout, &[], &[checkout])
        .map_err(|err| SpawnFailure::ConfineDenied(format!("confinement setup failed: {err}")))?;
    confinement
        .wrap(&mut resolved)
        .map_err(|err| SpawnFailure::ConfineDenied(format!("confinement wrap failed: {err}")))?;

    let mut std_cmd = std::process::Command::new(&resolved.program);
    crate::host::child_env::for_tool(&mut std_cmd);

    let widened_path = std_cmd
        .get_envs()
        .find(|(name, _)| {
            let s = name.to_string_lossy();
            if cfg!(windows) {
                s.eq_ignore_ascii_case("PATH")
            } else {
                s == "PATH"
            }
        })
        .and_then(|(_, val)| val.map(OsStr::to_os_string));

    let inherited: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let minimal_env = build_minimal_env(&inherited, widened_path.as_deref());

    std_cmd.env_clear();
    for (k, v) in minimal_env {
        std_cmd.env(k, v);
    }
    confinement.scrub_env(&mut std_cmd);
    std_cmd
        .args(&resolved.prefix)
        .args(&profile.args)
        .current_dir(checkout);

    let mut cmd = tokio::process::Command::from(std_cmd);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    ManagedChild::spawn(cmd).map_err(|err| {
        SpawnFailure::ExecFailed(format!("failed to spawn verification command: {err}"))
    })
}

pub(super) async fn execute_bounded_process(
    profile: &ApprovedVerificationProfile,
    checkout: &Path,
    data_dir: Option<&Path>,
    cancel: CancellationToken,
) -> VerificationOutcome {
    let mut managed = match spawn_confined_verification_command(profile, checkout, data_dir) {
        Ok(managed) => managed,
        Err(SpawnFailure::ConfineDenied(reason)) => {
            return VerificationOutcome::Denied { reason };
        }
        Err(SpawnFailure::ExecFailed(reason)) => {
            return VerificationOutcome::ExitFailed {
                exit_code: -1,
                stdout: String::new(),
                stderr: redact_and_bound_result(&reason),
                truncated: false,
            };
        }
    };

    let stdout_task = managed
        .child_mut()
        .stdout
        .take()
        .map(|pipe| tokio::spawn(read_bounded(pipe, profile.max_output_bytes)));
    let stderr_task = managed
        .child_mut()
        .stderr
        .take()
        .map(|pipe| tokio::spawn(read_bounded(pipe, profile.max_output_bytes)));

    enum WaitResult {
        Exited(std::io::Result<std::process::ExitStatus>),
        TimedOut,
        Cancelled,
    }

    let timeout = Duration::from_millis(profile.timeout_ms);
    let wait_result = tokio::select! {
        biased;
        _ = cancel.cancelled() => WaitResult::Cancelled,
        res = tokio::time::timeout(timeout, managed.wait()) => match res {
            Ok(status_res) => WaitResult::Exited(status_res),
            Err(_) => WaitResult::TimedOut,
        },
    };

    // Always terminate any remaining owned descendants (both on timeout/cancel and after exit
    // so lingering descendants cannot hold output pipes open).
    managed.tree().end_turn();
    if matches!(wait_result, WaitResult::TimedOut | WaitResult::Cancelled) {
        let _ = managed.child_mut().kill().await;
        let _ = managed.wait().await;
    }
    drop(managed);

    let (raw_stdout, stdout_trunc) = join_reader(stdout_task).await;
    let (raw_stderr, stderr_trunc) = join_reader(stderr_task).await;
    let (stdout, stdout_redact_trunc) = redact_stream(&raw_stdout, profile.max_output_bytes);
    let (stderr, stderr_redact_trunc) = redact_stream(&raw_stderr, profile.max_output_bytes);
    let truncated = stdout_trunc || stderr_trunc || stdout_redact_trunc || stderr_redact_trunc;

    match wait_result {
        WaitResult::Cancelled => VerificationOutcome::Cancelled { stdout, stderr },
        WaitResult::TimedOut => VerificationOutcome::TimedOut {
            stdout,
            stderr,
            truncated,
        },
        WaitResult::Exited(Ok(status)) => {
            let exit_code = status.code().unwrap_or(-1);
            if status.success() {
                VerificationOutcome::Passed {
                    exit_code,
                    stdout,
                    stderr,
                    truncated,
                }
            } else {
                VerificationOutcome::ExitFailed {
                    exit_code,
                    stdout,
                    stderr,
                    truncated,
                }
            }
        }
        WaitResult::Exited(Err(err)) => VerificationOutcome::Unknown {
            reason: format!("failed waiting for verification command: {err}"),
        },
    }
}

async fn read_bounded<R: AsyncRead + Unpin>(mut reader: R, max_bytes: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(max_bytes.min(PIPE_READ_CHUNK_BYTES));
    let mut truncated = false;
    let mut buf = [0u8; PIPE_READ_CHUNK_BYTES];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                if out.len() < max_bytes {
                    let take = n.min(max_bytes - out.len());
                    out.extend_from_slice(&buf[..take]);
                    if n > take {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(_) => break,
        }
    }
    (out, truncated)
}

async fn join_reader(task: Option<tokio::task::JoinHandle<(Vec<u8>, bool)>>) -> (Vec<u8>, bool) {
    let Some(mut handle) = task else {
        return (Vec::new(), false);
    };
    match tokio::time::timeout(Duration::from_millis(POST_KILL_DRAIN_MS), &mut handle).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => (Vec::new(), false),
        Err(_) => {
            handle.abort();
            (Vec::new(), false)
        }
    }
}

pub(crate) fn redact_stream(bytes: &[u8], max_bytes: usize) -> (String, bool) {
    let raw = String::from_utf8_lossy(bytes);
    let mut redacted = redact_and_bound_result(&raw);
    let mut was_capped = redacted.len() < raw.len()
        && redacted.len() >= orbyn_harness::MAX_REDACTED_RESULT_BYTES.saturating_sub(32);
    if redacted.len() > max_bytes {
        let mut end = max_bytes;
        while end > 0 && !redacted.is_char_boundary(end) {
            end -= 1;
        }
        redacted.truncate(end);
        if let Some(open) = redacted
            .rfind("[hidden: ")
            .filter(|&idx| !redacted[idx..].contains(']'))
        {
            redacted.truncate(open);
        }
        was_capped = true;
    }
    (redacted, was_capped)
}
