//! Isolated disposable worktrees, cross-platform process execution, and startup cleanup (#6090).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use orbyn_contracts::{CompatCheckSpec, CompatPairKind, CompatPairOutcome, CompatPairResult};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::sync::CancellationToken;

use crate::error::{CoreError, Result};
use crate::host::process::ManagedChild;
use crate::source_control::git::git_hardened;

const MAX_READ_BYTES_PER_STREAM: usize = 32 * 1024;
const MAX_EVIDENCE_BYTES: usize = 16 * 1024;
const PIPE_CHUNK_BYTES: usize = 4096;
const POST_KILL_DRAIN_MS: u64 = 500;

pub(super) fn pair_slug(pair: CompatPairKind) -> &'static str {
    match pair {
        CompatPairKind::CurrentCurrent => "current_current",
        CompatPairKind::CurrentCandidate => "current_candidate",
        CompatPairKind::CandidateCurrent => "candidate_current",
        CompatPairKind::CandidateCandidate => "candidate_candidate",
    }
}

pub(super) fn compat_root(data_dir: &Path) -> PathBuf {
    data_dir.join("compat")
}

/// Remove just this registration. A repository-wide prune could retire unrelated worktrees.
fn remove_worktree_sync(repo: &Path, worktree: &Path) {
    if !repo.is_dir() || worktree.is_symlink() {
        return;
    }
    let wt_str = worktree.to_string_lossy().into_owned();
    let mut remove = crate::source_control::git::command(repo).into_std();
    let _ = remove
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(["worktree", "remove", "--force", "--", &wt_str])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Startup only touches known pair directories. A missing or untrusted repository
/// is never used as a Git command working directory.
pub(super) fn recover_matrix(
    root: &Path,
    id: &str,
    service: Option<&super::spec::RepoTarget>,
    client: Option<&super::spec::RepoTarget>,
) {
    let matrix = root.join(id);
    if !safe_id(id) || matrix.is_symlink() || !matrix.is_dir() {
        return;
    }
    for pair in crate::store::repo_compat::ALL_PAIRS {
        let dir = matrix.join(pair_slug(pair));
        if !dir.is_dir() || dir.is_symlink() {
            continue;
        }
        for (repo, name) in [(service, "service"), (client, "client")] {
            if let Some(repo) = repo {
                remove_worktree_sync(&repo.path, &dir.join(name));
            }
        }
        if let Err(error) = std::fs::remove_dir_all(&dir) {
            tracing::warn!(%error, "could not remove interrupted compatibility workspace");
        }
    }
    let _ = std::fs::remove_dir(matrix);
}

fn safe_id(id: &str) -> bool {
    id.len() == 26 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// RAII guard that guarantees both disposable worktrees and their staging folder are removed on drop.
struct CompatWorktreeGuard {
    service_repo: PathBuf,
    service_wt: PathBuf,
    client_repo: PathBuf,
    client_wt: PathBuf,
    pair_dir: PathBuf,
    matrix_dir: PathBuf,
}

impl Drop for CompatWorktreeGuard {
    fn drop(&mut self) {
        remove_worktree_sync(&self.service_repo, &self.service_wt);
        remove_worktree_sync(&self.client_repo, &self.client_wt);
        let _ = std::fs::remove_dir_all(&self.pair_dir);
        let _ = std::fs::remove_dir(&self.matrix_dir);
    }
}

async fn create_detached_worktree(repo: &Path, target: &Path, sha: &str) -> Result<()> {
    let target_str = target.to_string_lossy().into_owned();
    git_hardened(
        repo,
        &["worktree", "add", "--detach", "--", &target_str, sha],
    )
    .await?;
    Ok(())
}

fn spawn_check_command(
    check: &CompatCheckSpec,
    service_wt: &Path,
    client_wt: &Path,
    service_sha: &str,
    client_sha: &str,
    pair: CompatPairKind,
) -> std::io::Result<ManagedChild> {
    let tool = crate::host::process::resolve(&check.command[0])
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    let mut std_cmd = std::process::Command::new(tool.program);
    std_cmd.args(tool.prefix);
    crate::host::child_env::for_tool(&mut std_cmd);
    std_cmd
        .args(&check.command[1..])
        .current_dir(service_wt)
        .env("ORBYN_COMPAT_SERVICE_DIR", service_wt)
        .env("ORBYN_COMPAT_CLIENT_DIR", client_wt)
        .env("ORBYN_COMPAT_SERVICE_SHA", service_sha)
        .env("ORBYN_COMPAT_CLIENT_SHA", client_sha)
        .env("ORBYN_COMPAT_PAIR", pair_slug(pair));

    let mut cmd = tokio::process::Command::from(std_cmd);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    match ManagedChild::spawn(cmd) {
        Ok(child) => Ok(child),
        Err(CoreError::Io(io_err)) => Err(io_err),
        Err(other) => Err(std::io::Error::other(other.to_string())),
    }
}

async fn read_bounded<R: AsyncRead + Unpin>(mut reader: R, max_bytes: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(max_bytes.min(PIPE_CHUNK_BYTES));
    let mut truncated = false;
    let mut buf = [0u8; PIPE_CHUNK_BYTES];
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
        Ok(Err(_)) | Err(_) => {
            handle.abort();
            (Vec::new(), false)
        }
    }
}

pub(super) fn redact_and_cap_evidence(raw: &str) -> String {
    let redacted = crate::redaction::redact(raw);
    if redacted.len() <= MAX_EVIDENCE_BYTES {
        return redacted;
    }
    let suffix = "\n...[truncated]";
    let budget = MAX_EVIDENCE_BYTES.saturating_sub(suffix.len());
    let mut end = budget.min(redacted.len());
    while end > 0 && !redacted.is_char_boundary(end) {
        end -= 1;
    }
    if let Some(open) = redacted[..end]
        .rfind("[hidden: ")
        .filter(|&idx| !redacted[idx..end].contains(']'))
    {
        end = open;
    }
    format!("{}{}", &redacted[..end], suffix)
}

fn format_evidence(
    note: Option<&str>,
    stdout: &[u8],
    stdout_trunc: bool,
    stderr: &[u8],
    stderr_trunc: bool,
) -> Option<String> {
    let mut sections = Vec::new();
    if let Some(note) = note {
        sections.push(note.to_owned());
    }
    let out = String::from_utf8_lossy(stdout).trim().to_owned();
    if !out.is_empty() {
        let mark = if stdout_trunc {
            "\n[stdout truncated]"
        } else {
            ""
        };
        sections.push(format!("stdout:\n{out}{mark}"));
    }
    let err = String::from_utf8_lossy(stderr).trim().to_owned();
    if !err.is_empty() {
        let mark = if stderr_trunc {
            "\n[stderr truncated]"
        } else {
            ""
        };
        sections.push(format!("stderr:\n{err}{mark}"));
    }
    if sections.is_empty() {
        None
    } else {
        Some(redact_and_cap_evidence(&sections.join("\n\n")))
    }
}

pub(super) struct PairExecutionInput<'a> {
    pub data_dir: &'a Path,
    pub matrix_id: &'a str,
    pub pair: CompatPairKind,
    pub service_repo: &'a Path,
    pub service_sha: &'a str,
    pub client_repo: &'a Path,
    pub client_sha: &'a str,
    pub check: &'a CompatCheckSpec,
    pub check_fingerprint: &'a str,
    pub environment_fingerprint: &'a str,
}

/// Runs the authorized check in two disposable detached worktrees for `pair`.
pub(super) async fn execute_pair(
    input: PairExecutionInput<'_>,
    cancel: &CancellationToken,
) -> CompatPairResult {
    let started = Instant::now();
    let matrix_dir = compat_root(input.data_dir).join(input.matrix_id);
    let pair_dir = matrix_dir.join(pair_slug(input.pair));
    let service_wt = pair_dir.join("service");
    let client_wt = pair_dir.join("client");

    let make_result =
        |outcome: CompatPairOutcome, exit_code: Option<i32>, evidence: Option<String>| {
            CompatPairResult {
                pair: input.pair,
                service_sha: input.service_sha.to_owned(),
                client_sha: input.client_sha.to_owned(),
                check_fingerprint: input.check_fingerprint.to_owned(),
                environment_fingerprint: input.environment_fingerprint.to_owned(),
                outcome,
                exit_code,
                duration_ms: Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)),
                evidence,
                stale: false,
                stale_reason: None,
                finished_at: Some(crate::util::now()),
            }
        };

    if !safe_id(input.matrix_id)
        || compat_root(input.data_dir).is_symlink()
        || matrix_dir.is_symlink()
        || pair_dir.is_symlink()
    {
        return make_result(
            CompatPairOutcome::Error,
            None,
            Some("Unsafe compatibility workspace.".into()),
        );
    }
    if pair_dir.exists() {
        remove_worktree_sync(input.service_repo, &service_wt);
        remove_worktree_sync(input.client_repo, &client_wt);
        let _ = std::fs::remove_dir_all(&pair_dir);
    }

    if let Err(error) = std::fs::create_dir_all(&pair_dir) {
        return make_result(
            CompatPairOutcome::Error,
            None,
            Some(redact_and_cap_evidence(&format!(
                "Failed to prepare compatibility workspace: {error}"
            ))),
        );
    }

    let _guard = CompatWorktreeGuard {
        service_repo: input.service_repo.to_path_buf(),
        service_wt: service_wt.clone(),
        client_repo: input.client_repo.to_path_buf(),
        client_wt: client_wt.clone(),
        pair_dir: pair_dir.clone(),
        matrix_dir,
    };

    if cancel.is_cancelled() {
        return make_result(
            CompatPairOutcome::Cancelled,
            None,
            Some("Cancelled.".to_owned()),
        );
    }

    if let Err(error) =
        create_detached_worktree(input.service_repo, &service_wt, input.service_sha).await
    {
        return make_result(
            CompatPairOutcome::Error,
            None,
            Some(redact_and_cap_evidence(&format!(
                "Failed to prepare service worktree: {error}"
            ))),
        );
    }
    if let Err(error) =
        create_detached_worktree(input.client_repo, &client_wt, input.client_sha).await
    {
        return make_result(
            CompatPairOutcome::Error,
            None,
            Some(redact_and_cap_evidence(&format!(
                "Failed to prepare client worktree: {error}"
            ))),
        );
    }
    if cancel.is_cancelled() {
        return make_result(
            CompatPairOutcome::Cancelled,
            None,
            Some("Cancelled.".to_owned()),
        );
    }

    let mut managed = match spawn_check_command(
        input.check,
        &service_wt,
        &client_wt,
        input.service_sha,
        input.client_sha,
        input.pair,
    ) {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return make_result(
                CompatPairOutcome::MissingTool,
                None,
                Some(redact_and_cap_evidence(&format!(
                    "Executable '{}' not found: {err}",
                    input.check.command[0]
                ))),
            );
        }
        Err(err) => {
            return make_result(
                CompatPairOutcome::Error,
                None,
                Some(redact_and_cap_evidence(&format!(
                    "Failed to spawn '{}': {err}",
                    input.check.command[0]
                ))),
            );
        }
    };

    let stdout_task = managed
        .child_mut()
        .stdout
        .take()
        .map(|pipe| tokio::spawn(read_bounded(pipe, MAX_READ_BYTES_PER_STREAM)));
    let stderr_task = managed
        .child_mut()
        .stderr
        .take()
        .map(|pipe| tokio::spawn(read_bounded(pipe, MAX_READ_BYTES_PER_STREAM)));

    enum WaitState {
        Exited(std::io::Result<std::process::ExitStatus>),
        TimedOut,
        Cancelled,
    }

    let timeout = Duration::from_secs(u64::from(input.check.timeout_secs));
    let wait_state = tokio::select! {
        biased;
        () = cancel.cancelled() => WaitState::Cancelled,
        res = tokio::time::timeout(timeout, managed.wait()) => match res {
            Ok(status) => WaitState::Exited(status),
            Err(_) => WaitState::TimedOut,
        },
    };

    managed.tree().end_turn();
    if matches!(wait_state, WaitState::TimedOut | WaitState::Cancelled) {
        let _ = managed.child_mut().kill().await;
        let _ = managed.wait().await;
    }
    drop(managed);

    let (raw_out, out_trunc) = join_reader(stdout_task).await;
    let (raw_err, err_trunc) = join_reader(stderr_task).await;

    match wait_state {
        WaitState::Cancelled => make_result(
            CompatPairOutcome::Cancelled,
            None,
            format_evidence(Some("Cancelled."), &raw_out, out_trunc, &raw_err, err_trunc),
        ),
        WaitState::TimedOut => make_result(
            CompatPairOutcome::Timeout,
            None,
            format_evidence(
                Some(&format!(
                    "Check timed out after {}s.",
                    input.check.timeout_secs
                )),
                &raw_out,
                out_trunc,
                &raw_err,
                err_trunc,
            ),
        ),
        WaitState::Exited(Ok(status)) => {
            let code = status.code();
            let outcome = match code {
                Some(0) => CompatPairOutcome::Pass,
                Some(1) => CompatPairOutcome::ContractFail,
                _ => CompatPairOutcome::Error,
            };
            make_result(
                outcome,
                code,
                format_evidence(None, &raw_out, out_trunc, &raw_err, err_trunc),
            )
        }
        WaitState::Exited(Err(err)) => make_result(
            CompatPairOutcome::Error,
            None,
            format_evidence(
                Some(&format!("Failed waiting for check process: {err}")),
                &raw_out,
                out_trunc,
                &raw_err,
                err_trunc,
            ),
        ),
    }
}
