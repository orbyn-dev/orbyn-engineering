//! Crew runtime locks, schedulers, channel state, and test hooks owned by [`super::Core`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::error::Result;
use crate::store::Store;

/// Runtime coordination state for Crew tasks, channels, autopilot, and test hooks.
pub(crate) struct CrewRuntime {
    /// Crew Preview: one `crew_start` at a time, so two briefs cannot both be granted a path.
    pub(crate) starts: tokio::sync::Mutex<()>,
    /// Crew Preview: the last unix second a person started a task from a brief in a project, for the five second gap. In memory
    /// only: it is a guard against a double click, not a record.
    pub(crate) brief_starts: Mutex<HashMap<String, i64>>,
    /// Crew Preview: one lease step at a time, so the live-lease read and the grant or terminal
    /// objects it allows are one step, whether a member's request, a start, a correction or a
    /// release writes it.
    pub(crate) lease_grants: tokio::sync::Mutex<()>,
    /// Select, cancel and attach are synchronous transitions of one worker's pending restore.
    /// Bounded stripes avoid retaining a lock per historical worker.
    restore_locks: [Mutex<()>; 64],
    /// Separate stripes for automatic plan updates and lead input preparation.
    plan_locks: [Mutex<()>; 64],
    /// Crew Preview: serialises creation/reading of the device's run-proof signing key file.
    pub(crate) run_signing_lock: Mutex<()>,
    pub(crate) takeovers: crate::crew::workspaces::BrowserTakeoverCoordinator,
    /// Scoped isolated worker workspace leases (code worktrees & disposable browser profiles).
    pub workspace_leases: Arc<crate::crew::workspaces::WorkerWorkspaceLeaseManager>,
    /// The desktop app's browser for Crew page checks, when this device has one (`crew::BrowserHost`).
    pub(crate) browser_host: Mutex<Option<Arc<dyn crate::crew::BrowserHost>>>,
    /// Crew Preview: the bus's guards, its wake-up for a waiting `crew_ask` and who is waited on.
    pub(crate) bus: crate::crew::Bus,
    /// Crew Preview: who approves for the lead and who may be a second key (Autopilot).
    pub(crate) autopilot: crate::crew::Autopilot,
    /// Crew Preview: one merge or revert at a time, so the queue moves a branch in order.
    pub(crate) merges: tokio::sync::Mutex<()>,
    /// Crew Preview: the progress of the bisect a watch is running now. In memory only; the outcome is stored.
    pub(crate) bisect: Mutex<Option<orbyn_contracts::AutopilotBisect>>,
    /// Crew Preview: the reviewer replay's runner and its run in progress.
    pub(crate) backtest: crate::crew::backtest::Slot,
    /// Crew Preview: optional test hook for independent oracle probing and execution.
    pub(crate) oracle: crate::crew::oracle::Slot,
    /// Crew Preview: per-(thread, bot) FIFO drain scheduler (Region D).
    pub(crate) bot_drain: Arc<crate::crew::bot_drain::BotDrainScheduler>,
    /// Crew Preview: Chief of Staff thread channel router & delegated bot summaries (Region B).
    pub(crate) channels: Arc<crate::crew::channel_router::ThreadChannelService>,
    /// Crew Preview: serialises draining queued channel bot sessions per project.
    pub(crate) drain_lock: tokio::sync::Mutex<()>,
    /// Crew Preview: tracks active and reusable persistent child threads for channel bots.
    pub(crate) channel_runs: Arc<Mutex<crate::crew::channel_runner::ChannelRunRegistry>>,
    /// Crew Preview: serialises persisting `ChannelWakeCoordinator` snapshots to SQLite.
    pub(crate) wake_persist_lock: Arc<Mutex<()>>,
    /// Order 4 Slice A: in-memory observation-only Chief wake counters/baselines. Not persisted.
    pub(crate) wake_observation: crate::crew::channel_runner::wake_observation::WakeObservation,
    /// Active `ToolOnly` Chief-of-Staff per-run communication state (`#4668` / `#4671`).
    /// In memory only; cleared on run close.
    pub(crate) chief_comms: crate::crew::channel_runner::chief_comms::ChiefCommsRegistry,
    /// Counterexamples: the approved runner, cached capabilities and per-run cancellation.
    pub(crate) counterexamples: crate::crew::counterexamples::CounterexamplesRuntime,
    /// Monotonic per-thread `(canonical_fingerprint, revision)` cache for `ThreadSessionView`.
    pub(crate) session_view_revisions: Mutex<HashMap<String, (u64, u64)>>,
    /// Per-project operating-window worker, computer, token, and spend capacity ledgers.
    /// In memory only (not persisted across restarts).
    pub(crate) window_capacity:
        Mutex<HashMap<String, Arc<orbyn_crew::capacity::OperatingWindowLedger>>>,
    /// Per-project conversational workflow change proposals and monotonic config revisions (#4444).
    /// In memory only (not persisted across restarts).
    pub(crate) workflow_changes: Mutex<
        HashMap<String, Arc<crate::crew::workflows::change_proposals::ProjectWorkflowChangeState>>,
    >,
}

impl CrewRuntime {
    /// Returns (creating on demand) the in-memory operating-window capacity ledger for `project_id`.
    pub(crate) fn window_capacity_ledger(
        &self,
        project_id: &str,
    ) -> Arc<orbyn_crew::capacity::OperatingWindowLedger> {
        let mut map = self
            .window_capacity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(map.entry(project_id.to_owned()).or_insert_with(|| {
            Arc::new(orbyn_crew::capacity::OperatingWindowLedger::with_default_budget())
        }))
    }

    /// Returns (creating on demand) the in-memory conversational workflow change state for `project_id`.
    pub(crate) fn workflow_change_state(
        &self,
        project_id: &str,
    ) -> Arc<crate::crew::workflows::change_proposals::ProjectWorkflowChangeState> {
        let mut map = self
            .workflow_changes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(map.entry(project_id.to_owned()).or_default())
    }
    pub(crate) fn lock_restore(&self, worker: &str) -> std::sync::MutexGuard<'_, ()> {
        Self::lock_stripe(&self.restore_locks, worker)
    }

    pub(crate) fn lock_plan_sync(&self, thread: &str) -> std::sync::MutexGuard<'_, ()> {
        Self::lock_stripe(&self.plan_locks, thread)
    }

    fn lock_stripe<'a>(locks: &'a [Mutex<()>], key: &str) -> std::sync::MutexGuard<'a, ()> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let index = hasher.finish() as usize % locks.len();
        locks[index]
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Initializes Crew runtime coordination state and rehydrates persisted queues/wakes from `store`.
    pub(crate) fn open(store: &Arc<Store>, data_dir: PathBuf) -> Result<Self> {
        let bot_drain = Arc::new(crate::crew::bot_drain::BotDrainScheduler::with_store(
            store.clone(),
        )?);
        let channels = Arc::new(
            crate::crew::channel_router::ThreadChannelService::with_store(
                bot_drain.clone(),
                store.clone(),
            ),
        );
        channels.rehydrate_persisted_queues(store);
        if let Err(error) = crate::crew::settle_after_restart(store, &bot_drain) {
            tracing::warn!(%error, "could not settle orphaned direct messages after restart");
        }
        let channel_runs = Arc::new(Mutex::new(
            crate::crew::channel_runner::ChannelRunRegistry::load(store),
        ));
        let wake_persist_lock = Arc::new(Mutex::new(()));
        {
            let stop_runs = Arc::clone(&channel_runs);
            let stop_persist = Arc::clone(&wake_persist_lock);
            let stop_store = Arc::clone(store);
            channels.set_on_stop_all(Arc::new(move |thread_id| {
                let changed = {
                    let mut reg = stop_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.wake.clear_thread(thread_id)
                };
                if changed {
                    let _persist = stop_persist
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let snapshot = {
                        let reg = stop_runs
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        reg.wake.snapshot()
                    };
                    crate::crew::channel_wake::save_wake_snapshot(&stop_store, &snapshot);
                }
            }));
        }
        Ok(Self {
            starts: tokio::sync::Mutex::new(()),
            brief_starts: Mutex::new(HashMap::new()),
            lease_grants: tokio::sync::Mutex::new(()),
            restore_locks: std::array::from_fn(|_| Mutex::new(())),
            plan_locks: std::array::from_fn(|_| Mutex::new(())),
            run_signing_lock: Mutex::new(()),
            takeovers: crate::crew::workspaces::BrowserTakeoverCoordinator::new(),
            workspace_leases: Arc::new(crate::crew::workspaces::WorkerWorkspaceLeaseManager::new(
                data_dir,
            )),
            browser_host: Mutex::new(None),
            bus: crate::crew::Bus::default(),
            autopilot: crate::crew::Autopilot::default(),
            merges: tokio::sync::Mutex::new(()),
            bisect: Mutex::new(None),
            backtest: Default::default(),
            oracle: Default::default(),
            bot_drain,
            channels,
            drain_lock: tokio::sync::Mutex::new(()),
            channel_runs,
            wake_persist_lock,
            wake_observation: Default::default(),
            chief_comms: Default::default(),
            counterexamples: Default::default(),
            session_view_revisions: Mutex::new(HashMap::new()),
            window_capacity: Mutex::new(HashMap::new()),
            workflow_changes: Mutex::new(HashMap::new()),
        })
    }
}
