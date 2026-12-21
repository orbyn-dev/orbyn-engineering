//! Read-only local prerequisite evaluation for scheduled automations, plus bounded
//! timeout, cancellation, and per-task in-flight deduplication.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::TaskPrerequisite;
use tokio_util::sync::CancellationToken;

use crate::error::{CoreError, Result};

/// Bounded deadline for a read-only local prerequisite check.
pub const DEFAULT_PREREQUISITE_TIMEOUT: Duration = Duration::from_secs(5);

/// Result of evaluating a task's read-only local prerequisite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PrerequisiteOutcome {
    /// Prerequisite passed; `next_state` is persisted once the run is admitted.
    Met { next_state: Option<String> },
    /// Prerequisite is cleanly unmet; skip without creating a thread or calling a provider.
    Unmet { reason: String },
    /// Check could not complete (timeout, lost checkout access, git failure); fail closed.
    Error { reason: String },
    /// Check was cancelled while in flight; do not launch.
    Cancelled { reason: String },
}

/// Process-local runtime guard for scheduled automations.
pub struct AutomationRuntime {
    in_flight: Arc<Mutex<HashMap<String, CancellationToken>>>,
    prerequisite_timeout: Mutex<Duration>,
    #[cfg(any(test, feature = "test-support"))]
    prerequisite_delay: Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    entered: Arc<tokio::sync::Notify>,
}

impl Default for AutomationRuntime {
    fn default() -> Self {
        Self {
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            prerequisite_timeout: Mutex::new(DEFAULT_PREREQUISITE_TIMEOUT),
            #[cfg(any(test, feature = "test-support"))]
            prerequisite_delay: Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            entered: Arc::new(tokio::sync::Notify::new()),
        }
    }
}

/// Releases a task's in-flight slot automatically when dropped.
pub(super) struct InFlightTaskGuard {
    in_flight: Arc<Mutex<HashMap<String, CancellationToken>>>,
    task_id: String,
    token: CancellationToken,
}

impl InFlightTaskGuard {
    pub(super) fn cancel_token(&self) -> CancellationToken {
        self.token.clone()
    }
}

impl Drop for InFlightTaskGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.in_flight.lock() {
            guard.remove(&self.task_id);
        }
    }
}

impl AutomationRuntime {
    /// Claims the in-flight slot for `task_id`. Returns `None` if a firing for the
    /// same task is already evaluating or starting, preventing duplicate concurrent delivery.
    pub(super) fn enter(&self, task_id: &str) -> Option<InFlightTaskGuard> {
        let mut guard = self.in_flight.lock().ok()?;
        if guard.contains_key(task_id) {
            return None;
        }
        let token = CancellationToken::new();
        guard.insert(task_id.to_owned(), token.clone());
        drop(guard);
        #[cfg(any(test, feature = "test-support"))]
        self.entered.notify_waiters();
        Some(InFlightTaskGuard {
            in_flight: Arc::clone(&self.in_flight),
            task_id: task_id.to_owned(),
            token,
        })
    }

    /// Cancels an in-flight prerequisite check for `task_id`, if one is active.
    pub fn cancel(&self, task_id: &str) -> bool {
        let Ok(guard) = self.in_flight.lock() else {
            return false;
        };
        if let Some(token) = guard.get(task_id) {
            token.cancel();
            true
        } else {
            false
        }
    }

    /// Whether a firing for `task_id` is currently in flight.
    pub fn is_in_flight(&self, task_id: &str) -> bool {
        self.in_flight
            .lock()
            .is_ok_and(|guard| guard.contains_key(task_id))
    }

    pub(super) fn timeout(&self) -> Duration {
        self.prerequisite_timeout
            .lock()
            .map_or(DEFAULT_PREREQUISITE_TIMEOUT, |guard| *guard)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_timeout(&self, timeout: Duration) {
        if let Ok(mut guard) = self.prerequisite_timeout.lock() {
            *guard = timeout;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_delay(&self, delay: Option<Duration>) {
        if let Ok(mut guard) = self.prerequisite_delay.lock() {
            *guard = delay;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn wait_for_in_flight(&self, task_id: &str) {
        loop {
            let notified = self.entered.notified();
            if self.is_in_flight(task_id) {
                return;
            }
            notified.await;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn delay(&self) -> Option<Duration> {
        self.prerequisite_delay.lock().ok().and_then(|guard| *guard)
    }
}

/// Validates a prerequisite configuration before saving a scheduled task.
pub(super) fn validate_prerequisite(prerequisite: Option<&TaskPrerequisite>) -> Result<()> {
    let Some(prerequisite) = prerequisite else {
        return Ok(());
    };
    match prerequisite {
        TaskPrerequisite::BranchChanged { branch: Some(name) } => {
            if !is_safe_branch_name(name) {
                return Err(CoreError::Invalid(
                    "Choose a valid branch name for the prerequisite.".into(),
                ));
            }
            Ok(())
        }
        TaskPrerequisite::BranchChanged { branch: None } => Ok(()),
    }
}

/// Strict Git branch-ref validation matching `git check-ref-format --branch` (same rules
/// as `orbyn_scm::branch_names::is_valid_branch_name`, without the 64-char generated-name cap).
fn is_safe_branch_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name != "HEAD"
        && name != "@"
        && !name.ends_with('.')
        && !name.ends_with('/')
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains("//")
        && !name.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\' | '\u{7f}')
        })
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

/// Evaluates `prerequisite` against the verified `checkout` with bounded timeout and cancellation.
pub(super) async fn evaluate_prerequisite(
    runtime: &AutomationRuntime,
    cancel: &CancellationToken,
    prerequisite: &TaskPrerequisite,
    checkout: &Path,
    default_branch: Option<&str>,
    last_state: Option<&str>,
) -> PrerequisiteOutcome {
    let timeout = runtime.timeout();
    let eval = async {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(delay) = runtime.delay() {
            tokio::time::sleep(delay).await;
        }
        match prerequisite {
            TaskPrerequisite::BranchChanged { branch } => {
                evaluate_branch_changed(checkout, default_branch, branch.as_deref(), last_state)
                    .await
            }
        }
    };
    tokio::select! {
        biased;
        () = cancel.cancelled() => PrerequisiteOutcome::Cancelled {
            reason: "Prerequisite check was cancelled.".into(),
        },
        result = tokio::time::timeout(timeout, eval) => match result {
            Ok(outcome) => outcome,
            Err(_) => PrerequisiteOutcome::Error {
                reason: format!("Prerequisite check timed out after {}ms.", timeout.as_millis()),
            },
        }
    }
}

async fn evaluate_branch_changed(
    checkout: &Path,
    default_branch: Option<&str>,
    explicit_branch: Option<&str>,
    last_state: Option<&str>,
) -> PrerequisiteOutcome {
    match tokio::fs::metadata(checkout).await {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            return PrerequisiteOutcome::Error {
                reason: "Scheduled checkout path is not a directory.".into(),
            };
        }
        Err(error) => {
            return PrerequisiteOutcome::Error {
                reason: format!("Scheduled checkout is inaccessible: {error}"),
            };
        }
    }
    if let Err(error) = crate::source_control::git::git(checkout, &["rev-parse", "--git-dir"]).await
    {
        return PrerequisiteOutcome::Error {
            reason: format!("Could not read Git repository in scheduled checkout: {error}"),
        };
    }

    let target_branch = match explicit_branch {
        Some(name) => {
            if !is_safe_branch_name(name) {
                return PrerequisiteOutcome::Error {
                    reason: "Invalid prerequisite branch name.".into(),
                };
            }
            name.to_owned()
        }
        None => match default_branch {
            Some(saved) if is_safe_branch_name(saved) => saved.to_owned(),
            _ => match current_branch(checkout).await {
                Ok(Some(branch)) => branch,
                Ok(None) => {
                    return PrerequisiteOutcome::Unmet {
                        reason: "Scheduled checkout is not on a branch (detached HEAD).".into(),
                    };
                }
                Err(reason) => return PrerequisiteOutcome::Error { reason },
            },
        },
    };

    let spec = format!("refs/heads/{target_branch}^{{commit}}");
    let output = match crate::source_control::git::git_raw(
        checkout,
        &["rev-parse", "--verify", "--quiet", &spec],
    )
    .await
    {
        Ok(output) => output,
        Err(error) => {
            return PrerequisiteOutcome::Error {
                reason: format!("Could not inspect branch '{target_branch}': {error}"),
            };
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return if stderr.is_empty() {
            PrerequisiteOutcome::Unmet {
                reason: format!("Expected branch '{target_branch}' was not found in the checkout."),
            }
        } else {
            PrerequisiteOutcome::Error {
                reason: format!("Could not read branch '{target_branch}': {stderr}"),
            }
        };
    }

    let sha = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let current_state = format!("refs/heads/{target_branch}:{sha}");
    if last_state == Some(current_state.as_str()) {
        let short = &sha[..sha.len().min(7)];
        return PrerequisiteOutcome::Unmet {
            reason: format!(
                "Branch '{target_branch}' has not changed since the last run ({short})."
            ),
        };
    }
    PrerequisiteOutcome::Met {
        next_state: Some(current_state),
    }
}

async fn current_branch(checkout: &Path) -> std::result::Result<Option<String>, String> {
    let output = crate::source_control::git::git_raw(checkout, &["symbolic-ref", "HEAD"])
        .await
        .map_err(|error| format!("Could not read current branch: {error}"))?;
    if !output.status.success() {
        return Ok(None);
    }
    let head = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Ok(head
        .strip_prefix("refs/heads/")
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned))
}

/// Reusable fixture helpers for scheduled automation prerequisite tests and #4403 qualification.
#[cfg(any(test, feature = "test-support"))]
pub struct ScheduledPrerequisiteFixture;

#[cfg(any(test, feature = "test-support"))]
impl ScheduledPrerequisiteFixture {
    /// Initializes a local Git repository at `dir` on `branch` with one commit and returns HEAD SHA.
    pub async fn seed_git_repo(dir: &Path, branch: &str) -> Result<String> {
        tokio::fs::create_dir_all(dir).await?;
        crate::source_control::git::git(dir, &["init", "-b", branch]).await?;
        crate::source_control::git::git(dir, &["config", "user.name", "Orbyn Test"]).await?;
        crate::source_control::git::git(dir, &["config", "user.email", "test@orbyn.local"]).await?;
        Self::commit_file(dir, "README.md", "initial\n", "initial commit").await
    }

    /// Writes `file` inside `repo`, commits it, and returns the new HEAD SHA.
    pub async fn commit_file(
        repo: &Path,
        file: &str,
        contents: &str,
        message: &str,
    ) -> Result<String> {
        tokio::fs::write(repo.join(file), contents).await?;
        crate::source_control::git::git(repo, &["add", file]).await?;
        crate::source_control::git::git(repo, &["commit", "-m", message]).await?;
        let out = crate::source_control::git::git(repo, &["rev-parse", "HEAD"]).await?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    }

    /// Builds an `UpsertTask` configured with a `BranchChanged` prerequisite.
    pub fn branch_changed_task(
        project_id: &str,
        thread_id: Option<String>,
        branch: Option<String>,
        every_minutes: u32,
    ) -> orbyn_contracts::UpsertTask {
        orbyn_contracts::UpsertTask {
            id: None,
            project_id: project_id.to_owned(),
            thread_id,
            name: "Prereq Watch".into(),
            prompt: "Inspect branch changes".into(),
            engine: "claude".into(),
            model: None,
            permission_mode: None,
            schedule: orbyn_contracts::TaskSchedule {
                kind: "interval".into(),
                every_minutes: Some(every_minutes),
                time: None,
                weekdays: Vec::new(),
                utc_offset_minutes: 0,
                after_thread: None,
                only_on_success: false,
            },
            prerequisite: Some(TaskPrerequisite::BranchChanged { branch }),
            crew_workflow: None,
            signature: None,
            secret: None,
            filters: Vec::new(),
            dedupe: None,
            max_age_seconds: None,
            timestamp_path: None,
        }
    }
}
