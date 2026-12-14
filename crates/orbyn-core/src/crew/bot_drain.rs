//! Region D — Bot Execution Session & FIFO Queue (`BotDrainScheduler`),
//! integrated with Region C (`DelegatedTaskState`).
//!
//! Enforces:
//! - Per-`(thread_id, bot_id)` FIFO queue (`VecDeque<BotQueueItem>`)
//! - `max_parallel_bots` concurrency gating per project (`Queued -> Acquiring`)
//! - `SingleWriteLease`: two `Executing`/`Compacting` writer bots in one project never hold
//!   overlapping `owned_paths` or share a write `worktree_path`; read-only bots run concurrently
//! - `StrictDepthOne`: Task Lead bots (`depth = 0`) may spawn bounded helpers at `depth = 1`
//!   (`remaining_depth = 0`); sub-workers at `depth >= 1` can never recurse further.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use orbyn_contracts::{
    BotDrainSnapshot, BotEffort, BotQueueItem, BotSessionState, CREW_MAX_DEPTH, CrewBotConfig,
    CrewGoalAttempt, DelegatedTaskState,
};

/// Optional explicit override when a Crew Bot (Task Lead) spawns a bounded sub-worker (`depth = 1`)
/// or when Chief of Staff retries/escalates a failed delegated task.
/// Any `None` field inherits from the parent/existing task config (never Chief of Staff).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HelperModelOverride {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<BotEffort>,
}

use crate::error::{CoreError, Result};
use crate::store::Store;

type SessionKey = (String, String); // (thread_id, bot_id)

#[derive(Clone, Debug)]
struct BotSession {
    thread_id: String,
    project_id: String,
    bot_id: String,
    state: BotSessionState,
    active_item: Option<BotQueueItem>,
    active_task_state: Option<DelegatedTaskState>,
    last_failed_item: Option<BotQueueItem>,
    queue: VecDeque<BotQueueItem>,
}

impl BotSession {
    fn new(thread_id: String, project_id: String, bot_id: String) -> Self {
        Self {
            thread_id,
            project_id,
            bot_id,
            state: BotSessionState::Dormant,
            active_item: None,
            active_task_state: None,
            last_failed_item: None,
            queue: VecDeque::new(),
        }
    }

    fn snapshot(&self) -> BotDrainSnapshot {
        BotDrainSnapshot {
            thread_id: self.thread_id.clone(),
            project_id: self.project_id.clone(),
            bot_id: self.bot_id.clone(),
            state: self.state,
            active_task_id: self.active_item.as_ref().map(|i| i.task_id.clone()),
            active_task_state: self.active_task_state,
            queue_depth: self.queue.len() as u32,
            queued_task_ids: self.queue.iter().map(|i| i.task_id.clone()).collect(),
            owned_paths: self
                .active_item
                .as_ref()
                .map(|i| i.owned_paths.clone())
                .unwrap_or_default(),
            worktree_path: self
                .active_item
                .as_ref()
                .and_then(|i| i.worktree_path.clone()),
            is_writer: self.active_item.as_ref().is_some_and(|i| i.is_writer),
            depth: self.active_item.as_ref().map(|i| i.depth).unwrap_or(0),
        }
    }

    fn holds_slot(&self) -> bool {
        matches!(
            self.state,
            BotSessionState::Acquiring | BotSessionState::Executing | BotSessionState::Compacting
        )
    }

    fn holds_write_lease(&self) -> bool {
        matches!(
            self.state,
            BotSessionState::Executing | BotSessionState::Compacting | BotSessionState::Paused
        ) && self.active_item.as_ref().is_some_and(|i| i.is_writer)
    }
}

/// Normalizes a path or glob prefix for cross-platform overlap comparison:
/// - converts `\` to `/` and collapses repeated slashes
/// - lowercases Windows drive-letter prefixes (`C:/...` -> `c:/...`)
/// - resolves `.` and `..` segments
/// - strips glob wildcards (`/**`, `/*`, trailing `*`) so `crates/crew/**` overlaps `crates/crew/profile.rs`
/// - maps empty / repo-root (`""`, `"."`, `"./"`, `"*"`, `"**"`) to `"."` (repo-wide write lease).
pub(crate) fn normalize_lease_path(raw: &str) -> String {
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
enum LeaseConflict<'a> {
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

    fn error(self) -> CoreError {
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

/// Owner of Region D bot execution sessions and per-`(thread_id, bot_id)` FIFO queues.
#[derive(Default)]
pub struct BotDrainScheduler {
    /// Serializes lead slot selection through the synchronous queue insertion.
    pub(super) dispatch_guard: Mutex<()>,
    sessions: Mutex<HashMap<SessionKey, BotSession>>,
    store: Option<Arc<Store>>,
}

impl BotDrainScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens a scheduler backed by SQLite persistence, rehydrating all pending FIFO queue items
    /// saved before the previous shutdown/restart in insertion order.
    pub fn with_store(store: Arc<Store>) -> Result<Self> {
        let persisted = store.list_crew_bot_queue_items()?;
        let mut sessions: HashMap<SessionKey, BotSession> = HashMap::new();
        for item in persisted {
            let key = (item.thread_id.clone(), item.bot_id.clone());
            let session = sessions.entry(key).or_insert_with(|| {
                BotSession::new(
                    item.thread_id.clone(),
                    item.project_id.clone(),
                    item.bot_id.clone(),
                )
            });
            session.queue.push_back(item);
            session.state = BotSessionState::Queued;
        }
        Ok(Self {
            dispatch_guard: Mutex::new(()),
            sessions: Mutex::new(sessions),
            store: Some(store),
        })
    }

    /// Registers a bot in `Dormant` state if not already tracked.
    pub fn register_dormant(
        &self,
        thread_id: &str,
        project_id: &str,
        bot_id: &str,
    ) -> BotDrainSnapshot {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let entry = sessions
            .entry((thread_id.to_owned(), bot_id.to_owned()))
            .or_insert_with(|| {
                BotSession::new(
                    thread_id.to_owned(),
                    project_id.to_owned(),
                    bot_id.to_owned(),
                )
            });
        entry.snapshot()
    }

    // Enforce exclusivity at the common queue boundary, including direct mentions, helper
    // dispatch, retry and continue. A goal claim is persisted before it reaches the FIFO.
    pub(super) fn allow_goal_task(&self, thread: &str, task: Option<&str>) -> Result<()> {
        if let Some(store) = &self.store
            && let Some(goal) = store.crew_goal(thread)?
            && matches!(goal.state.as_str(), "planning" | "paused" | "active")
            && !goal
                .attempts
                .iter()
                .any(|a| Some(a.task_id.as_str()) == task && a.state == "queued")
        {
            return Err(CoreError::CrewTaskBusy(
                "Stop or finish this goal before dispatching other bots.".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn remove_goal_tasks(
        &self,
        thread: &str,
        ids: &std::collections::HashSet<&str>,
    ) -> Result<Vec<BotDrainSnapshot>> {
        let mut changes = Vec::new();
        {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            for session in sessions.values_mut().filter(|s| s.thread_id == thread) {
                let owned = |item: &BotQueueItem| ids.contains(item.task_id.as_str());
                let prior = session.queue.len();
                session.queue.retain(|item| !owned(item));
                let active = session.active_item.as_ref().is_some_and(owned);
                if active {
                    session.active_item = None;
                    session.active_task_state = None;
                }
                if session.last_failed_item.as_ref().is_some_and(owned) {
                    session.last_failed_item = None;
                }
                if session.active_item.is_none() && (active || prior != session.queue.len()) {
                    session.state = if session.queue.is_empty() {
                        BotSessionState::Dormant
                    } else {
                        BotSessionState::Queued
                    };
                    changes.push(session.snapshot());
                }
            }
        }
        if let Some(store) = &self.store {
            for id in ids {
                store.remove_crew_bot_queue_item(id)?;
            }
        }
        Ok(changes)
    }

    /// Enqueues a task into `(item.thread_id, item.bot_id)` FIFO queue (`Dormant -> Queued`).
    /// Enforces `StrictDepthOne` (`item.depth <= 1`) and rejects retired sessions.
    pub fn enqueue(&self, item: BotQueueItem) -> Result<BotDrainSnapshot> {
        self.allow_goal_task(&item.thread_id, Some(&item.task_id))?;
        if item.depth > CREW_MAX_DEPTH {
            return Err(CoreError::Invalid(format!(
                "StrictDepthOne: cannot enqueue task '{}' at depth {} (max_depth = {CREW_MAX_DEPTH})",
                item.task_id, item.depth
            )));
        }
        let item_for_store = self.store.as_ref().map(|_| item.clone());
        let snapshot = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let key = (item.thread_id.clone(), item.bot_id.clone());
            let session = sessions.entry(key).or_insert_with(|| {
                BotSession::new(
                    item.thread_id.clone(),
                    item.project_id.clone(),
                    item.bot_id.clone(),
                )
            });
            if session.state == BotSessionState::Retired {
                return Err(CoreError::Invalid(format!(
                    "bot session ({}, {}) is retired and cannot accept new tasks",
                    session.thread_id, session.bot_id
                )));
            }
            session.queue.push_back(item);
            if session.state == BotSessionState::Dormant {
                session.state = BotSessionState::Queued;
            }
            session.snapshot()
        };
        if let (Some(store), Some(persisted)) = (&self.store, item_for_store.as_ref()) {
            store.enqueue_crew_bot_queue_item(persisted)?;
        }
        Ok(snapshot)
    }

    /// Spawns a bounded helper from a parent task at `parent_depth`, enforcing `StrictDepthOne`.
    pub fn enqueue_helper(
        &self,
        parent_depth: u8,
        mut helper_item: BotQueueItem,
    ) -> Result<BotDrainSnapshot> {
        let child_depth = validate_helper_spawn_depth(parent_depth)?;
        helper_item.depth = child_depth;
        self.enqueue(helper_item)
    }

    /// Spawns a bounded sub-worker (`depth = 1`) from a parent Crew Bot (`TaskLead`), enforcing
    /// `StrictDepthOne` and inheriting the parent Crew Bot's `(provider, model, effort)` unless
    /// explicitly overridden.
    pub fn enqueue_helper_from_parent(
        &self,
        parent_bot: &CrewBotConfig,
        parent_depth: u8,
        mut helper_item: BotQueueItem,
        override_cfg: Option<HelperModelOverride>,
    ) -> Result<BotDrainSnapshot> {
        let child_depth = validate_helper_spawn_depth(parent_depth)?;
        let ov = override_cfg.unwrap_or_default();
        helper_item.depth = child_depth;
        helper_item.provider = Some(ov.provider.unwrap_or_else(|| parent_bot.provider.clone()));
        helper_item.model = Some(ov.model.unwrap_or_else(|| parent_bot.model.clone()));
        helper_item.effort = Some(ov.effort.unwrap_or(parent_bot.effort));
        self.enqueue(helper_item)
    }

    /// Returns a clone of the queued items for `(thread_id, bot_id)` (useful for inspection/tests).
    pub fn queued_items(&self, thread_id: &str, bot_id: &str) -> Vec<BotQueueItem> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        sessions
            .get(&(thread_id.to_owned(), bot_id.to_owned()))
            .map(|s| s.queue.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Attempts `Queued -> Acquiring` if active project slots `< max_parallel_bots`.
    pub fn try_acquire(
        &self,
        thread_id: &str,
        bot_id: &str,
        max_parallel_bots: u32,
    ) -> Result<BotDrainSnapshot> {
        if max_parallel_bots == 0 {
            return Err(CoreError::Invalid(
                "max_parallel_bots must be at least 1".into(),
            ));
        }
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let key = (thread_id.to_owned(), bot_id.to_owned());
        let project_id = {
            let session = sessions.get(&key).ok_or_else(|| {
                CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
            })?;
            if session.state != BotSessionState::Queued {
                return Err(CoreError::Invalid(format!(
                    "cannot acquire slot from state {:?}",
                    session.state
                )));
            }
            if session.queue.is_empty() {
                return Err(CoreError::Invalid("FIFO queue is empty".into()));
            }
            session.project_id.clone()
        };

        let active_slots = sessions
            .values()
            .filter(|s| s.project_id == project_id && s.holds_slot())
            .count() as u32;
        if active_slots >= max_parallel_bots {
            return Err(CoreError::Invalid(format!(
                "project '{project_id}' is at max_parallel_bots capacity ({active_slots}/{max_parallel_bots})"
            )));
        }

        let session = sessions.get_mut(&key).expect("checked above");
        let next_item = session.queue.pop_front().expect("checked non-empty");
        session.active_item = Some(next_item);
        session.active_task_state = Some(DelegatedTaskState::Open);
        session.state = BotSessionState::Acquiring;
        Ok(session.snapshot())
    }

    /// Returns true when `owned_paths` grants unrestricted repo-wide write access (empty list,
    /// `"**"`, `"."`, `"./"`, or any glob normalizing to `"."`).
    pub(super) fn is_unscoped_write_lease(owned_paths: &[String]) -> bool {
        owned_paths.is_empty()
            || owned_paths.iter().any(|p| {
                let trimmed = p.trim();
                matches!(trimmed, "" | "**" | "." | "./") || normalize_lease_path(trimmed) == "."
            })
    }

    /// Conservative preview for assigning a temporary slot. Admission still goes
    /// through try_acquire and check_write_lease, which remain authoritative.
    pub(super) fn parallel_occupancy(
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
    fn check_write_lease<'a>(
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

    fn goal_wait(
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

    /// Transitions `Acquiring -> Executing` (and task `Open -> Running`), enforcing `SingleWriteLease`.
    /// On lease conflict, rolls back `Acquiring -> Queued` (re-queuing the item at the front of
    /// the FIFO queue and releasing the acquiring slot) so the session is never stranded.
    pub fn grant_execution(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let (snapshot, granted_task_id) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let key = (thread_id.to_owned(), bot_id.to_owned());
            let candidate = {
                let session = sessions.get(&key).ok_or_else(|| {
                    CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
                })?;
                if session.state != BotSessionState::Acquiring {
                    return Err(CoreError::Invalid(format!(
                        "cannot grant execution from state {:?}",
                        session.state
                    )));
                }
                session.active_item.clone().ok_or_else(|| {
                    CoreError::Invalid("acquiring session has no active item".into())
                })?
            };

            if let Err(conflict) = Self::check_write_lease(&sessions, &key, &candidate) {
                let err = conflict.error();
                if let Some(session) = sessions.get_mut(&key) {
                    if let Some(item) = session.active_item.take() {
                        session.queue.push_front(item);
                    }
                    session.active_task_state = None;
                    session.state = BotSessionState::Queued;
                }
                return Err(err);
            }

            let session = sessions.get_mut(&key).expect("checked above");
            let task_from = session
                .active_task_state
                .unwrap_or(DelegatedTaskState::Open);
            validate_task_transition(task_from, DelegatedTaskState::Running)?;
            session.active_task_state = Some(DelegatedTaskState::Running);
            session.state = BotSessionState::Executing;
            (session.snapshot(), candidate.task_id)
        };
        if let Some(store) = &self.store {
            let _ = store.remove_crew_bot_queue_item(&granted_task_id);
        }
        Ok(snapshot)
    }

    /// Transitions `Executing -> Compacting`.
    pub fn begin_compacting(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Executing {
            return Err(CoreError::Invalid(format!(
                "cannot compact from state {:?}",
                session.state
            )));
        }
        session.state = BotSessionState::Compacting;
        Ok(session.snapshot())
    }

    /// Transitions `Compacting -> Executing`.
    pub fn finish_compacting(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Compacting {
            return Err(CoreError::Invalid(format!(
                "cannot finish compacting from state {:?}",
                session.state
            )));
        }
        session.state = BotSessionState::Executing;
        Ok(session.snapshot())
    }

    /// Transitions `Executing | Compacting | Acquiring -> Paused` (and task `Running | WaitingApproval -> Stopped`).
    pub fn pause(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if !matches!(
            session.state,
            BotSessionState::Executing | BotSessionState::Compacting | BotSessionState::Acquiring
        ) {
            return Err(CoreError::Invalid(format!(
                "cannot pause from state {:?}",
                session.state
            )));
        }
        if let Some(task_state) = session.active_task_state {
            if task_state == DelegatedTaskState::Open {
                session.active_task_state = Some(DelegatedTaskState::Stopped);
            } else {
                validate_task_transition(task_state, DelegatedTaskState::Stopped)?;
                session.active_task_state = Some(DelegatedTaskState::Stopped);
            }
        }
        session.state = BotSessionState::Paused;
        Ok(session.snapshot())
    }

    /// Re-enqueues a `Paused` session's stopped `active_item` onto the front of its FIFO queue
    /// (`Paused -> Queued`, validating `Stopped -> Running`) so `drain_project_queues` acquires a
    /// slot, checks write leases, and launches a real engine run without wedging in `Executing`.
    pub fn requeue_paused(
        &self,
        thread_id: &str,
        bot_id: &str,
        resume_prompt: Option<String>,
    ) -> Result<BotDrainSnapshot> {
        self.allow_goal_task(thread_id, None)?;
        let (snapshot, item_for_store) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let key = (thread_id.to_owned(), bot_id.to_owned());
            let session = sessions.get_mut(&key).ok_or_else(|| {
                CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
            })?;
            if session.state != BotSessionState::Paused {
                return Err(CoreError::Invalid(format!(
                    "cannot requeue paused session from state {:?}",
                    session.state
                )));
            }
            if let Some(task_state) = session.active_task_state {
                validate_task_transition(task_state, DelegatedTaskState::Running)?;
            }
            let mut item = session
                .active_item
                .take()
                .ok_or_else(|| CoreError::Invalid("paused session has no active item".into()))?;
            if let Some(prompt) = resume_prompt {
                item.prompt = prompt;
            }
            let for_store = self.store.as_ref().map(|_| item.clone());
            session.queue.push_front(item);
            session.active_task_state = None;
            session.state = BotSessionState::Queued;
            (session.snapshot(), for_store)
        };
        if let (Some(store), Some(item)) = (&self.store, item_for_store.as_ref()) {
            store.enqueue_crew_bot_queue_item(item)?;
        }
        Ok(snapshot)
    }

    /// Stops one bot session cleanly:
    /// - `Executing | Compacting | Acquiring`: transitions to `Paused` (`Stopped`) preserving
    ///   `active_item` so deterministic `"continue"` can resume it, while releasing the slot.
    /// - `Queued`: drops queued items and returns to `Dormant`.
    /// - `Paused | Dormant | Retired`: returns current snapshot without error.
    pub fn stop_bot(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let (snapshot, clear_bot_queue) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let session = sessions
                .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
                .ok_or_else(|| {
                    CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
                })?;
            match session.state {
                BotSessionState::Executing
                | BotSessionState::Compacting
                | BotSessionState::Acquiring => {
                    if let Some(task_state) = session.active_task_state {
                        if task_state != DelegatedTaskState::Open {
                            let _ =
                                validate_task_transition(task_state, DelegatedTaskState::Stopped);
                        }
                        session.active_task_state = Some(DelegatedTaskState::Stopped);
                    }
                    session.state = BotSessionState::Paused;
                    (session.snapshot(), false)
                }
                BotSessionState::Queued => {
                    session.active_item = None;
                    session.active_task_state = Some(DelegatedTaskState::Stopped);
                    session.queue.clear();
                    session.state = BotSessionState::Dormant;
                    (session.snapshot(), true)
                }
                BotSessionState::Paused | BotSessionState::Dormant | BotSessionState::Retired => {
                    (session.snapshot(), false)
                }
            }
        };
        if clear_bot_queue && let Some(store) = &self.store {
            let _ = store.clear_crew_bot_queue_for_bot(thread_id, bot_id);
        }
        Ok(snapshot)
    }

    /// Transitions `Paused -> Executing` (and task `Stopped -> Running`), enforcing
    /// `max_parallel_bots` slot gating and `SingleWriteLease`.
    pub fn resume(
        &self,
        thread_id: &str,
        bot_id: &str,
        max_parallel_bots: u32,
    ) -> Result<BotDrainSnapshot> {
        if max_parallel_bots == 0 {
            return Err(CoreError::Invalid(
                "max_parallel_bots must be at least 1".into(),
            ));
        }
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let key = (thread_id.to_owned(), bot_id.to_owned());
        let (project_id, candidate) = {
            let session = sessions.get(&key).ok_or_else(|| {
                CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
            })?;
            if session.state != BotSessionState::Paused {
                return Err(CoreError::Invalid(format!(
                    "cannot resume from state {:?}",
                    session.state
                )));
            }
            (session.project_id.clone(), session.active_item.clone())
        };

        let active_slots = sessions
            .values()
            .filter(|s| s.project_id == project_id && s.holds_slot())
            .count() as u32;
        if active_slots >= max_parallel_bots {
            return Err(CoreError::Invalid(format!(
                "project '{project_id}' is at max_parallel_bots capacity ({active_slots}/{max_parallel_bots}); cannot resume"
            )));
        }

        if let Some(item) = candidate.as_ref() {
            Self::check_write_lease(&sessions, &key, item).map_err(LeaseConflict::error)?;
        }

        let session = sessions.get_mut(&key).expect("checked above");
        if let Some(task_state) = session.active_task_state {
            validate_task_transition(task_state, DelegatedTaskState::Running)?;
            session.active_task_state = Some(DelegatedTaskState::Running);
        }
        session.state = BotSessionState::Executing;
        Ok(session.snapshot())
    }

    /// Stops all non-retired sessions for `thread_id`, clearing active items/queues and releasing
    /// write leases back to `Dormant`.
    pub fn stop_thread(&self, thread_id: &str) {
        {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            for session in sessions.values_mut().filter(|s| s.thread_id == thread_id) {
                if session.state != BotSessionState::Retired {
                    session.active_item = None;
                    session.active_task_state = None;
                    session.last_failed_item = None;
                    session.queue.clear();
                    session.state = BotSessionState::Dormant;
                }
            }
        }
        if let Some(store) = &self.store {
            let _ = store.clear_crew_bot_queue_for_thread(thread_id);
        }
    }

    /// Transitions active task `Running -> WaitingApproval`.
    pub fn mark_waiting_approval(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        let current = session
            .active_task_state
            .ok_or_else(|| CoreError::Invalid("no active task".into()))?;
        validate_task_transition(current, DelegatedTaskState::WaitingApproval)?;
        session.active_task_state = Some(DelegatedTaskState::WaitingApproval);
        Ok(session.snapshot())
    }

    /// Transitions active task `WaitingApproval -> Running`.
    pub fn approve_waiting_task(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        let current = session
            .active_task_state
            .ok_or_else(|| CoreError::Invalid("no active task".into()))?;
        validate_task_transition(current, DelegatedTaskState::Running)?;
        session.active_task_state = Some(DelegatedTaskState::Running);
        Ok(session.snapshot())
    }

    /// Completes the active turn (`Running -> Completed`) and drains the FIFO queue:
    /// `Executing -> Queued` if more items remain, else `Executing -> Dormant`.
    pub fn complete_turn(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Executing {
            return Err(CoreError::Invalid(format!(
                "cannot complete turn from state {:?}",
                session.state
            )));
        }
        if let Some(task_state) = session.active_task_state {
            validate_task_transition(task_state, DelegatedTaskState::Completed)?;
        }
        session.active_item = None;
        session.active_task_state = None;
        session.last_failed_item = None;
        session.state = if session.queue.is_empty() {
            BotSessionState::Dormant
        } else {
            BotSessionState::Queued
        };
        Ok(session.snapshot())
    }

    /// Marks the active task `Failed` and drains (`Queued` if queue non-empty, else `Dormant`),
    /// preserving the failed item so Region C `Failed -> Running` retry/escalation/reassign works.
    pub fn fail_turn(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Executing {
            return Err(CoreError::Invalid(format!(
                "cannot fail turn from state {:?}",
                session.state
            )));
        }
        if let Some(task_state) = session.active_task_state {
            validate_task_transition(task_state, DelegatedTaskState::Failed)?;
        }
        session.last_failed_item = session.active_item.take();
        session.active_task_state = Some(DelegatedTaskState::Failed);
        session.state = if session.queue.is_empty() {
            BotSessionState::Dormant
        } else {
            BotSessionState::Queued
        };
        Ok(session.snapshot())
    }

    pub(super) fn failed_task_id(&self, thread_id: &str, bot_id: &str) -> Option<String> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions.get(&(thread_id.to_owned(), bot_id.to_owned()))?;
        session
            .last_failed_item
            .as_ref()
            .map(|item| item.task_id.clone())
    }

    /// Implements Region C `Failed -> Running : CoS.RetryOrEscalateModel / Reassign`:
    /// re-enqueues the most recently failed task onto either the same bot (with optional
    /// provider/model/effort escalation) or a reassigned `target_bot_id`.
    pub fn retry_failed_task(
        &self,
        thread_id: &str,
        failed_bot_id: &str,
        target_bot_id: Option<&str>,
        override_cfg: Option<HelperModelOverride>,
    ) -> Result<(String, BotDrainSnapshot)> {
        self.allow_goal_task(thread_id, None)?;
        let (task_id, snapshot, item_for_store) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let source_key = (thread_id.to_owned(), failed_bot_id.to_owned());
            let mut item = {
                let source = sessions.get_mut(&source_key).ok_or_else(|| {
                    CoreError::NotFound(format!("bot session ({thread_id}, {failed_bot_id})"))
                })?;
                if source.active_task_state != Some(DelegatedTaskState::Failed) {
                    return Err(CoreError::Invalid(format!(
                        "bot session ({thread_id}, {failed_bot_id}) has no failed task to retry (state={:?})",
                        source.active_task_state
                    )));
                }
                validate_task_transition(DelegatedTaskState::Failed, DelegatedTaskState::Running)?;
                let item = source.last_failed_item.take().ok_or_else(|| {
                    CoreError::Invalid("failed session has no recorded task item".into())
                })?;
                source.active_task_state = None;
                item
            };

            if let Some(ov) = override_cfg {
                if let Some(provider) = ov.provider {
                    item.provider = Some(provider);
                }
                if let Some(model) = ov.model {
                    item.model = Some(model);
                }
                if let Some(effort) = ov.effort {
                    item.effort = Some(effort);
                }
            }

            let dest_bot_id = target_bot_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(failed_bot_id)
                .to_owned();
            item.bot_id = dest_bot_id.clone();
            let task_id = item.task_id.clone();
            let dest_key = (thread_id.to_owned(), dest_bot_id.clone());
            let project_id = item.project_id.clone();
            let dest = sessions
                .entry(dest_key)
                .or_insert_with(|| BotSession::new(thread_id.to_owned(), project_id, dest_bot_id));
            if dest.state == BotSessionState::Retired {
                return Err(CoreError::Invalid(format!(
                    "bot session ({}, {}) is retired and cannot accept retried tasks",
                    dest.thread_id, dest.bot_id
                )));
            }
            let for_store = self.store.as_ref().map(|_| item.clone());
            dest.queue.push_front(item);
            if dest.state == BotSessionState::Dormant {
                dest.state = BotSessionState::Queued;
            }
            (task_id, dest.snapshot(), for_store)
        };
        if let (Some(store), Some(item)) = (&self.store, item_for_store.as_ref()) {
            store.enqueue_crew_bot_queue_item(item)?;
        }
        Ok((task_id, snapshot))
    }

    /// Transitions `Dormant -> Retired` when a thread is archived or deleted.
    pub fn retire_session(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Dormant {
            return Err(CoreError::Invalid(format!(
                "cannot retire session from state {:?}; must be Dormant",
                session.state
            )));
        }
        session.state = BotSessionState::Retired;
        Ok(session.snapshot())
    }

    pub fn snapshot(&self, thread_id: &str, bot_id: &str) -> Option<BotDrainSnapshot> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        sessions
            .get(&(thread_id.to_owned(), bot_id.to_owned()))
            .map(BotSession::snapshot)
    }

    pub fn thread_snapshots(&self, thread_id: &str) -> Vec<BotDrainSnapshot> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let mut out: Vec<BotDrainSnapshot> = sessions
            .values()
            .filter(|s| s.thread_id == thread_id)
            .map(BotSession::snapshot)
            .collect();
        out.sort_by(|a, b| a.bot_id.cmp(&b.bot_id));
        out
    }

    /// Returns `(thread_id, bot_id)` keys for queued non-empty sessions in `project_id`,
    /// deterministically sorted by `(earliest_enqueued_at, thread_id, bot_id)`.
    pub fn queued_sessions_for_project(&self, project_id: &str) -> Vec<(String, String)> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let mut entries: Vec<(String, String, String)> = sessions
            .values()
            .filter(|s| {
                s.project_id == project_id
                    && s.state == BotSessionState::Queued
                    && !s.queue.is_empty()
            })
            .map(|s| {
                let earliest = s
                    .queue
                    .iter()
                    .map(|item| item.enqueued_at.as_str())
                    .min()
                    .unwrap_or("")
                    .to_owned();
                (earliest, s.thread_id.clone(), s.bot_id.clone())
            })
            .collect();
        entries.sort();
        entries
            .into_iter()
            .map(|(_, thread_id, bot_id)| (thread_id, bot_id))
            .collect()
    }

    /// Returns distinct project IDs that currently have queued non-empty bot sessions.
    pub fn queued_projects(&self) -> Vec<String> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        sessions
            .values()
            .filter(|s| s.state == BotSessionState::Queued && !s.queue.is_empty())
            .map(|s| s.project_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Returns all currently queued `BotQueueItem`s across sessions (used to rehydrate channel state on startup).
    pub fn all_queued_items(&self) -> Vec<BotQueueItem> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let mut items: Vec<BotQueueItem> = sessions
            .values()
            .flat_map(|s| s.queue.iter().cloned())
            .collect();
        items.sort_by(|a, b| {
            (&a.enqueued_at, &a.thread_id, &a.bot_id, &a.task_id).cmp(&(
                &b.enqueued_at,
                &b.thread_id,
                &b.bot_id,
                &b.task_id,
            ))
        });
        items
    }

    /// Clones the currently active queue item for `(thread_id, bot_id)`, if any.
    pub fn peek_active_item(&self, thread_id: &str, bot_id: &str) -> Option<BotQueueItem> {
        let sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        sessions
            .get(&(thread_id.to_owned(), bot_id.to_owned()))
            .and_then(|s| s.active_item.clone())
    }

    /// Updates `active_item.worktree_path` while the session is in `Acquiring` state.
    pub fn set_active_worktree(
        &self,
        thread_id: &str,
        bot_id: &str,
        worktree_path: Option<String>,
    ) -> Result<()> {
        let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
        let session = sessions
            .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
            .ok_or_else(|| CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})")))?;
        if session.state != BotSessionState::Acquiring {
            return Err(CoreError::Invalid(format!(
                "cannot set active worktree from state {:?}; expected Acquiring",
                session.state
            )));
        }
        let item = session
            .active_item
            .as_mut()
            .ok_or_else(|| CoreError::Invalid("acquiring session has no active item".into()))?;
        item.worktree_path = worktree_path;
        Ok(())
    }

    /// Aborts a session in `Acquiring` state, clearing `active_item`, marking the active task
    /// `Failed`, and transitioning to `Queued` (if items remain) or `Dormant`.
    pub fn abort_acquiring(&self, thread_id: &str, bot_id: &str) -> Result<BotDrainSnapshot> {
        let (snapshot, aborted_task_id) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let session = sessions
                .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
                .ok_or_else(|| {
                    CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
                })?;
            if session.state != BotSessionState::Acquiring {
                return Err(CoreError::Invalid(format!(
                    "cannot abort acquiring from state {:?}",
                    session.state
                )));
            }
            let aborted = session.active_item.take();
            let task_id = aborted.as_ref().map(|i| i.task_id.clone());
            session.last_failed_item = aborted;
            session.active_task_state = Some(DelegatedTaskState::Failed);
            session.state = if session.queue.is_empty() {
                BotSessionState::Dormant
            } else {
                BotSessionState::Queued
            };
            (session.snapshot(), task_id)
        };
        if let (Some(store), Some(task_id)) = (&self.store, aborted_task_id.as_deref()) {
            let _ = store.remove_crew_bot_queue_item(task_id);
        }
        Ok(snapshot)
    }

    /// Settles an interrupted turn from `Acquiring`, `Executing`, `Compacting`, or `Paused`,
    /// clearing `active_item`, marking the task `Failed` or `Stopped`, and transitioning to
    /// `Queued` (if items remain) or `Dormant`.
    pub fn settle_interrupted_turn(
        &self,
        thread_id: &str,
        bot_id: &str,
        failed: bool,
    ) -> Result<BotDrainSnapshot> {
        let (snapshot, settled_task_id) = {
            let mut sessions = self.sessions.lock().expect("bot_drain mutex poisoned");
            let session = sessions
                .get_mut(&(thread_id.to_owned(), bot_id.to_owned()))
                .ok_or_else(|| {
                    CoreError::NotFound(format!("bot session ({thread_id}, {bot_id})"))
                })?;
            if !matches!(
                session.state,
                BotSessionState::Acquiring
                    | BotSessionState::Executing
                    | BotSessionState::Compacting
                    | BotSessionState::Paused
            ) {
                return Err(CoreError::Invalid(format!(
                    "cannot settle interrupted turn from state {:?}",
                    session.state
                )));
            }
            let removed = session.active_item.take();
            let task_id = removed.as_ref().map(|i| i.task_id.clone());
            if failed {
                session.last_failed_item = removed;
            }
            session.active_task_state = Some(if failed {
                DelegatedTaskState::Failed
            } else {
                DelegatedTaskState::Stopped
            });
            session.state = if session.queue.is_empty() {
                BotSessionState::Dormant
            } else {
                BotSessionState::Queued
            };
            (session.snapshot(), task_id)
        };
        if let (Some(store), Some(task_id)) = (&self.store, settled_task_id.as_deref()) {
            let _ = store.remove_crew_bot_queue_item(task_id);
        }
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(
        task_id: &str,
        thread_id: &str,
        project_id: &str,
        bot_id: &str,
        is_writer: bool,
        owned_paths: Vec<&str>,
        worktree_path: Option<&str>,
    ) -> BotQueueItem {
        BotQueueItem {
            task_id: task_id.to_owned(),
            thread_id: thread_id.to_owned(),
            project_id: project_id.to_owned(),
            bot_id: bot_id.to_owned(),
            prompt: format!("do {task_id}"),
            cursor: 1,
            owned_paths: owned_paths.into_iter().map(str::to_owned).collect(),
            worktree_path: worktree_path.map(str::to_owned),
            is_writer,
            depth: 0,
            origin: orbyn_contracts::DelegationOrigin::Human,
            batch_run_id: None,
            provider: None,
            model: None,
            effort: None,
            enqueued_at: "2026-12-08T00:00:00Z".to_owned(),
        }
    }

    #[test]
    fn fifo_queue_and_region_d_lifecycle_including_compacting_paused_retired() {
        let sched = BotDrainScheduler::new();
        let s = sched.register_dormant("th-1", "proj-1", "builder");
        assert_eq!(s.state, BotSessionState::Dormant);

        sched
            .enqueue(item(
                "t-1",
                "th-1",
                "proj-1",
                "builder",
                true,
                vec!["src/a.rs"],
                Some("/wt/b1"),
            ))
            .unwrap();
        let s = sched
            .enqueue(item(
                "t-2",
                "th-1",
                "proj-1",
                "builder",
                true,
                vec!["src/b.rs"],
                Some("/wt/b1"),
            ))
            .unwrap();
        assert_eq!(s.state, BotSessionState::Queued);
        assert_eq!(s.queued_task_ids, vec!["t-1", "t-2"]);

        let s = sched.try_acquire("th-1", "builder", 2).unwrap();
        assert_eq!(s.state, BotSessionState::Acquiring);
        assert_eq!(s.active_task_id.as_deref(), Some("t-1"));
        assert_eq!(s.active_task_state, Some(DelegatedTaskState::Open));

        let s = sched.grant_execution("th-1", "builder").unwrap();
        assert_eq!(s.state, BotSessionState::Executing);
        assert_eq!(s.active_task_state, Some(DelegatedTaskState::Running));

        // Compacting round-trip
        let s = sched.begin_compacting("th-1", "builder").unwrap();
        assert_eq!(s.state, BotSessionState::Compacting);
        let s = sched.finish_compacting("th-1", "builder").unwrap();
        assert_eq!(s.state, BotSessionState::Executing);

        // WaitingApproval -> Running
        let s = sched.mark_waiting_approval("th-1", "builder").unwrap();
        assert_eq!(
            s.active_task_state,
            Some(DelegatedTaskState::WaitingApproval)
        );
        let s = sched.approve_waiting_task("th-1", "builder").unwrap();
        assert_eq!(s.active_task_state, Some(DelegatedTaskState::Running));

        // Pause -> Resume
        let s = sched.pause("th-1", "builder").unwrap();
        assert_eq!(s.state, BotSessionState::Paused);
        assert_eq!(s.active_task_state, Some(DelegatedTaskState::Stopped));
        let s = sched.resume("th-1", "builder", 2).unwrap();
        assert_eq!(s.state, BotSessionState::Executing);
        assert_eq!(s.active_task_state, Some(DelegatedTaskState::Running));

        // Complete t-1 -> queue still has t-2 -> Queued
        let s = sched.complete_turn("th-1", "builder").unwrap();
        assert_eq!(s.state, BotSessionState::Queued);
        assert_eq!(s.queued_task_ids, vec!["t-2"]);

        // Acquire + Execute + Complete t-2 -> queue empty -> Dormant
        sched.try_acquire("th-1", "builder", 2).unwrap();
        sched.grant_execution("th-1", "builder").unwrap();
        let s = sched.complete_turn("th-1", "builder").unwrap();
        assert_eq!(s.state, BotSessionState::Dormant);

        // Dormant -> Retired
        let s = sched.retire_session("th-1", "builder").unwrap();
        assert_eq!(s.state, BotSessionState::Retired);
        assert!(
            sched
                .enqueue(item("t-3", "th-1", "proj-1", "builder", true, vec![], None))
                .is_err()
        );
    }

    #[test]
    fn goal_waits_track_the_actual_fifo_slot_and_approval_without_leaking_identifiers() {
        let sched = BotDrainScheduler::new();
        sched
            .enqueue(item(
                "active",
                "private",
                "project",
                "private-bot",
                true,
                vec!["hidden/**"],
                Some("/private"),
            ))
            .unwrap();
        sched.try_acquire("private", "private-bot", 1).unwrap();
        sched.grant_execution("private", "private-bot").unwrap();
        for (task, bot, files, path) in [
            ("blocked", "builder", "hidden/a", "/elsewhere"),
            ("later", "builder", "unrelated", "/elsewhere"),
            ("same", "other", "unrelated", "/private"),
            ("exclusive", "all", "**", "/elsewhere"),
            ("independent", "free", "unrelated", "/public"),
        ] {
            sched
                .enqueue(item(
                    task,
                    "screen",
                    "project",
                    bot,
                    true,
                    vec![files],
                    Some(path),
                ))
                .unwrap();
        }
        let reason = |bot: &str, task: &str, limit: u32| {
            let sessions = sched.sessions.lock().unwrap();
            BotDrainScheduler::goal_wait(
                &sessions,
                &("screen".into(), bot.into()),
                task,
                Some(limit),
            )
        };
        assert_eq!(
            reason("builder", "blocked", 1),
            Some("Waiting for a project worker slot.")
        );
        assert_eq!(
            reason("builder", "blocked", 2),
            Some("Another worker is writing to overlapping files.")
        );
        assert_eq!(
            reason("builder", "later", 2),
            Some("Waiting for earlier tasks on this worker.")
        );
        assert_eq!(
            reason("other", "same", 2),
            Some("Another worker is writing in this worktree.")
        );
        assert_eq!(
            reason("all", "exclusive", 2),
            Some("Waiting for exclusive project write access.")
        );
        assert_eq!(reason("free", "independent", 2), None);
        assert_eq!(reason("builder", "missing", 1), None);
        sched.complete_turn("private", "private-bot").unwrap();
        assert_eq!(reason("builder", "blocked", 1), None);
        sched.try_acquire("screen", "builder", 1).unwrap();
        sched.grant_execution("screen", "builder").unwrap();
        assert_eq!(
            reason("builder", "later", 1),
            Some("Waiting for this worker to finish its current task.")
        );
        sched.mark_waiting_approval("screen", "builder").unwrap();
        assert_eq!(
            reason("builder", "blocked", 1),
            Some("Waiting for approval.")
        );
        sched.approve_waiting_task("screen", "builder").unwrap();
        assert_eq!(reason("builder", "blocked", 1), None);
        sched.pause("screen", "builder").unwrap();
        assert_eq!(
            reason("builder", "later", 1),
            Some("This worker is paused.")
        );
    }

    #[test]
    fn max_parallel_bots_gates_slot_acquisition() {
        let sched = BotDrainScheduler::new();
        sched
            .enqueue(item(
                "t-1",
                "th-1",
                "proj-1",
                "b1",
                true,
                vec!["src/a.rs"],
                Some("/wt/1"),
            ))
            .unwrap();
        sched
            .enqueue(item(
                "t-2",
                "th-1",
                "proj-1",
                "b2",
                true,
                vec!["src/b.rs"],
                Some("/wt/2"),
            ))
            .unwrap();

        sched.try_acquire("th-1", "b1", 1).unwrap();
        sched.grant_execution("th-1", "b1").unwrap();

        // Project at capacity (1/1) -> refused
        let err = sched.try_acquire("th-1", "b2", 1).unwrap_err();
        assert!(err.to_string().contains("max_parallel_bots"));
    }

    #[test]
    fn single_write_lease_blocks_overlapping_paths_and_shared_worktree_but_allows_readers() {
        let sched = BotDrainScheduler::new();
        sched
            .enqueue(item(
                "t-1",
                "th-1",
                "proj-1",
                "builder-a",
                true,
                vec!["crates/orbyn-core/src/crew"],
                Some("/wt/builder-a"),
            ))
            .unwrap();
        sched.try_acquire("th-1", "builder-a", 4).unwrap();
        sched.grant_execution("th-1", "builder-a").unwrap();

        // Overlapping subpath writer -> rejected
        sched
            .enqueue(item(
                "t-2",
                "th-1",
                "proj-1",
                "builder-b",
                true,
                vec!["crates/orbyn-core/src/crew/profile.rs"],
                Some("/wt/builder-b"),
            ))
            .unwrap();
        sched.try_acquire("th-1", "builder-b", 4).unwrap();
        let err = sched.grant_execution("th-1", "builder-b").unwrap_err();
        assert!(err.to_string().contains("SingleWriteLease"));

        // Shared worktree writer -> rejected
        sched
            .enqueue(item(
                "t-3",
                "th-1",
                "proj-1",
                "builder-c",
                true,
                vec!["web/src/app.tsx"],
                Some("/wt/builder-a"),
            ))
            .unwrap();
        sched.try_acquire("th-1", "builder-c", 4).unwrap();
        let err = sched.grant_execution("th-1", "builder-c").unwrap_err();
        assert!(err.to_string().contains("SingleWriteLease"));

        // Read-only reviewer bot -> allowed concurrently even on overlapping path!
        sched
            .enqueue(item(
                "t-4",
                "th-1",
                "proj-1",
                "reviewer",
                false,
                vec!["crates/orbyn-core/src/crew/profile.rs"],
                None,
            ))
            .unwrap();
        sched.try_acquire("th-1", "reviewer", 4).unwrap();
        let snap = sched.grant_execution("th-1", "reviewer").unwrap();
        assert_eq!(snap.state, BotSessionState::Executing);
    }

    #[test]
    fn strict_depth_one_allows_task_lead_to_spawn_helper_and_blocks_recursion() {
        let sched = BotDrainScheduler::new();
        // TaskLead (depth 0) spawns helper -> allowed at depth 1
        let helper = item("t-sub", "th-1", "proj-1", "helper-1", false, vec![], None);
        let snap = sched.enqueue_helper(0, helper).unwrap();
        assert_eq!(snap.state, BotSessionState::Queued);

        // Sub-worker (depth 1) attempts to spawn another helper -> rejected!
        let nested = item(
            "t-sub-sub",
            "th-1",
            "proj-1",
            "helper-2",
            false,
            vec![],
            None,
        );
        let err = sched.enqueue_helper(1, nested).unwrap_err();
        assert!(err.to_string().contains("StrictDepthOne"));

        // Direct enqueue with depth 2 -> rejected!
        let mut bad = item("t-bad", "th-1", "proj-1", "helper-3", false, vec![], None);
        bad.depth = 2;
        assert!(sched.enqueue(bad).is_err());
    }

    #[test]
    fn sub_worker_inherits_parent_crew_bot_provider_model_effort_and_honors_override() {
        use orbyn_contracts::{BotFaceShape, CrewBotRole};

        let sched = BotDrainScheduler::new();
        let parent_builder = CrewBotConfig {
            id: "builder".to_owned(),
            name: "Builder".to_owned(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_color: "#4F8EF7".to_owned(),
            provider: "codex".to_owned(),
            model: "gpt-5.3-codex".to_owned(),
            effort: BotEffort::High,
            worktree_isolated: true,
            enabled: true,
            skill_profile: None,
        };

        // 1. Default inheritance from parent Crew Bot (not Chief of Staff).
        let helper = item("t-h1", "th-1", "proj-1", "helper-a", false, vec![], None);
        sched
            .enqueue_helper_from_parent(&parent_builder, 0, helper, None)
            .unwrap();
        let queued = sched.queued_items("th-1", "helper-a");
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].depth, 1);
        assert_eq!(queued[0].provider.as_deref(), Some("codex"));
        assert_eq!(queued[0].model.as_deref(), Some("gpt-5.3-codex"));
        assert_eq!(queued[0].effort, Some(BotEffort::High));

        // 2. Explicit override replaces only specified fields, inheriting the rest from parent.
        let helper2 = item("t-h2", "th-1", "proj-1", "helper-b", false, vec![], None);
        sched
            .enqueue_helper_from_parent(
                &parent_builder,
                0,
                helper2,
                Some(HelperModelOverride {
                    provider: None,
                    model: Some("gpt-5.3-codex-mini".to_owned()),
                    effort: Some(BotEffort::Low),
                }),
            )
            .unwrap();
        let queued2 = sched.queued_items("th-1", "helper-b");
        assert_eq!(queued2.len(), 1);
        assert_eq!(queued2[0].depth, 1);
        assert_eq!(queued2[0].provider.as_deref(), Some("codex"));
        assert_eq!(queued2[0].model.as_deref(), Some("gpt-5.3-codex-mini"));
        assert_eq!(queued2[0].effort, Some(BotEffort::Low));

        // 3. Sub-worker at depth 1 still cannot recurse further.
        let helper3 = item("t-h3", "th-1", "proj-1", "helper-c", false, vec![], None);
        let err = sched
            .enqueue_helper_from_parent(&parent_builder, 1, helper3, None)
            .unwrap_err();
        assert!(err.to_string().contains("StrictDepthOne"));
    }

    #[test]
    fn path_normalization_globs_unscoped_paused_leases_rollback_and_resume_cap() {
        // 1. Path normalization edge cases & globs & repo-root
        assert!(paths_overlap("src//a.rs", "src/./sub/../a.rs"));
        assert!(paths_overlap(r"C:\wt\proj", "c:/wt/proj/src"));
        assert!(paths_overlap("crates/crew/**", "crates/crew/profile.rs"));
        assert!(paths_overlap("", "crates/crew/profile.rs"));
        assert!(paths_overlap("./", "crates/crew/profile.rs"));

        let sched = BotDrainScheduler::new();

        // 2. Unscoped writer holds a project-wide write lease
        sched
            .enqueue(item("t-u1", "th-1", "proj-u", "b1", true, vec![], None))
            .unwrap();
        sched.try_acquire("th-1", "b1", 4).unwrap();
        sched.grant_execution("th-1", "b1").unwrap();

        sched
            .enqueue(item("t-u2", "th-1", "proj-u", "b2", true, vec![], None))
            .unwrap();
        sched.try_acquire("th-1", "b2", 4).unwrap();
        let err = sched.grant_execution("th-1", "b2").unwrap_err();
        assert!(err.to_string().contains("SingleWriteLease"));

        // 3. Acquiring rollback: b2 must be rolled back to Queued with t-u2 back at front!
        let snap_b2 = sched.snapshot("th-1", "b2").unwrap();
        assert_eq!(snap_b2.state, BotSessionState::Queued);
        assert_eq!(snap_b2.queued_task_ids, vec!["t-u2"]);

        // 4. Paused writer still holds its write lease!
        sched.pause("th-1", "b1").unwrap();
        sched.try_acquire("th-1", "b2", 4).unwrap();
        assert!(sched.grant_execution("th-1", "b2").is_err());

        // 5. Resume enforces max_parallel_bots slot cap!
        // Enqueue & start a read-only bot taking the 1 slot when max_parallel_bots = 1.
        sched
            .enqueue(item("t-r1", "th-1", "proj-u", "rev", false, vec![], None))
            .unwrap();
        sched.try_acquire("th-1", "rev", 1).unwrap();
        sched.grant_execution("th-1", "rev").unwrap();
        let err = sched.resume("th-1", "b1", 1).unwrap_err();
        assert!(err.to_string().contains("max_parallel_bots"));
    }

    #[test]
    fn queued_sessions_for_project_orders_deterministically_and_filters_state() {
        let sched = BotDrainScheduler::new();

        let mut i1 = item("t-1", "th-b", "proj-1", "bot-b", false, vec![], None);
        i1.enqueued_at = "2026-12-08T00:00:05Z".to_owned();
        let mut i2 = item("t-2", "th-a", "proj-1", "bot-z", false, vec![], None);
        i2.enqueued_at = "2026-12-08T00:00:05Z".to_owned();
        let mut i3 = item("t-3", "th-a", "proj-1", "bot-a", false, vec![], None);
        i3.enqueued_at = "2026-12-08T00:00:05Z".to_owned();
        let mut i4 = item("t-4", "th-c", "proj-1", "bot-early", false, vec![], None);
        i4.enqueued_at = "2026-12-08T00:00:01Z".to_owned();
        let mut i_other_proj = item("t-5", "th-d", "proj-2", "bot-x", false, vec![], None);
        i_other_proj.enqueued_at = "2026-12-08T00:00:00Z".to_owned();

        sched.enqueue(i1).unwrap();
        sched.enqueue(i2).unwrap();
        sched.enqueue(i3).unwrap();
        sched.enqueue(i4).unwrap();
        sched.enqueue(i_other_proj).unwrap();

        // Acquire bot-z so it leaves Queued state and is excluded.
        sched.try_acquire("th-a", "bot-z", 4).unwrap();

        let ordered = sched.queued_sessions_for_project("proj-1");
        assert_eq!(
            ordered,
            vec![
                ("th-c".to_owned(), "bot-early".to_owned()),
                ("th-a".to_owned(), "bot-a".to_owned()),
                ("th-b".to_owned(), "bot-b".to_owned()),
            ]
        );
    }

    #[test]
    fn set_active_worktree_and_abort_acquiring_handle_empty_and_non_empty_fifo() {
        let sched = BotDrainScheduler::new();

        // Cannot set_active_worktree before Acquiring.
        sched
            .enqueue(item("t-1", "th-1", "proj-1", "b1", true, vec![], None))
            .unwrap();
        assert!(
            sched
                .set_active_worktree("th-1", "b1", Some("/wt/b1".to_owned()))
                .is_err()
        );

        // Enqueue a second item so FIFO stays non-empty on first abort.
        sched
            .enqueue(item("t-2", "th-1", "proj-1", "b1", true, vec![], None))
            .unwrap();

        sched.try_acquire("th-1", "b1", 2).unwrap();
        assert_eq!(sched.peek_active_item("th-1", "b1").unwrap().task_id, "t-1");
        sched
            .set_active_worktree("th-1", "b1", Some("/wt/b1".to_owned()))
            .unwrap();
        assert_eq!(
            sched
                .peek_active_item("th-1", "b1")
                .unwrap()
                .worktree_path
                .as_deref(),
            Some("/wt/b1")
        );

        // Abort with remaining queued item -> Queued.
        let snap = sched.abort_acquiring("th-1", "b1").unwrap();
        assert_eq!(snap.state, BotSessionState::Queued);
        assert_eq!(snap.active_task_id, None);
        assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Failed));
        assert_eq!(snap.queued_task_ids, vec!["t-2"]);
        assert!(sched.peek_active_item("th-1", "b1").is_none());

        // Acquire t-2 and abort with empty queue -> Dormant.
        sched.try_acquire("th-1", "b1", 2).unwrap();
        let snap = sched.abort_acquiring("th-1", "b1").unwrap();
        assert_eq!(snap.state, BotSessionState::Dormant);
        assert_eq!(snap.active_task_id, None);
        assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Failed));
        assert!(snap.queued_task_ids.is_empty());
    }

    #[test]
    fn settle_interrupted_turn_handles_compacting_waiting_approval_and_paused() {
        let sched = BotDrainScheduler::new();

        // 1. From Compacting with queued follow-up -> Queued, Stopped
        sched
            .enqueue(item(
                "t-1",
                "th-1",
                "proj-1",
                "b1",
                true,
                vec!["a.rs"],
                Some("/wt/1"),
            ))
            .unwrap();
        sched
            .enqueue(item(
                "t-2",
                "th-1",
                "proj-1",
                "b1",
                true,
                vec!["a.rs"],
                Some("/wt/1"),
            ))
            .unwrap();
        sched.try_acquire("th-1", "b1", 2).unwrap();
        sched.grant_execution("th-1", "b1").unwrap();
        sched.begin_compacting("th-1", "b1").unwrap();

        let snap = sched.settle_interrupted_turn("th-1", "b1", false).unwrap();
        assert_eq!(snap.state, BotSessionState::Queued);
        assert_eq!(snap.active_task_id, None);
        assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Stopped));
        assert_eq!(snap.queued_task_ids, vec!["t-2"]);

        // 2. From WaitingApproval with empty queue -> Dormant, Failed
        sched.try_acquire("th-1", "b1", 2).unwrap();
        sched.grant_execution("th-1", "b1").unwrap();
        sched.mark_waiting_approval("th-1", "b1").unwrap();

        let snap = sched.settle_interrupted_turn("th-1", "b1", true).unwrap();
        assert_eq!(snap.state, BotSessionState::Dormant);
        assert_eq!(snap.active_task_id, None);
        assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Failed));

        // 3. From Paused -> Dormant, Stopped (and releases write lease)
        sched
            .enqueue(item(
                "t-3",
                "th-1",
                "proj-1",
                "b1",
                true,
                vec!["a.rs"],
                Some("/wt/1"),
            ))
            .unwrap();
        sched.try_acquire("th-1", "b1", 2).unwrap();
        sched.grant_execution("th-1", "b1").unwrap();
        sched.pause("th-1", "b1").unwrap();

        let snap = sched.settle_interrupted_turn("th-1", "b1", false).unwrap();
        assert_eq!(snap.state, BotSessionState::Dormant);
        assert_eq!(snap.active_task_state, Some(DelegatedTaskState::Stopped));

        // Write lease was released so another writer can acquire & execute on a.rs.
        sched
            .enqueue(item(
                "t-4",
                "th-1",
                "proj-1",
                "b2",
                true,
                vec!["a.rs"],
                Some("/wt/2"),
            ))
            .unwrap();
        sched.try_acquire("th-1", "b2", 2).unwrap();
        let snap2 = sched.grant_execution("th-1", "b2").unwrap();
        assert_eq!(snap2.state, BotSessionState::Executing);
    }

    #[test]
    fn persisted_fifo_queue_survives_restart_and_clears_on_grant_or_stop() {
        let dir = crate::testing::TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "e1").unwrap());
        {
            let sched = BotDrainScheduler::with_store(store.clone()).unwrap();
            sched
                .enqueue(item(
                    "t-1",
                    "th-1",
                    "proj-1",
                    "builder",
                    true,
                    vec!["src/a.rs"],
                    None,
                ))
                .unwrap();
            sched
                .enqueue(item(
                    "t-2",
                    "th-1",
                    "proj-1",
                    "builder",
                    true,
                    vec!["src/b.rs"],
                    None,
                ))
                .unwrap();
            sched
                .enqueue(item(
                    "t-3",
                    "th-1",
                    "proj-1",
                    "reviewer",
                    false,
                    vec![],
                    None,
                ))
                .unwrap();
        }

        // Simulate daemon restart: fresh BotDrainScheduler backed by the same SQLite store.
        let restored = BotDrainScheduler::with_store(store.clone()).unwrap();
        assert_eq!(restored.queued_projects(), vec!["proj-1".to_owned()]);
        let b_snap = restored.snapshot("th-1", "builder").unwrap();
        assert_eq!(b_snap.state, BotSessionState::Queued);
        assert_eq!(b_snap.queued_task_ids, vec!["t-1", "t-2"]);
        let r_snap = restored.snapshot("th-1", "reviewer").unwrap();
        assert_eq!(r_snap.state, BotSessionState::Queued);
        assert_eq!(r_snap.queued_task_ids, vec!["t-3"]);

        // Granting t-1 removes t-1 from SQLite while leaving t-2 and t-3 persisted.
        restored.try_acquire("th-1", "builder", 4).unwrap();
        restored.grant_execution("th-1", "builder").unwrap();
        let remaining: Vec<String> = store
            .list_crew_bot_queue_items()
            .unwrap()
            .into_iter()
            .map(|i| i.task_id)
            .collect();
        assert_eq!(remaining, vec!["t-2", "t-3"]);

        // Stopping reviewer drops its queued item from SQLite; stop_thread clears the rest.
        let stopped_r = restored.stop_bot("th-1", "reviewer").unwrap();
        assert_eq!(stopped_r.state, BotSessionState::Dormant);
        let remaining2: Vec<String> = store
            .list_crew_bot_queue_items()
            .unwrap()
            .into_iter()
            .map(|i| i.task_id)
            .collect();
        assert_eq!(remaining2, vec!["t-2"]);

        restored.stop_thread("th-1");
        assert!(store.list_crew_bot_queue_items().unwrap().is_empty());
    }

    #[test]
    fn requeue_paused_and_retry_failed_task_cover_region_c_and_d_transitions() {
        let sched = BotDrainScheduler::new();
        sched
            .enqueue(item(
                "t-1",
                "th-1",
                "proj-1",
                "builder",
                true,
                vec!["src/a.rs"],
                None,
            ))
            .unwrap();
        sched.try_acquire("th-1", "builder", 2).unwrap();
        sched.grant_execution("th-1", "builder").unwrap();

        // WaitingApproval -> Stopped via stop_bot -> Paused
        sched.mark_waiting_approval("th-1", "builder").unwrap();
        let paused = sched.stop_bot("th-1", "builder").unwrap();
        assert_eq!(paused.state, BotSessionState::Paused);
        assert_eq!(paused.active_task_state, Some(DelegatedTaskState::Stopped));

        // Paused -> Queued via requeue_paused (front of FIFO so drain launches a real run)
        let requeued = sched
            .requeue_paused("th-1", "builder", Some("Continue t-1".to_owned()))
            .unwrap();
        assert_eq!(requeued.state, BotSessionState::Queued);
        assert_eq!(requeued.queued_task_ids, vec!["t-1"]);
        assert_eq!(
            sched.queued_sessions_for_project("proj-1"),
            vec![("th-1".to_owned(), "builder".to_owned())]
        );

        // Execute -> Fail -> Retry with model escalation on same bot
        sched.try_acquire("th-1", "builder", 2).unwrap();
        sched.grant_execution("th-1", "builder").unwrap();
        let failed = sched.fail_turn("th-1", "builder").unwrap();
        assert_eq!(failed.state, BotSessionState::Dormant);
        assert_eq!(failed.active_task_state, Some(DelegatedTaskState::Failed));

        let (retried_id, retried_snap) = sched
            .retry_failed_task(
                "th-1",
                "builder",
                None,
                Some(HelperModelOverride {
                    provider: Some("claude".to_owned()),
                    model: Some("opus".to_owned()),
                    effort: Some(BotEffort::Max),
                }),
            )
            .unwrap();
        assert_eq!(retried_id, "t-1");
        assert_eq!(retried_snap.state, BotSessionState::Queued);
        let escalated = sched.queued_items("th-1", "builder");
        assert_eq!(escalated[0].provider.as_deref(), Some("claude"));
        assert_eq!(escalated[0].model.as_deref(), Some("opus"));

        // Execute -> Fail -> Reassign to another bot ("designer")
        sched.try_acquire("th-1", "builder", 2).unwrap();
        sched.grant_execution("th-1", "builder").unwrap();
        sched.fail_turn("th-1", "builder").unwrap();
        let (reassigned_id, reassigned_snap) = sched
            .retry_failed_task("th-1", "builder", Some("designer"), None)
            .unwrap();
        assert_eq!(reassigned_id, "t-1");
        assert_eq!(reassigned_snap.bot_id, "designer");
        assert_eq!(reassigned_snap.state, BotSessionState::Queued);
        assert_eq!(reassigned_snap.queued_task_ids, vec!["t-1"]);
    }

    #[test]
    fn single_write_lease_blocks_unscoped_worktree_writers_and_whole_repo_globs() {
        let sched = BotDrainScheduler::new();

        // 1. Writer A with empty owned_paths and its own worktree still holds a whole-repo lease.
        sched
            .enqueue(item(
                "t-1",
                "th-1",
                "proj-1",
                "build",
                true,
                vec![],
                Some("/repo-wt/crew-bot-build-t1"),
            ))
            .unwrap();
        sched.try_acquire("th-1", "build", 4).unwrap();
        sched.grant_execution("th-1", "build").unwrap();

        // Writer B with empty owned_paths in a DIFFERENT worktree must be blocked.
        sched
            .enqueue(item(
                "t-2",
                "th-2",
                "proj-1",
                "build",
                true,
                vec![],
                Some("/repo-wt/crew-bot-build-t2"),
            ))
            .unwrap();
        sched.try_acquire("th-2", "build", 4).unwrap();
        let err = sched.grant_execution("th-2", "build").unwrap_err();
        assert!(err.to_string().contains("SingleWriteLease"), "{err}");

        // Writer C with scoped owned_paths in a DIFFERENT worktree must also be blocked by A.
        sched
            .enqueue(item(
                "t-3",
                "th-3",
                "proj-1",
                "design",
                true,
                vec!["web/src/**"],
                Some("/repo-wt/crew-bot-design-t3"),
            ))
            .unwrap();
        sched.try_acquire("th-3", "design", 4).unwrap();
        let err = sched.grant_execution("th-3", "design").unwrap_err();
        assert!(err.to_string().contains("SingleWriteLease"), "{err}");

        // Complete Writer A -> Writer C (scoped) can now run.
        sched.complete_turn("th-1", "build").unwrap();
        sched.try_acquire("th-3", "design", 4).unwrap();
        sched.grant_execution("th-3", "design").unwrap();

        // 2. Writer D with `"**"` in a DIFFERENT worktree must be blocked by active scoped Writer C.
        sched
            .enqueue(item(
                "t-4",
                "th-4",
                "proj-1",
                "build",
                true,
                vec!["**"],
                Some("/repo-wt/crew-bot-build-t4"),
            ))
            .unwrap();
        sched.try_acquire("th-4", "build", 4).unwrap();
        let err = sched.grant_execution("th-4", "build").unwrap_err();
        assert!(err.to_string().contains("SingleWriteLease"), "{err}");

        // 3. Disjoint scoped Writer E in a DIFFERENT worktree IS allowed concurrently with C.
        sched
            .enqueue(item(
                "t-5",
                "th-5",
                "proj-1",
                "build",
                true,
                vec!["crates/orbyn-core/**"],
                Some("/repo-wt/crew-bot-build-t5"),
            ))
            .unwrap();
        sched.try_acquire("th-5", "build", 4).unwrap();
        let snap = sched.grant_execution("th-5", "build").unwrap();
        assert_eq!(snap.state, BotSessionState::Executing);
    }
}
