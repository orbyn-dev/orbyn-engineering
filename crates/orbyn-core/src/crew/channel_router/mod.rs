//! Region B — Thread & Chief of Staff Router (`ThreadChannelService`).
//!
//! Enforces:
//! - `NoSilentModelSwap` + `SetupGate`: Team threads with `profile.state != Ready` enter
//!   `SetupGate` unless the user explicitly sets `run_solo_once` (`SetupGate -> CoSDirect`).
//! - `DeterministicFirst` (`llm_routing_calls == 0`): `@Name` (single or multiple), `@everyone`,
//!   `reply_to_task_id`, and `"continue"` / `"resume"` route with zero LLM routing calls.
//! - `IndependentReviewGate`: substantial Builder diffs (including direct `@builder` dispatches)
//!   cannot close without an independent `Reviewer`-role `Approve` verdict + passing `AnswerKey`
//!   checks, with bounded review rounds (`MAX_REVIEW_ROUNDS`).
//! - `NoSidebarSpam`: delegated bot sessions belong strictly to `parent_thread_id` and are
//!   surfaced only via per-thread `DelegatedBotSummary` records + SSE broadcasts.

mod bus;
mod checkpoint;
mod delegation;
mod dispatch;
mod handoff;
pub(super) use orbyn_crew::channel_router::mentions;
mod post;
mod review;
mod state;
mod sync;
mod turns;

#[cfg(test)]
mod tests;

pub(super) use handoff::DirectCaller;
pub(crate) use mentions::bot_matches_identifier;
pub use state::{MAX_REVIEW_ROUNDS, ReviewVerdict};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use orbyn_contracts::{
    BotSessionState, CrewBotConfig, CrewBotRole, CrewThreadMode, DelegatedBotSummary,
    DelegationOrigin, ProjectCrewProfile, ThreadBotsResponse, ThreadChannelEvent,
    ThreadChannelState,
};
use tokio::sync::broadcast;

use crate::crew::bot_drain::BotDrainScheduler;
use crate::error::{CoreError, Result};
use crate::store::Store;

use super::channel_runner::is_writer_bot_config;
use bus::ThreadEventBus;
use state::{ThreadChannelRecord, TrackedTask, status_label_for, summary_from_config};

type StopAllHook = Arc<dyn Fn(&str) + Send + Sync>;

/// Owner of Region B (`ThreadChannelState`), deterministic-first routing, and `IndependentReviewGate`.
pub struct ThreadChannelService {
    threads: Mutex<HashMap<String, ThreadChannelRecord>>,
    /// High-water sequence numbers preserved across `retire_thread` so retiring a thread and
    /// emitting its final event (or recreating state for the same id) never resets `seq`.
    retired_seqs: Mutex<HashMap<String, u64>>,
    /// Persisted per-(thread, task) turn window counters, loaded across daemon restarts.
    /// Bounded to 1024 entries; over-cap eviction is deterministic lexicographic by
    /// `(thread_id, task_id)` key (not insertion order). All mutations and their full-map
    /// SQLite snapshot writes happen under this mutex so snapshots cannot race or revert.
    task_turns: Mutex<HashMap<String, HashMap<String, u32>>>,
    /// SQLite-backed persistence for task turns and last-launch snapshots; absent in unit tests
    /// that build the service without a store.
    store: Option<Arc<Store>>,
    scheduler: Arc<BotDrainScheduler>,
    events: ThreadEventBus,
    on_stop_all: OnceLock<StopAllHook>,
}

impl ThreadChannelService {
    pub fn new(scheduler: Arc<BotDrainScheduler>) -> Self {
        Self::build(scheduler, None)
    }

    /// Builds the service with SQLite task-turn persistence for a real daemon.
    pub(crate) fn with_store(scheduler: Arc<BotDrainScheduler>, store: Arc<Store>) -> Self {
        let service = Self::build(scheduler, Some(store.clone()));
        service.load_task_turns(&store);
        service
    }

    fn build(scheduler: Arc<BotDrainScheduler>, store: Option<Arc<Store>>) -> Self {
        Self {
            threads: Mutex::new(HashMap::new()),
            retired_seqs: Mutex::new(HashMap::new()),
            task_turns: Mutex::new(HashMap::new()),
            store,
            scheduler,
            events: ThreadEventBus::new(),
            on_stop_all: OnceLock::new(),
        }
    }

    fn load_task_turns(&self, store: &Store) {
        let raw = match store.crew_channel_task_turns() {
            Ok(Some(raw)) => raw,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "could not read persisted crew channel task turns");
                return;
            }
        };
        match serde_json::from_str::<BTreeMap<String, BTreeMap<String, u32>>>(&raw) {
            Ok(loaded) => {
                let mut turns = self
                    .task_turns
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                for (thread_id, tasks) in loaded {
                    let entry = turns.entry(thread_id).or_default();
                    for (task_id, count) in tasks {
                        if count > 0 {
                            entry.insert(task_id, count);
                        }
                    }
                }
            }
            Err(error) => {
                tracing::warn!(%error, "ignoring malformed persisted crew channel task turns")
            }
        }
    }

    /// Writes one full snapshot while the caller holds `task_turns`; never called unguarded.
    fn persist_task_turns(&self, turns: &HashMap<String, HashMap<String, u32>>) {
        let Some(store) = &self.store else { return };
        let snapshot: BTreeMap<String, BTreeMap<String, u32>> = turns
            .iter()
            .filter_map(|(thread, tasks)| {
                let kept: BTreeMap<String, u32> = tasks
                    .iter()
                    .filter(|(_, n)| **n > 0)
                    .map(|(task, n)| (task.clone(), *n))
                    .collect();
                (!kept.is_empty()).then_some((thread.clone(), kept))
            })
            .collect();
        if snapshot.is_empty() {
            if let Err(error) = store.save_crew_channel_task_turns(None) {
                tracing::warn!(%error, "could not clear persisted crew channel task turns");
            }
            return;
        }
        match serde_json::to_string(&snapshot) {
            Ok(encoded) => {
                if let Err(error) = store.save_crew_channel_task_turns(Some(&encoded)) {
                    tracing::warn!(%error, "could not persist crew channel task turns");
                }
            }
            Err(error) => tracing::warn!(%error, "could not serialize crew channel task turns"),
        }
    }

    /// Drops a task's persisted window counter after an explicit fresh-window reset.
    fn clear_task_turn(&self, thread_id: &str, task_id: &str) {
        let mut turns = self
            .task_turns
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(tasks) = turns.get_mut(thread_id) {
            tasks.remove(task_id);
            if tasks.is_empty() {
                turns.remove(thread_id);
            }
        }
        self.persist_task_turns(&turns);
    }

    /// Registers a callback fired whenever [`Self::stop_all`] stops a thread (used by `Core` to
    /// clear pending Chief-of-Staff auto-wake batches for that thread).
    pub(crate) fn set_on_stop_all(&self, hook: StopAllHook) {
        let _ = self.on_stop_all.set(hook);
    }

    /// Subscribes to every thread's channel events (wildcard stream).
    pub fn subscribe(&self) -> broadcast::Receiver<ThreadChannelEvent> {
        self.events.subscribe_all()
    }

    /// Subscribes to channel events for one `thread_id` on its isolated shard so bursts on
    /// other threads never cause `RecvError::Lagged` for this subscriber.
    pub fn subscribe_thread(&self, thread_id: &str) -> broadcast::Receiver<ThreadChannelEvent> {
        self.events.subscribe_thread(thread_id)
    }

    #[cfg(test)]
    pub(super) fn bus_shard_count(&self) -> usize {
        self.events.shard_count()
    }

    fn emit(&self, thread_id: &str, state: ThreadChannelState, bots: Vec<DelegatedBotSummary>) {
        self.emit_update(thread_id, state, bots, None);
    }

    fn emit_update(
        &self,
        thread_id: &str,
        state: ThreadChannelState,
        bots: Vec<DelegatedBotSummary>,
        handoff: Option<orbyn_contracts::ThreadChannelHandoff>,
    ) {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let mut retired = self
            .retired_seqs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let floor = retired.get(thread_id).copied().unwrap_or(0);
        let rec = threads.entry(thread_id.to_owned()).or_default();
        let next_seq = rec.seq.max(floor).saturating_add(1);
        rec.seq = next_seq;
        retired.insert(thread_id.to_owned(), next_seq);
        let event = ThreadChannelEvent {
            handoff,
            thread_id: thread_id.to_owned(),
            state,
            bots,
            timestamp: crate::util::now(),
            seq: Some(next_seq),
        };
        // Broadcast send is non-blocking; sending under the lock preserves strict FIFO seq order.
        self.events.send(event);
    }

    /// Current monotonic channel sequence for `thread_id` (`0` before any update is emitted).
    pub fn channel_seq(&self, thread_id: &str) -> u64 {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        let active = threads.get(thread_id).map_or(0, |rec| rec.seq);
        let retired = self
            .retired_seqs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(thread_id)
            .copied()
            .unwrap_or(0);
        active.max(retired)
    }

    /// Reads the current channel state and nested delegated bot summaries for `thread_id`.
    pub fn thread_bots(&self, thread_id: &str) -> ThreadBotsResponse {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        match threads.get(thread_id) {
            Some(rec) => thread_bots_response(thread_id, rec.state, rec.sorted_bots()),
            None => thread_bots_response(thread_id, ThreadChannelState::Idle, Vec::new()),
        }
    }

    /// Reconciles persisted bot summaries into `thread_id` without overwriting live in-memory
    /// summaries or emitting SSE traffic, returning the merged sorted `ThreadBotsResponse` and
    /// current monotonic `seq` read atomically under the same lock.
    pub fn merge_persisted_bots_with_seq(
        &self,
        thread_id: &str,
        persisted: Vec<DelegatedBotSummary>,
    ) -> (ThreadBotsResponse, u64) {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let retired = self
            .retired_seqs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(thread_id)
            .copied()
            .unwrap_or(0);
        if persisted.is_empty() {
            let response = match threads.get(thread_id) {
                Some(rec) => thread_bots_response(thread_id, rec.state, rec.sorted_bots()),
                None => thread_bots_response(thread_id, ThreadChannelState::Idle, Vec::new()),
            };
            let seq = threads.get(thread_id).map_or(0, |r| r.seq).max(retired);
            return (response, seq);
        }
        let rec = threads.entry(thread_id.to_owned()).or_default();
        for bot in persisted {
            if bot.bot_id.eq_ignore_ascii_case("chief") {
                continue;
            }
            let same_bot = rec
                .bots
                .values()
                .any(|existing| existing.bot_id.eq_ignore_ascii_case(&bot.bot_id));
            let same_worker = bot.worker_thread_id.as_deref().is_some_and(|wid| {
                rec.bots
                    .values()
                    .any(|existing| existing.worker_thread_id.as_deref() == Some(wid))
            });
            if same_bot || same_worker {
                continue;
            }
            rec.known_roles
                .entry(bot.bot_id.clone())
                .or_insert(bot.role);
            if let Some(ws) = bot.workspace.as_ref() {
                rec.record_workspace_generation(&bot.bot_id, ws.generation);
            }
            rec.bots.insert(bot.bot_id.clone(), bot);
        }
        let seq = rec.seq.max(retired);
        (
            thread_bots_response(thread_id, rec.state, rec.sorted_bots()),
            seq,
        )
    }

    /// Reconciles persisted bot summaries into `thread_id` without overwriting live in-memory
    /// summaries or emitting SSE traffic, returning the merged sorted `ThreadBotsResponse`.
    pub fn merge_persisted_bots(
        &self,
        thread_id: &str,
        persisted: Vec<DelegatedBotSummary>,
    ) -> ThreadBotsResponse {
        self.merge_persisted_bots_with_seq(thread_id, persisted).0
    }

    /// Reuse the channel invalidation signal. Full goal evidence is fetched via the thread snapshot.
    pub(super) fn notify_goal(&self, thread_id: &str) {
        let current = self.thread_bots(thread_id);
        self.emit(thread_id, current.state, current.bots);
    }

    /// Builds a fresh snapshot `ThreadChannelEvent` with a real RFC 3339 timestamp for SSE streams,
    /// reading `(state, bots, seq)` atomically under one lock to prevent snapshot tear.
    pub fn snapshot_event(&self, thread_id: &str) -> ThreadChannelEvent {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        let retired = self
            .retired_seqs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(thread_id)
            .copied()
            .unwrap_or(0);
        let (state, bots, seq) = match threads.get(thread_id) {
            Some(rec) => (rec.state, rec.sorted_bots(), rec.seq.max(retired)),
            None => (ThreadChannelState::Idle, Vec::new(), retired),
        };
        ThreadChannelEvent {
            handoff: None,
            thread_id: thread_id.to_owned(),
            state,
            bots,
            timestamp: crate::util::now(),
            seq: Some(seq),
        }
    }

    /// Transitions `SetupGate -> Routing` once the project's profile becomes `Ready`.
    pub fn on_profile_ready(&self, thread_id: &str) -> Result<ThreadChannelState> {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.entry(thread_id.to_owned()).or_default();
        if rec.state != ThreadChannelState::SetupGate {
            return Err(CoreError::Invalid(format!(
                "thread '{thread_id}' is in state {:?}, expected SetupGate",
                rec.state
            )));
        }
        rec.state = ThreadChannelState::Routing;
        let bots = rec.sorted_bots();
        drop(threads);
        self.emit(thread_id, ThreadChannelState::Routing, bots);
        Ok(ThreadChannelState::Routing)
    }

    /// Transitions every thread belonging to `project_id` currently waiting in `SetupGate`
    /// out to `Routing`, emitting live SSE updates for each transitioned thread.
    pub fn on_project_profile_ready(&self, project_id: &str) -> Vec<String> {
        let waiting: Vec<String> = {
            let threads = self.threads.lock().expect("channel_router mutex poisoned");
            threads
                .iter()
                .filter(|(_, rec)| {
                    rec.project_id.as_deref() == Some(project_id)
                        && rec.state == ThreadChannelState::SetupGate
                })
                .map(|(thread_id, _)| thread_id.clone())
                .collect()
        };
        let mut transitioned = Vec::new();
        for thread_id in waiting {
            if self.on_profile_ready(&thread_id).is_ok() {
                transitioned.push(thread_id);
            }
        }
        transitioned
    }

    /// Rehydrates Region B thread summaries from persisted Region D FIFO queue items on startup
    /// so restarted daemons immediately surface queued bots before the first drain runs.
    pub fn rehydrate_persisted_queues(&self, store: &Store) {
        let queued_items = self.scheduler.all_queued_items();
        if queued_items.is_empty() {
            return;
        }
        let global = store.crew_global_settings().unwrap_or_else(|error| {
            tracing::warn!(%error, "could not load crew global settings during queue rehydration");
            Default::default()
        });
        let (global_roster, default_face_style) =
            (global.default_roster, global.default_face_style);
        let mut profiles: HashMap<String, ProjectCrewProfile> = HashMap::new();
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        for item in queued_items {
            let profile = profiles.entry(item.project_id.clone()).or_insert_with(|| {
                store
                    .project_crew_profile(&item.project_id)
                    .unwrap_or_else(|error| {
                        tracing::warn!(%error, project_id = %item.project_id, "could not load project crew profile during queue rehydration");
                        None
                    })
                    .unwrap_or_else(|| ProjectCrewProfile::unconfigured(&item.project_id))
            });
            let rec = threads.entry(item.thread_id.clone()).or_default();
            rec.sync_roles_from(profile);
            let cfg = super::channel_runner::parallel::queued_config_with_global(
                profile,
                &global_roster,
                &item,
            )
            .unwrap_or_else(|| CrewBotConfig {
                id: item.bot_id.clone(),
                name: item.bot_id.clone(),
                role: CrewBotRole::Custom,
                face_shape: orbyn_contracts::BotFaceShape::Circle,
                face_style: default_face_style,
                face_color: "#64748B".to_owned(),
                provider: item.provider.clone().unwrap_or_default(),
                model: item.model.clone().unwrap_or_else(|| "default".to_owned()),
                effort: item.effort.unwrap_or_default(),
                worktree_isolated: item.is_writer,
                enabled: true,
                skill_profile: None,
            });
            let builder_root = is_writer_bot_config(&cfg);
            if !rec.tasks.iter().any(|t| t.task_id == item.task_id) {
                rec.tasks.push(TrackedTask {
                    task_id: item.task_id.clone(),
                    bot_id: cfg.id.clone(),
                    is_builder_root: builder_root,
                    paused: false,
                    reported: false,
                    failed: false,
                    turns_used: self
                        .task_turns
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .get(&item.thread_id)
                        .and_then(|tasks| tasks.get(&item.task_id))
                        .copied()
                        .unwrap_or(0),
                });
            }
            if builder_root {
                rec.has_substantial_builder_diff = true;
            }
            let snap = self.scheduler.snapshot(&item.thread_id, &cfg.id);
            let queue_depth = snap.as_ref().map_or(1, |s| s.queue_depth);
            let state = snap.as_ref().map_or(BotSessionState::Queued, |s| s.state);
            let summary = summary_from_config(
                &item.thread_id,
                &cfg,
                state,
                Some(item.task_id.clone()),
                queue_depth,
                rec.bots.get(&cfg.id),
            );
            rec.bots.insert(cfg.id.clone(), summary);
            rec.state = ThreadChannelState::Dispatched;
        }
    }

    /// Returns the last effective `CrewThreadMode` recorded for `thread_id`, if any.
    pub fn thread_mode(&self, thread_id: &str) -> Option<CrewThreadMode> {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        threads.get(thread_id).and_then(|rec| rec.last_mode)
    }

    /// Returns sorted summaries for `thread_id` whose state is `Queued`, `Acquiring`,
    /// `Executing`, or `Compacting`.
    pub fn active_bots(&self, thread_id: &str) -> Vec<DelegatedBotSummary> {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        let Some(rec) = threads.get(thread_id) else {
            return Vec::new();
        };
        rec.sorted_bots()
            .into_iter()
            .filter(|b| {
                matches!(
                    b.state,
                    BotSessionState::Queued
                        | BotSessionState::Acquiring
                        | BotSessionState::Executing
                        | BotSessionState::Compacting
                )
            })
            .collect()
    }

    pub(super) fn discard_goal_routes(&self, thread_id: &str, ids: &HashSet<&str>) {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        if let Some(rec) = threads.get_mut(thread_id) {
            rec.tasks
                .retain(|task| !ids.contains(task.task_id.as_str()));
        }
    }

    /// Stops all delegated work in a thread (`Dispatched -> Idle`) and releases all scheduler leases/queues.
    pub fn stop_all(&self, thread_id: &str) -> ThreadChannelState {
        self.scheduler.stop_thread(thread_id);
        let bots = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.entry(thread_id.to_owned()).or_default();
            rec.state = ThreadChannelState::Idle;
            rec.has_substantial_builder_diff = false;
            rec.reviewer_approved = false;
            rec.checks_passed = false;
            rec.review_rounds = 0;
            rec.review_id = None;
            rec.builder_reports.clear();
            rec.builder_starts.clear();
            for task in &mut rec.tasks {
                task.is_builder_root = false;
                task.paused = false;
            }
            for bot in rec.bots.values_mut() {
                bot.state = BotSessionState::Dormant;
                bot.status_label = status_label_for(BotSessionState::Dormant);
                bot.active_task_id = None;
                bot.attempt_id = None;
                bot.attempt_number = None;
                bot.started_at = None;
                bot.ended_at = None;
                bot.workspace = None;
                bot.queue_depth = 0;
                bot.owned_paths.clear();
                bot.active_tool_calls.clear();
            }
            rec.sorted_bots()
        };
        self.emit(thread_id, ThreadChannelState::Idle, bots);
        if let Some(hook) = self.on_stop_all.get() {
            hook(thread_id);
        }
        ThreadChannelState::Idle
    }

    /// Retires every bot session on `thread_id` (`Dormant -> Retired`) when the thread is
    /// archived or deleted, returning `(bot_id, worktree)` pairs for optional worktree cleanup.
    pub fn retire_thread(&self, thread_id: &str) -> Vec<(String, Option<String>)> {
        // Transition any queued/executing/paused sessions to Dormant and release leases before retiring.
        self.scheduler.stop_thread(thread_id);
        let removed = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let removed = threads.remove(thread_id);
            if let Some(ref rec) = removed {
                let mut retired = self
                    .retired_seqs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let entry = retired.entry(thread_id.to_owned()).or_insert(0);
                *entry = (*entry).max(rec.seq);
            }
            removed
        };
        let mut retired = Vec::new();
        if let Some(rec) = removed {
            for (bot_id, bot) in rec.bots {
                let _ = self.scheduler.retire_session(thread_id, &bot_id);
                retired.push((bot_id, bot.worktree));
            }
            self.emit(thread_id, ThreadChannelState::Idle, Vec::new());
            // Remove the temporary entry created by emit while preserving its incremented seq.
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            threads.remove(thread_id);
        }
        self.events.cleanup_thread(thread_id);
        retired
    }
}

fn thread_bots_response(
    thread_id: &str,
    state: ThreadChannelState,
    bots: Vec<DelegatedBotSummary>,
) -> ThreadBotsResponse {
    ThreadBotsResponse {
        goal: None,
        policy: None,
        goal_status: None,
        chief_comms_mode: None,
        effective_chief_comms_mode: None,
        chief_comms_downgrade_reason: None,
        thread_id: thread_id.to_owned(),
        state,
        bots,
    }
}
