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
mod delegate;
mod drain;
mod goals;
mod observe;
pub(super) mod parallel;
mod planning;
mod prompts;
mod retire;
mod run_ended;
mod session_plan_sync;
mod verification;
mod wake;

#[cfg(test)]
mod tests;

pub(super) use checkout::{BuilderStart, TeamReviewCheckout};
#[cfg(test)]
use prompts::{append_writer_guidance, build_worker_prompt};
pub(super) use verification::VerifiedReview;

use std::collections::{BTreeSet, HashMap};

use orbyn_contracts::{
    CrewBotConfig, CrewBotRole, CrewGlobalSettings, CrewThreadMode, DelegationOrigin,
    PermissionMode, ProjectCrewProfile, ProjectCrewProfileState, Thread, UpdateThread,
};

use super::channel_router::ReviewVerdict;
use super::channel_wake::{ChannelWakeCoordinator, load_wake_coordinator};
use super::profile::ProjectCrewStore;
use crate::agents::permission_modes::{effective, never_asks};
use crate::agents::provider_facts::Unavailable;
use crate::agents::selection::is_default_model_sentinel;
use crate::app::Core;
use crate::error::Result as CoreResult;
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

/// Tracks active child bot runs and persistent `(parent_thread_id, bot_id) -> child_thread_id`
/// sessions so follow-ups reuse the same child thread when engine and checkout match.
#[derive(Default)]
pub(crate) struct ChannelRunRegistry {
    pub active_by_child: HashMap<String, ActiveChannelBotRun>,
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
    /// Verification signals for the current attempt only, keyed by its unique task ID.
    goal_proofs: HashMap<String, goals::GoalProof>,
    /// At most one reminder per distinct goal progress point, also subject to the wake cap.
    goal_reminders: HashMap<String, (String, usize)>,
    goal_ci_rechecks: HashMap<String, (String, usize)>,
}

impl ChannelRunRegistry {
    pub(crate) fn load(store: &Store) -> Self {
        Self {
            wake: load_wake_coordinator(store),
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

    /// Attempts to steer an actively executing channel bot turn on `parent_thread_id` matching
    /// `target_bot` (by id or case-insensitive name), returning `Ok(Some(bot_id))` when
    /// delivered live or `Ok(None)` when no active run can take live input.
    pub(crate) fn try_steer_channel_bot(
        &self,
        parent_thread_id: &str,
        target_bot: &str,
        text: &str,
    ) -> CoreResult<Option<String>> {
        self.crew
            .bot_drain
            .allow_goal_task(parent_thread_id, None)?;
        let target = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child
                .iter()
                .find_map(|(child_thread_id, run)| {
                    let target_compact: String = target_bot
                        .split_whitespace()
                        .collect::<String>()
                        .to_ascii_lowercase();
                    let name_compact: String = run
                        .bot_name
                        .split_whitespace()
                        .collect::<String>()
                        .to_ascii_lowercase();
                    if run.parent_thread_id == parent_thread_id
                        && (run.bot_id.eq_ignore_ascii_case(target_bot)
                            || run.bot_name.eq_ignore_ascii_case(target_bot)
                            || (!target_compact.is_empty() && name_compact == target_compact))
                    {
                        Some((child_thread_id.clone(), run.bot_id.clone()))
                    } else {
                        None
                    }
                })
        };
        let Some((worker_thread_id, bot_id)) = target else {
            return Ok(None);
        };
        if self
            .runs
            .steer_live(&worker_thread_id, text, "user", |_| {})?
        {
            Ok(Some(bot_id))
        } else {
            Ok(None)
        }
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
