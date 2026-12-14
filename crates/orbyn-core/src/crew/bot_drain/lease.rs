use std::collections::{BTreeSet, HashMap};

use orbyn_contracts::{
    BotQueueItem, BotSessionState, CREW_MAX_DEPTH, CrewGoalAttempt, DelegatedTaskState,
};

use super::{BotDrainScheduler, BotSession, SessionKey};
use crate::error::{CoreError, Result};

/// Normalizes a path or glob prefix for cross-platform overlap comparison:
/// - converts `\` to `/` and collapses repeated slashes
/// - lowercases Windows drive-letter prefixes (`C:/...` -> `c:/...`)
/// - resolves `.` and `..` segments
/// - strips glob wildcards (`/**`, `/*`, trailing `*`) so `crates/crew/**` overlaps `crates/crew/profile.rs`
/// - maps empty / repo-root (`""`, `"."`, `"./"`, `"*"`, `"**"`) to `"."` (repo-wide write lease).
fn normalize_lease_path(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/");
    // Lowercase Windows drive letter prefix like `C:/...`
    if s.len() >= 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':' {
        let mut chars = s.chars();
        let drive = chars.next().unwrap().to_ascii_lowercase();
        s = format!("{drive}{}", chars.as_str());
    }

    let is_abs = s.starts_with('/');
    let mut drive_prefix: Option<String> = None;
    let body = if s.len() >= 2 && s.as_bytes()[1] == b':' {
        drive_prefix = Some(s[..2].to_owned());
        s[2..].trim_start_matches('/')
    } else {
        s.as_str()
    };

    let mut parts: Vec<&str> = Vec::new();
    for seg in body.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        // Stop at the first glob wildcard segment so `crates/crew/**` or `crates/crew/*.rs`
        // normalizes to the enclosing directory `crates/crew`.
        if seg.contains('*') || seg.contains('?') {
            break;
        }
        if seg == ".." {
            parts.pop();
        } else {
            parts.push(seg);
        }
    }

    if let Some(drive) = drive_prefix {
        if parts.is_empty() {
            format!("{drive}/")
        } else {
            format!("{drive}/{}", parts.join("/"))
        }
    } else if is_abs {
        if parts.is_empty() {
            "/".to_owned()
        } else {
            format!("/{}", parts.join("/"))
        }
    } else if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// Returns true if two paths or glob prefixes overlap (exact match, ancestor/descendant,
/// or either is repo-root `"."` / `"/"`).
pub fn paths_overlap(a: &str, b: &str) -> bool {
    let na = normalize_lease_path(a);
    let nb = normalize_lease_path(b);
    if na == nb {
        return true;
    }
    if na == "." || nb == "." || na == "/" || nb == "/" {
        return true;
    }
    na.strip_prefix(&nb)
        .is_some_and(|rest| rest.starts_with('/'))
        || nb
            .strip_prefix(&na)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Validates Region C (`DelegatedTaskState`) transitions.
pub fn validate_task_transition(from: DelegatedTaskState, to: DelegatedTaskState) -> Result<()> {
    use DelegatedTaskState::*;
    let allowed = matches!(
        (from, to),
        (Open, Running)
            | (Running, WaitingApproval)
            | (WaitingApproval, Running)
            | (WaitingApproval, Stopped)
            | (Running, Stopped)
            | (Stopped, Running)
            | (Running, Failed)
            | (Failed, Running)
            | (Running, Completed)
    );
    if allowed {
        Ok(())
    } else {
        Err(CoreError::Invalid(format!(
            "invalid delegated task transition: {from:?} -> {to:?}"
        )))
    }
}

/// Enforces `StrictDepthOne`: returns the child depth (`parent_depth + 1`) if allowed,
/// or an error if `parent_depth >= CREW_MAX_DEPTH` (`1`).
pub fn validate_helper_spawn_depth(parent_depth: u8) -> Result<u8> {
    if parent_depth >= CREW_MAX_DEPTH {
        return Err(CoreError::Invalid(format!(
            "StrictDepthOne: sub-worker at depth {parent_depth} cannot spawn further helpers (max_depth = {CREW_MAX_DEPTH})"
        )));
    }
    Ok(parent_depth + 1)
}

/// Keep the existing scheduler diagnostics private. Goal snapshots expose only the
/// category of the conflict, including when a different thread holds the lease.
pub(super) enum LeaseConflict<'a> {
    Project(&'a str, &'a str),
    Worktree(&'a str, &'a str),
    Paths(&'a str, &'a str, &'a str),
}

impl LeaseConflict<'_> {
    fn explanation(&self) -> &'static str {
        match self {
            Self::Project(..) => "Waiting for exclusive project write access.",
            Self::Worktree(..) => "Another worker is writing in this worktree.",
            Self::Paths(..) => "Another worker is writing to overlapping files.",
        }
    }

    pub(super) fn error(self) -> CoreError {
        CoreError::Invalid(match self {
            Self::Project(bot, project) => format!(
                "SingleWriteLease: unscoped writer conflicts with active writer bot '{bot}' in project '{project}'"
            ),
            Self::Worktree(path, bot) => {
                format!("SingleWriteLease: worktree '{path}' is already held by writer bot '{bot}'")
            }
            Self::Paths(path, held, bot) => format!(
                "SingleWriteLease: path '{path}' overlaps '{held}' held by writer bot '{bot}'"
            ),
        })
    }
}

impl BotDrainScheduler {
    /// Returns true when `owned_paths` grants unrestricted repo-wide write access (empty list,
    /// `"**"`, `"."`, `"./"`, or any glob normalizing to `"."`).
    pub(in crate::crew) fn is_unscoped_write_lease(owned_paths: &[String]) -> bool {
        owned_paths.is_empty()
            || owned_paths.iter().any(|p| {
                let trimmed = p.trim();
                matches!(trimmed, "" | "**" | "." | "./") || normalize_lease_path(trimmed) == "."
            })
    }

    /// Conservative preview for assigning a temporary slot. Admission still goes
    /// through try_acquire and check_write_lease, which remain authoritative.
    pub(in crate::crew) fn parallel_occupancy(
        &self,
        project: &str,
        thread: &str,
        preset: &str,
        paths: &[String],
        limit: u32,
    ) -> Option<BTreeSet<String>> {
        if limit < 2 || Self::is_unscoped_write_lease(paths) {
            return None;
        }
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let mut busy = BTreeSet::new();
        let mut occupied = 0;
        for session in sessions.values().filter(|s| s.project_id == project) {
            if session.state == BotSessionState::Dormant {
                continue;
            }
            if session.thread_id == thread {
                if session.state == BotSessionState::Retired && session.bot_id == preset {
                    return None;
                }
                busy.insert(session.bot_id.clone());
            }
            if session.state == BotSessionState::Retired {
                continue;
            }
            occupied += 1;
            if occupied >= limit {
                return None;
            }
            for item in session.active_item.iter().chain(&session.queue) {
                if item.is_writer
                    && (Self::is_unscoped_write_lease(&item.owned_paths)
                        || paths.iter().any(|path| {
                            item.owned_paths
                                .iter()
                                .any(|held| paths_overlap(path, held))
                        }))
                {
                    return None;
                }
            }
        }
        Some(busy)
    }

    /// Checks `SingleWriteLease` for a candidate writer item against all active/paused writer
    /// sessions in the same project (excluding `exclude_key`).
    /// Any writer with empty `owned_paths` or a repo-wide glob (`"**"`, `"."`) holds a
    /// project-wide write lease regardless of `worktree_path` and conflicts with any other
    /// writer in the same project.
    pub(super) fn check_write_lease<'a>(
        sessions: &'a HashMap<SessionKey, BotSession>,
        exclude_key: &SessionKey,
        candidate: &'a BotQueueItem,
    ) -> std::result::Result<(), LeaseConflict<'a>> {
        if !candidate.is_writer {
            return Ok(());
        }
        let cand_unscoped = Self::is_unscoped_write_lease(&candidate.owned_paths);
        for (other_key, other) in sessions {
            if other_key == exclude_key
                || other.project_id != candidate.project_id
                || !other.holds_write_lease()
            {
                continue;
            }
            let Some(other_item) = other.active_item.as_ref() else {
                continue;
            };
            let other_unscoped = Self::is_unscoped_write_lease(&other_item.owned_paths);
            if cand_unscoped || other_unscoped {
                return Err(LeaseConflict::Project(&other.bot_id, &candidate.project_id));
            }
            if let (Some(cand_wt), Some(other_wt)) = (
                candidate.worktree_path.as_deref(),
                other_item.worktree_path.as_deref(),
            ) && normalize_lease_path(cand_wt) == normalize_lease_path(other_wt)
            {
                return Err(LeaseConflict::Worktree(cand_wt, &other.bot_id));
            }
            for cand_path in &candidate.owned_paths {
                for other_path in &other_item.owned_paths {
                    if paths_overlap(cand_path, other_path) {
                        return Err(LeaseConflict::Paths(cand_path, other_path, &other.bot_id));
                    }
                }
            }
        }
        Ok(())
    }

    /// Display a single current scheduler observation per live attempt. These fixed labels
    /// never expose paths or a different thread's name, bot ID, prompt or task ID.
    pub(crate) fn describe_goal_waits(
        &self,
        thread: &str,
        attempts: &mut [CrewGoalAttempt],
        max_parallel: Option<u32>,
    ) {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        for attempt in attempts {
            let queued = attempt.state == "queued";
            if !queued && attempt.state != "running" {
                continue;
            }
            let key = (thread.to_owned(), attempt.bot_id.clone());
            let reason = Self::goal_wait(&sessions, &key, &attempt.task_id, max_parallel);
            attempt.wait_reason = reason
                .or(queued.then_some("Queue reason unavailable."))
                .map(str::to_owned);
        }
    }

    pub(super) fn goal_wait(
        sessions: &HashMap<SessionKey, BotSession>,
        key: &SessionKey,
        task_id: &str,
        max_parallel: Option<u32>,
    ) -> Option<&'static str> {
        let session = sessions.get(key)?;
        if session
            .active_item
            .as_ref()
            .is_some_and(|a| a.task_id == task_id)
        {
            if session.active_task_state == Some(DelegatedTaskState::WaitingApproval) {
                return Some("Waiting for approval.");
            }
            return match session.state {
                BotSessionState::Paused => Some("This worker is paused."),
                BotSessionState::Acquiring => Some("Preparing the worker."),
                _ => None,
            };
        }
        let front = session.queue.front()?;
        if front.task_id != task_id {
            // A later task is blocked by FIFO even if the head also lacks a slot.
            return session
                .queue
                .iter()
                .any(|item| item.task_id == task_id)
                .then_some("Waiting for earlier tasks on this worker.");
        }
        if session.state == BotSessionState::Paused {
            return Some("This worker is paused.");
        }
        if session.active_item.is_some() {
            return Some("Waiting for this worker to finish its current task.");
        }
        if session.state != BotSessionState::Queued {
            return None;
        }
        if let Some(limit) = max_parallel {
            let used = sessions
                .values()
                .filter(|s| s.project_id == session.project_id && s.holds_slot())
                .take(limit as usize)
                .count();
            if used >= limit as usize {
                return Some("Waiting for a project worker slot.");
            }
        }
        Self::check_write_lease(sessions, key, front)
            .err()
            .map(|conflict| conflict.explanation())
    }
}
