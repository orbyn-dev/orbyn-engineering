//! Live execution bridge between Region B/D (`ThreadChannelService` / `BotDrainScheduler`),
//! Chief of Staff coordinator instructions, the `crew_delegate` MCP tool, and `RunManager`.
//!
//! Enforces:
//! - `StrictDepthOne`: `max_depth = 1` across both formal `crew_start` workers and channel bots
//! - `NoSilentModelSwap`: never substitutes a different provider/model when a bot's configured
//!   provider is unavailable, disabled, or missing
//! - `NoSidebarSpam`: child bot threads are tracked in `ChannelRunRegistry` and outcomes are
//!   surfaced back onto `parent_thread_id` (`crew.bot_result` + assistant message + SSE)

mod checkout;
pub(crate) mod checkpoint;
pub(crate) mod context_restore;
mod delegate;
pub(crate) use delegate::CrewDelegateOptions;
mod drain;
mod goals;
mod observe;
pub(super) mod parallel;
mod planning;
mod planning_context;
mod prompts;
pub(crate) mod restore;
mod retire;
mod run_ended;
mod session_plan_sync;
mod verification;
mod wake;
pub(crate) mod wake_observation;
pub(crate) mod worker_brief;

#[cfg(test)]
mod tests;

pub(super) use checkout::{BuilderStart, TeamReviewCheckout};
#[cfg(test)]
use prompts::{append_writer_guidance, build_worker_prompt};
pub(super) use verification::VerifiedReview;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use orbyn_contracts::{
    CrewBotConfig, CrewBotRole, CrewExecutionPolicy, CrewGlobalSettings, CrewThreadMode,
    DelegationOrigin, PermissionMode, ProjectCrewProfile, ProjectCrewProfileState, Thread,
    UpdateThread,
};

use super::channel_router::ReviewVerdict;
use super::channel_wake::{ChannelWakeCoordinator, load_wake_coordinator};
use super::profile::ProjectCrewStore;
use crate::agents::permission_modes::{effective, never_asks};
use crate::agents::provider_facts::Unavailable;
use crate::agents::selection::is_default_model_sentinel;
use crate::app::Core;
use crate::store::Store;

/// True when `bot` represents the parent Chief of Staff coordinator entry stored in `roster`
/// for settings/model configuration rather than a spawnable specialist worker bot.
pub(crate) fn is_chief_bot(bot: &CrewBotConfig) -> bool {
    bot.id.eq_ignore_ascii_case("chief")
}

/// Live state for one currently executing channel-delegated Crew bot run.
#[derive(Clone, Debug)]
pub(crate) struct ActiveChannelBotRun {
    pub parent_thread_id: String,
    pub project_id: String,
    pub bot_id: String,
    pub bot_name: String,
    pub role: CrewBotRole,
    pub worktree_isolated: bool,
    pub task_id: String,
    pub depth: u8,
    pub origin: DelegationOrigin,
    pub batch_run_id: Option<String>,
    /// Calling `depth = 0` Task Lead bot's child thread ID when `origin` is `DelegationOrigin::Bot`.
    pub caller_thread_id: Option<String>,
    pub worktree: Option<String>,
    pub owned_paths: Vec<String>,
    pub engine: String,
    pub reports_subagents: bool,
    pub native_subagents: crate::crew::flow::helpers::NativeSubagentTracker,
    pub waiting_approval: bool,
    /// Effective execution policy captured at launch: a mid-run profile edit never changes this
    /// run's window behavior.
    pub execution_policy: CrewExecutionPolicy,
    pub turn_budget: u32,
    pub turns_used: u32,
    pub step_count: u32,
    pub turn_budget_hit: bool,
}

/// Core-authored review information stays separate from the bot's run-scoped reply.
enum ReviewGateMeta {
    Required {
        reviewer: String,
        note: String,
    },
    Unverified {
        reviewer: Option<String>,
        note: String,
    },
    Decision(String),
}

impl ReviewGateMeta {
    fn note(&self) -> &str {
        match self {
            Self::Required { note, .. } | Self::Unverified { note, .. } | Self::Decision(note) => {
                note
            }
        }
    }
}

/// Bounded launch snapshot retained when a run ends (or an admission turn-budget pause occurs),
/// so paused/stopped rows can show the launch policy, effective turns and hit flag. Persisted
/// (bounded, keyed by task id) across daemon restarts.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct LastLaunchTurns {
    pub execution_policy: orbyn_contracts::CrewExecutionPolicy,
    pub turn_budget: u32,
    /// Effective window turns: `turns_used + step_count - 1` at run end, or the prior window
    /// count at an admission turn-budget pause.
    pub turns_used: u32,
    pub turn_budget_hit: bool,
}

const MAX_LAST_LAUNCH_TURNS: usize = 256;

/// Run-ID fence for an active channel bot child thread, kept in a side map on
/// `ChannelRunRegistry` so `crew_channel_run_ended` ignores delayed end callbacks from superseded
/// runs without widening `ActiveChannelBotRun`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActiveChannelRunFence {
    pub task_id: String,
    pub run_id: Option<String>,
}

/// Tracks active child bot runs and persistent `(parent_thread_id, bot_id) -> child_thread_id`
/// sessions so follow-ups reuse the same child thread when engine and checkout match.
#[derive(Default)]
pub(crate) struct ChannelRunRegistry {
    pub active_by_child: HashMap<String, ActiveChannelBotRun>,
    pub active_run_fence_by_child: HashMap<String, ActiveChannelRunFence>,
    pub persistent_child: HashMap<(String, String), String>,
    /// Explicit optional `target_repo` slug per queued `task_id` supplied to `crew_delegate`.
    pub task_target_repo: HashMap<String, String>,
    /// Calling Task Lead bot's child thread ID per queued `depth = 1` helper `task_id`.
    pub helper_caller_by_task: HashMap<String, String>,
    /// Last effective `owned_paths` lease applied to a persistent child bot thread.
    pub last_owned_paths_by_child: HashMap<String, Vec<String>>,
    /// Distinct files provisionally/actually edited per Team-mode Chief-of-Staff `run_id`
    /// (`normalized_path -> active_reservation_count`).
    pub cos_edited_files: HashMap<String, HashMap<String, usize>>,
    pub wake: ChannelWakeCoordinator,
    /// In-memory goal-attempt stall episodes (E1); cleared on progress/human/stop/run end/restart.
    pub stall_episodes: HashMap<String, crate::crew::stall::StallAttemptState>,
    /// Bounded last-launch snapshots keyed by task id; cleared on the next launch, persisted.
    pub(crate) last_launch_turns: HashMap<String, LastLaunchTurns>,
    /// Verification signals for the current attempt only, keyed by its unique task ID.
    goal_proofs: HashMap<String, goals::GoalProof>,
    /// At most one corrective idle reminder per (goal ID, progress key), subject to the wake ceiling.
    goal_idle_rounds: HashMap<String, (String, String)>,
    goal_ci_rechecks: HashMap<String, (String, usize)>,
    /// SQLite-backed persistence for bounded last-launch snapshots across daemon restarts.
    store: Option<Arc<Store>>,
}

impl ChannelRunRegistry {
    /// Registers an active channel bot turn on `child_thread_id` together with an empty run-ID
    /// fence that will be stamped once `RunManager::launch` admits its run.
    pub(crate) fn insert_active_child(
        &mut self,
        child_thread_id: String,
        active: ActiveChannelBotRun,
    ) {
        self.active_run_fence_by_child.insert(
            child_thread_id.clone(),
            ActiveChannelRunFence {
                task_id: active.task_id.clone(),
                run_id: None,
            },
        );
        self.active_by_child.insert(child_thread_id, active);
    }

    /// Removes the active channel bot turn and its run-ID fence for `child_thread_id`.
    pub(crate) fn remove_active_child(
        &mut self,
        child_thread_id: &str,
    ) -> Option<ActiveChannelBotRun> {
        self.active_run_fence_by_child.remove(child_thread_id);
        self.active_by_child.remove(child_thread_id)
    }

    /// Retains one bounded launch snapshot for a task; evicts a deterministic key when full.
    pub(crate) fn retain_last_launch_turns(&mut self, task: &str, snapshot: LastLaunchTurns) {
        if !self.last_launch_turns.contains_key(task)
            && self.last_launch_turns.len() >= MAX_LAST_LAUNCH_TURNS
            && let Some(oldest) = self.last_launch_turns.keys().min().cloned()
        {
            self.last_launch_turns.remove(&oldest);
        }
        self.last_launch_turns.insert(task.to_owned(), snapshot);
        self.persist_last_launch_turns();
    }

    /// Reads the retained launch snapshot for a task, if any.
    pub(crate) fn last_launch_turns(&self, task: &str) -> Option<LastLaunchTurns> {
        self.last_launch_turns.get(task).cloned()
    }

    /// Clears a retained snapshot when a new launch starts for the same task.
    pub(crate) fn clear_last_launch_turns(&mut self, task: &str) {
        self.last_launch_turns.remove(task);
        self.persist_last_launch_turns();
    }

    fn persist_last_launch_turns(&self) {
        let Some(store) = &self.store else { return };
        let snapshot: std::collections::BTreeMap<&String, &LastLaunchTurns> =
            self.last_launch_turns.iter().collect();
        if snapshot.is_empty() {
            if let Err(error) = store.save_crew_channel_last_launch(None) {
                tracing::warn!(%error, "could not clear persisted crew channel launch snapshots");
            }
            return;
        }
        match serde_json::to_string(&snapshot) {
            Ok(encoded) => {
                if let Err(error) = store.save_crew_channel_last_launch(Some(&encoded)) {
                    tracing::warn!(%error, "could not persist crew channel launch snapshots");
                }
            }
            Err(error) => {
                tracing::warn!(%error, "could not serialize crew channel launch snapshots")
            }
        }
    }

    /// Drops a goal attempt's verification proof when a stall pause settles it without run end.
    pub(crate) fn clear_goal_proof(&mut self, task: &str) {
        self.goal_proofs.remove(task);
    }

    /// Returns the active goal step kind (`"work"`, `"check"`, `"review"`) for `task`, if any.
    pub(in crate::crew) fn goal_step_kind(&self, task: &str) -> Option<&str> {
        self.goal_proofs.get(task).map(|p| p.kind())
    }

    pub(crate) fn load(store: &Arc<Store>) -> Self {
        let mut last_launch_turns = HashMap::new();
        match store.crew_channel_last_launch() {
            Ok(Some(raw)) => match serde_json::from_str::<
                std::collections::BTreeMap<String, LastLaunchTurns>,
            >(&raw)
            {
                Ok(loaded) => {
                    let mut entries: Vec<(String, LastLaunchTurns)> = loaded.into_iter().collect();
                    entries.sort_by(|a, b| a.0.cmp(&b.0));
                    let skip = entries.len().saturating_sub(MAX_LAST_LAUNCH_TURNS);
                    last_launch_turns.extend(entries.into_iter().skip(skip));
                }
                Err(error) => {
                    tracing::warn!(%error, "ignoring malformed persisted crew channel launch snapshots")
                }
            },
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "could not read persisted crew channel launch snapshots")
            }
        }
        Self {
            wake: load_wake_coordinator(store.as_ref()),
            last_launch_turns,
            store: Some(store.clone()),
            ..Default::default()
        }
    }
}

/// Returns true for strictly read-only Crew bot roles that must never modify repository files.
pub(crate) fn is_read_only_bot_role(role: CrewBotRole) -> bool {
    matches!(role, CrewBotRole::Reviewer | CrewBotRole::Researcher)
}

/// Returns true when a configured roster bot can take delegated code-writing work.
pub(crate) fn is_writer_bot_config(bot: &CrewBotConfig) -> bool {
    !is_read_only_bot_role(bot.role) && (bot.role == CrewBotRole::Builder || bot.worktree_isolated)
}

/// Computes the child bot thread's effective [`PermissionMode`] from its parent thread's
/// saved mode and the bot driver's offered permission modes.
pub(crate) fn inherited_bot_permission_mode(
    parent: &Thread,
    offered_modes: &[PermissionMode],
) -> PermissionMode {
    if never_asks(offered_modes) {
        return PermissionMode::NoApprovals;
    }
    let parent_mode = parent
        .lifecycle
        .as_ref()
        .map_or(PermissionMode::Supervised, |l| l.permission_mode);
    effective(offered_modes, parent_mode)
}

fn unavailable_reason(reason: &Unavailable) -> String {
    match reason {
        Unavailable::NotInstalled => "not installed".to_owned(),
        Unavailable::SignedOut => "signed out".to_owned(),
        Unavailable::SignInUnconfirmed => "sign-in unconfirmed".to_owned(),
        Unavailable::Broken(note) => format!("incompatible version: {note}"),
        Unavailable::StartFailed(note) => format!("launch failed: {note}"),
        Unavailable::Problem(note) => format!("provider problem: {note}"),
    }
}

fn resolve_explicit_model(item_model: Option<&str>, bot_model: &str) -> Option<String> {
    item_model
        .unwrap_or(bot_model)
        .trim()
        .to_owned()
        .pipe_non_default()
}

trait PipeNonDefault {
    fn pipe_non_default(self) -> Option<String>;
}

impl PipeNonDefault for String {
    fn pipe_non_default(self) -> Option<String> {
        if self.is_empty() || is_default_model_sentinel(&self) {
            None
        } else {
            Some(self)
        }
    }
}

fn is_persisted_crew_child_thread(thread: &Thread) -> bool {
    thread
        .lifecycle
        .as_ref()
        .is_some_and(|l| l.relation.as_deref() == Some("subagent"))
        && thread.title.to_ascii_lowercase().starts_with("crew @")
}

impl Core {
    /// Records the admitted `run_id` on an active channel bot's fence before its task is spawned,
    /// so `crew_channel_run_ended` only settles the matching run and ignores delayed end events
    /// from an earlier stopped/cancelled run on the same reusable child thread.
    ///
    /// Refuses runs that are already terminal or belong to another thread, and never overwrites
    /// an already-stamped `Some(_)` fence on the same active task.
    pub(crate) fn note_crew_channel_run_admitted(&self, child_thread_id: &str, run_id: &str) {
        let Ok(run) = self.store.run(run_id) else {
            return;
        };
        if run.thread_id != child_thread_id || run.state.is_terminal() {
            return;
        }
        let mut reg = self
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(active_task_id) = reg
            .active_by_child
            .get(child_thread_id)
            .map(|entry| entry.task_id.as_str())
        else {
            return;
        };
        let active_task_id = active_task_id.to_owned();
        if let Some(fence) = reg.active_run_fence_by_child.get_mut(child_thread_id)
            && fence.task_id == active_task_id
            && fence.run_id.is_none()
        {
            fence.run_id = Some(run_id.to_owned());
        }
    }

    /// Returns true when `thread_id` is an active or persistent child thread owned by a
    /// channel-delegated Crew bot (including persisted `"Crew @<id>"` subagent rows after restart).
    pub(crate) fn is_channel_bot_thread(&self, thread_id: &str) -> bool {
        let in_memory = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child.contains_key(thread_id)
                || reg.persistent_child.values().any(|id| id == thread_id)
        };
        in_memory
            || self
                .store
                .thread(thread_id)
                .ok()
                .is_some_and(|t| is_persisted_crew_child_thread(&t))
    }

    /// Returns true when `thread_id` is a Crew worker thread (either a channel-delegated bot
    /// child thread or a formal `crew_start` worker thread).
    pub(crate) fn is_crew_worker_thread(&self, thread_id: &str) -> bool {
        self.is_channel_bot_thread(thread_id)
            || self
                .store
                .crew_task_for_worker(thread_id)
                .ok()
                .flatten()
                .is_some()
    }

    /// Propagates a parent thread's updated `permission_mode` to any persistent or active
    /// channel bot child threads owned by `parent_thread_id`.
    pub(crate) fn sync_channel_bot_permission_modes(
        &self,
        parent_thread_id: &str,
        parent: &Thread,
        actor: &str,
    ) {
        let child_ids: BTreeSet<String> = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.persistent_child
                .iter()
                .filter(|(k, _)| k.0 == parent_thread_id)
                .map(|(_, v)| v.clone())
                .chain(
                    reg.active_by_child
                        .iter()
                        .filter(|(_, v)| v.parent_thread_id == parent_thread_id)
                        .map(|(k, _)| k.clone()),
                )
                .collect()
        };
        for child_id in child_ids {
            let Ok(child) = self.store.thread(&child_id) else {
                continue;
            };
            let Ok(driver) = self.engines.driver(&child.engine) else {
                continue;
            };
            let desired = inherited_bot_permission_mode(
                parent,
                &driver.descriptor().capabilities.permission_modes,
            );
            if child
                .lifecycle
                .as_ref()
                .is_none_or(|l| l.permission_mode != desired)
            {
                let _ = self.store.update_thread(
                    &child.id,
                    &UpdateThread {
                        permission_mode: Some(desired),
                        ..Default::default()
                    },
                    actor,
                );
            }
        }
    }

    fn active_channel_bot_key(&self, child_thread_id: &str) -> Option<(String, String)> {
        let reg = self
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child
            .get(child_thread_id)
            .map(|entry| (entry.parent_thread_id.clone(), entry.bot_id.clone()))
    }

    fn effective_thread_crew_mode(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        global: &CrewGlobalSettings,
    ) -> CrewThreadMode {
        let parent_id = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child
                .get(thread_id)
                .map(|r| r.parent_thread_id.clone())
                .or_else(|| {
                    reg.persistent_child
                        .iter()
                        .find(|((_, _), child)| child.as_str() == thread_id)
                        .map(|((parent, _), _)| parent.clone())
                })
        };
        let thread_id = parent_id.as_deref().unwrap_or(thread_id);
        self.crew
            .channels
            .thread_mode(thread_id)
            .or_else(|| self.store.crew_thread_mode(thread_id).ok().flatten())
            .or(profile.default_thread_mode)
            .unwrap_or(global.default_thread_mode)
    }

    pub(crate) fn is_solo_thread(&self, thread: &Thread) -> bool {
        if !self.crew_enabled() {
            return false;
        }
        let crew_store = ProjectCrewStore::new(self.store.clone());
        let Ok(profile) = crew_store.profile(&thread.project_id) else {
            return false;
        };
        if profile.state == ProjectCrewProfileState::Unconfigured {
            return self
                .crew
                .channels
                .thread_mode(&thread.id)
                .or_else(|| self.store.crew_thread_mode(&thread.id).ok().flatten())
                == Some(CrewThreadMode::Solo);
        }
        let Ok(global) = crew_store.global_settings() else {
            return false;
        };
        self.effective_thread_crew_mode(&thread.id, &profile, &global) == CrewThreadMode::Solo
    }

    pub(crate) fn ready_team_profile_for_thread(
        &self,
        thread: &Thread,
    ) -> Option<ProjectCrewProfile> {
        if !self.crew_enabled() {
            return None;
        }
        let crew_store = ProjectCrewStore::new(self.store.clone());
        let profile = crew_store.profile(&thread.project_id).ok()?;
        if profile.state != ProjectCrewProfileState::Ready {
            return None;
        }
        let global = crew_store.global_settings().ok()?;
        if self.effective_thread_crew_mode(&thread.id, &profile, &global) == CrewThreadMode::Solo {
            return None;
        }
        Some(profile)
    }

    pub(crate) fn should_hide_legacy_crew_route(&self, thread_id: &str) -> bool {
        if !self.crew_enabled() {
            return false;
        }
        let Ok(thread) = self.store.thread(thread_id) else {
            return false;
        };
        self.ready_team_profile_for_thread(&thread)
            .is_some_and(|p| p.roster.iter().any(|b| b.enabled && !is_chief_bot(b)))
    }

    /// Returns true when `thread` is a Team-mode Project Crew channel parent thread (either
    /// backed by a Ready Team profile or carrying delegated channel bots), so internal
    /// `crew_note` auto-wake runs on it are judged by work rather than failing as "No reply".
    pub(crate) fn is_crew_channel_parent_thread(&self, thread: &Thread) -> bool {
        self.ready_team_profile_for_thread(thread).is_some()
            || !self.crew.channels.thread_bots(&thread.id).bots.is_empty()
    }

    /// Returns the enabled specialist writer bot IDs when `thread` is a Ready Team-mode
    /// Chief-of-Staff parent thread with at least one enabled writer/builder Crew bot.
    /// Returns `None` for Solo mode, non-Ready profiles, subagent/worker/channel-bot threads,
    /// or rosters without an enabled writer bot (escape hatches so users are never deadlocked).
    pub(crate) fn chief_of_staff_writer_bots(&self, thread: &Thread) -> Option<Vec<String>> {
        if !self.crew_enabled() {
            return None;
        }
        if thread
            .lifecycle
            .as_ref()
            .is_some_and(|l| l.relation.as_deref() == Some("subagent"))
            || self.is_crew_worker_thread(&thread.id)
            || self.is_channel_bot_thread(&thread.id)
        {
            return None;
        }
        let profile = self.ready_team_profile_for_thread(thread)?;
        let writers: Vec<String> = profile
            .roster
            .iter()
            .filter(|b| b.enabled && is_writer_bot_config(b))
            .map(|b| b.id.clone())
            .collect();
        (!writers.is_empty()).then_some(writers)
    }
}
