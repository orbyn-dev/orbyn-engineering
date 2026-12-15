use super::super::*;
use super::trackers::LastStepTracker;

const STALL_DIRTY_FILES_MAX: usize = 15;
const STALL_GIT_STATUS_TIMEOUT: Duration = Duration::from_secs(5);
const STALL_GIT_CHECKPOINT_TIMEOUT: Duration = Duration::from_secs(10);

fn linked_worktree_git_dir(cwd: &Path) -> Option<PathBuf> {
    let dot_git = cwd.join(".git");
    if !dot_git.is_file() {
        return None;
    }
    let content = std::fs::read_to_string(&dot_git).ok()?;
    let raw = content
        .lines()
        .next()?
        .trim()
        .strip_prefix("gitdir:")?
        .trim();
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    let resolved = if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    };
    resolved.is_dir().then_some(resolved)
}

fn git_operation_in_progress(git_dir: &Path) -> bool {
    [
        "MERGE_HEAD",
        "REBASE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "BISECT_LOG",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
    ]
    .iter()
    .any(|marker| git_dir.join(marker).exists())
}

async fn checkpoint_stalled_worktree(cwd: &Path) -> Option<String> {
    let work = async {
        crate::source_control::git::git(cwd, &["add", "-A"]).await?;
        crate::source_control::git::git(
            cwd,
            &[
                "-c",
                "user.name=Orbyn",
                "-c",
                "user.email=orbyn@localhost",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--quiet",
                "--no-verify",
                "-m",
                "wip: checkpoint before stalled run ended",
            ],
        )
        .await?;
        let rev = crate::source_control::git::git(cwd, &["rev-parse", "--short", "HEAD"]).await?;
        Ok::<String, CoreError>(String::from_utf8_lossy(&rev).trim().to_owned())
    };
    match tokio::time::timeout(STALL_GIT_CHECKPOINT_TIMEOUT, work).await {
        Ok(Ok(sha)) if !sha.is_empty() => Some(sha),
        Ok(Ok(_)) => None,
        Ok(Err(error)) => {
            tracing::debug!(%error, cwd = %cwd.display(), "could not create wip checkpoint for stalled worktree");
            None
        }
        Err(_) => {
            tracing::debug!(cwd = %cwd.display(), "timed out creating wip checkpoint for stalled worktree");
            None
        }
    }
}

pub(super) async fn stall_failure_message(
    base: String,
    thread: &Thread,
    last_step: &LastStepTracker,
) -> String {
    let mut lines = vec![base];
    let cwd = Path::new(&thread.cwd);
    if cwd.is_dir() {
        let status = tokio::time::timeout(
            STALL_GIT_STATUS_TIMEOUT,
            crate::source_control::git::git(cwd, &["status", "--short"]),
        )
        .await;
        match status {
            Ok(Ok(stdout)) => {
                let text = String::from_utf8_lossy(&stdout);
                let dirty_lines: Vec<&str> = text
                    .trim_end()
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .collect();
                if dirty_lines.is_empty() {
                    lines.push(format!("Worktree: {} (clean)", cwd.display()));
                } else {
                    lines.push(format!("Worktree: {}", cwd.display()));
                    lines.push("Dirty files:".into());
                    for entry in dirty_lines.iter().take(STALL_DIRTY_FILES_MAX) {
                        lines.push(format!("  {entry}"));
                    }
                    if dirty_lines.len() > STALL_DIRTY_FILES_MAX {
                        lines.push(format!(
                            "  (+{} more)",
                            dirty_lines.len() - STALL_DIRTY_FILES_MAX
                        ));
                    }
                    if thread.worktree.is_some()
                        && let Some(git_dir) = linked_worktree_git_dir(cwd)
                        && !git_operation_in_progress(&git_dir)
                        && let Some(sha) = checkpoint_stalled_worktree(cwd).await
                    {
                        lines.push(format!("Checkpoint: {sha} (wip commit)"));
                    }
                }
            }
            Ok(Err(error)) => {
                tracing::debug!(%error, cwd = %cwd.display(), "could not inspect git status on stalled run");
                lines.push(format!("Worktree: {}", cwd.display()));
            }
            Err(_) => {
                tracing::debug!(cwd = %cwd.display(), "timed out inspecting git status on stalled run");
                lines.push(format!("Worktree: {}", cwd.display()));
            }
        }
    }
    if let Some(step) = last_step.last_step_summary() {
        lines.push(format!("Last step: {step}"));
    }
    if let Some(tail) = last_step.last_output_tail() {
        lines.push(format!("Last output: {tail}"));
    }
    lines.join("\n")
}
