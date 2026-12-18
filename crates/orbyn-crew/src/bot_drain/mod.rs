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

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use orbyn_contracts::{
    BotDrainSnapshot, BotEffort, BotQueueItem, BotSessionState, DelegatedTaskState,
};

use orbyn_store::Store;
use orbyn_util::error::Result;

mod execution;
mod lease;
mod queue;
mod recovery;
#[cfg(test)]
mod tests;

pub use lease::{
    normalize_lease_path, paths_overlap, validate_helper_spawn_depth, validate_task_transition,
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

/// Owner of Region D bot execution sessions and per-`(thread_id, bot_id)` FIFO queues.
#[derive(Default)]
pub struct BotDrainScheduler {
    /// Serializes lead slot selection through the synchronous queue insertion.
    pub dispatch_guard: Mutex<()>,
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
}
