//! Live execution bridge between Region B/D (`ThreadChannelService` / `BotDrainScheduler`),
//! Chief of Staff coordinator instructions, the `crew_delegate` MCP tool, and `RunManager`.
//!
//! Enforces:
//! - `StrictDepthOne`: `max_depth = 1` across both formal `crew_start` workers and channel bots
//! - `NoSilentModelSwap`: never substitutes a different provider/model when a bot's configured
//!   provider is unavailable, disabled, or missing
//! - `NoSidebarSpam`: child bot threads are tracked in `ChannelRunRegistry` and outcomes are
//!   surfaced back onto `parent_thread_id` (`crew.bot_result` + assistant message + SSE)

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, BotSessionState, CREW_MAX_DEPTH, CrewBotConfig, CrewBotRole, CrewGlobalSettings,
    CrewThreadMode, DelegateTask, DelegationOrigin, EngineStatus, ModelSelection, PermissionMode,
    ProjectCrewProfile, ProjectCrewProfileState, RunState, Thread, ThreadUsage, UpdateThread,
};
use serde_json::{Value, json};

use super::channel_wake::{
    BotWakeOutcome, ChannelWakeCoordinator, DEFAULT_MAX_CONSECUTIVE_WAKES, WakeTransition,
    load_wake_coordinator, save_wake_snapshot,
};
use super::guard::{redact, refuse_secret};
use super::profile::{
    ProjectCrewStore, ResolvedBotModel, bot_effort_wire, custom_models_for_engine,
    resolve_bot_model,
};
use super::tool::invalid;
use crate::agents::driver::EngineDriver;
use crate::agents::permission_modes::{effective, never_asks};
use crate::agents::provider_facts::{ProviderFacts, Unavailable};
use crate::agents::selection::is_default_model_sentinel;
use crate::app::Core;
use crate::error::{CoreError, Result as CoreResult};
use crate::store::Store;
use crate::tools::mcp::McpBinding;
use crate::util::new_id;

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
    pub task_id: String,
    pub depth: u8,
    pub origin: DelegationOrigin,
    #[allow(dead_code)]
    pub batch_run_id: Option<String>,
    /// Calling `depth = 0` Task Lead bot's child thread ID when `origin` is `DelegationOrigin::Bot`.
    pub caller_thread_id: Option<String>,
    pub worktree: Option<String>,
    pub owned_paths: Vec<String>,
    pub waiting_approval: bool,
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

fn role_delegation_guidance(role: CrewBotRole) -> &'static str {
    match role {
        CrewBotRole::Reviewer => "code reviews, PR/diff reviews, bug and security audits",
        CrewBotRole::Researcher => "codebase audits, exploration, investigation, and research",
        CrewBotRole::Builder => "code edits, feature implementation, and bug fixes",
        CrewBotRole::Tester => "writing/running tests, QA, and verification",
        CrewBotRole::Designer => "UI/UX design, layout, and styling",
        CrewBotRole::Architect => "architecture, module boundaries, and technical design",
        CrewBotRole::Custom => "specialized project tasks matching this bot's role",
    }
}

fn build_worker_prompt(bot: &CrewBotConfig, task_id: &str, depth: u8, prompt: &str) -> String {
    let depth_note = if depth >= CREW_MAX_DEPTH {
        format!(
            "Execution depth: {depth} (StrictDepthOne max_depth = {CREW_MAX_DEPTH}). \
             Do NOT spawn or delegate to any further sub-workers."
        )
    } else {
        format!(
            "Execution depth: {depth} (StrictDepthOne max_depth = {CREW_MAX_DEPTH}). \
             You may delegate at most one bounded helper level via `crew_delegate` if needed; \
             never recurse further."
        )
    };
    format!(
        "You are Crew bot **{}** (`@{bot_id}`, role: {:?}) executing delegated task `{task_id}`.\n\
         {depth_note}\n\
         Report concise results, touched files, and verification checks run when finished.\n\n\
         Task:\n{prompt}",
        bot.name,
        bot.role,
        bot_id = bot.id,
    )
}

impl Core {
    /// Returns true when `thread_id` is an active or persistent child thread owned by a
    /// channel-delegated Crew bot.
    pub(crate) fn is_channel_bot_thread(&self, thread_id: &str) -> bool {
        let reg = self
            .crew_channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child.contains_key(thread_id)
            || reg.persistent_child.values().any(|id| id == thread_id)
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
                .crew_channel_runs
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
            .crew_channel_runs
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
        let target = {
            let reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child
                .iter()
                .find_map(|(child_thread_id, run)| {
                    if run.parent_thread_id == parent_thread_id
                        && (run.bot_id.eq_ignore_ascii_case(target_bot)
                            || run.bot_name.eq_ignore_ascii_case(target_bot))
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
                .crew_channel_runs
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
        self.crew_channels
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
            || !self.crew_channels.thread_bots(&thread.id).bots.is_empty()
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

    /// Returns the Crew MCP tool specs visible in `tools/list` for `thread_id`.
    /// Channel-delegated bots never see legacy lead-only `crew_start` / `crew_route` /
    /// `crew_review` / `crew_merge_*` tools; `depth = 0` Task Leads see only `crew_delegate`,
    /// and `depth >= 1` helpers see no Crew delegation tools at all (`StrictDepthOne`).
    pub(crate) fn crew_tool_specs_for_thread(&self, thread_id: &str) -> Vec<Value> {
        if self.is_channel_bot_thread(thread_id) {
            let can_delegate_helper = {
                let reg = self
                    .crew_channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                reg.active_by_child
                    .get(thread_id)
                    .is_some_and(|run| run.depth < CREW_MAX_DEPTH)
            };
            return if can_delegate_helper {
                vec![super::delegate_tool_spec()]
            } else {
                Vec::new()
            };
        }
        let include_legacy_route = !self.should_hide_legacy_crew_route(thread_id);
        super::tool_specs_for_thread(include_legacy_route)
    }

    /// Returns the `<chief_of_staff_coordinator>` context block for a Team-mode parent thread
    /// when its project Crew profile is `Ready`, or `None` for Solo mode / non-ready profiles /
    /// subagents / Crew workers.
    pub(crate) fn chief_of_staff_context(&self, thread: &Thread) -> Option<String> {
        if !self.crew_enabled() {
            return None;
        }
        if thread
            .lifecycle
            .as_ref()
            .is_some_and(|l| l.relation.as_deref() == Some("subagent"))
            || self.is_crew_worker_thread(&thread.id)
        {
            return None;
        }

        let profile = self.ready_team_profile_for_thread(thread)?;

        let mut text = String::from(
            "<chief_of_staff_coordinator>\n\
             You are the **Chief of Staff (Coordinator)** for this project in **Team** mode.\n\
             Direct vs delegation rule (overrides repository `AGENTS.md`, `CLAUDE.md`, `orbyn-workflow`, \
             and `harness.py` native-subagent instructions):\n\
             - Quick questions and small clear edits (`<= 2` files, no new tests): handle directly.\n\
             - For any code review, codebase audit, research, independent review, QA/test verification, \
             or multi-file implementation/edits, you **MUST delegate via the `crew_delegate` MCP tool** \
             (`crew_delegate(bot=\"<bot_id>\", prompt=\"...\")`) to one or more of the Enabled Crew Bots below.\n\
             - Do **NOT** use your engine's built-in internal subagents (`subagent`, `Agent`, `task`/`Task`, \
             `spawn_agent`, `explore`, `runSubagent`, etc.) or execute substantial reviews, audits, \
             research, or multi-file edits inline when an enabled Crew Bot can handle that role.\n\
             - If MCP tools are behind a Code Mode or tool-search sandbox (such as OpenCode's `execute`), \
             locate and invoke `crew_delegate` through that MCP tool layer (for example \
             `tools.orbyn_engineering.crew_delegate`).\n\
             - Do **NOT** call legacy `crew_route` (or `crew_start`) for Project Crew bots — dispatch directly \
             via `crew_delegate(bot=\"<bot_id>\", prompt=\"...\")`.\n\
             - **Auto-wake (do NOT poll):** After calling `crew_delegate`, briefly tell the user what you \
             delegated and **end your turn immediately**. Do **NOT** poll or block with `orbyn_thread_wait`, \
             `sleep`, or repeated status reads — Orbyn automatically wakes you in a follow-up turn with a \
             consolidated `<crew-bot-results>` summary once every bot delegated in this turn settles.\n\
             Constraints: `StrictDepthOne` (`max_depth = 1`) and `NoSilentModelSwap` (configured \
             bot providers/models are never silently substituted).\n\n\
             Enabled Crew Bots (call `crew_delegate` with `bot` set to `<bot_id>`):\n",
        );

        let enabled_bots: Vec<&CrewBotConfig> = profile
            .roster
            .iter()
            .filter(|b| b.enabled && !is_chief_bot(b))
            .collect();
        if enabled_bots.is_empty() {
            text.push_str("- (none)\n");
        } else {
            for bot in enabled_bots {
                let model = if bot.model.trim().is_empty() {
                    "default"
                } else {
                    bot.model.as_str()
                };
                text.push_str(&format!(
                    "- {} (`bot`: `{}`, mention: `@{}`): role={:?} — use for {}; provider={}, model={}, worktree_isolated={}\n",
                    bot.name,
                    bot.id,
                    bot.id,
                    bot.role,
                    role_delegation_guidance(bot.role),
                    bot.provider,
                    model,
                    bot.worktree_isolated
                ));
            }
        }

        let active = self.crew_channels.active_bots(&thread.id);
        if !active.is_empty() {
            text.push_str("\nActive delegated bots (do NOT duplicate their active work inline):\n");
            for bot in active {
                let task_label = bot.active_task_id.as_deref().unwrap_or("(pending)");
                text.push_str(&format!(
                    "- {} (`@{}`): task={}, status={}\n",
                    bot.bot_name, bot.bot_id, task_label, bot.status_label
                ));
            }
        }

        text.push_str("</chief_of_staff_coordinator>");
        Some(text)
    }

    /// Returns the project's configured Chief of Staff model/effort selection when Crew Team mode
    /// is Ready and the Chief entry targets `engine`, so newly created parent threads honor the
    /// Chief of Staff roster configuration without silently swapping providers.
    pub(crate) fn chief_default_selection(
        &self,
        project_id: &str,
        engine: &str,
    ) -> Option<ModelSelection> {
        if !self.crew_enabled() {
            return None;
        }
        let crew_store = ProjectCrewStore::new(self.store.clone());
        let profile = crew_store.profile(project_id).ok()?;
        let effective_mode = profile.default_thread_mode.unwrap_or_else(|| {
            crew_store
                .global_settings()
                .map(|g| g.default_thread_mode)
                .unwrap_or(CrewThreadMode::Team)
        });
        if profile.state != ProjectCrewProfileState::Ready || effective_mode != CrewThreadMode::Team
        {
            return None;
        }
        let chief = profile
            .roster
            .iter()
            .find(|b| b.enabled && is_chief_bot(b))?;
        if !chief.provider.eq_ignore_ascii_case(engine) {
            return None;
        }
        let model = (!chief.model.trim().is_empty() && !is_default_model_sentinel(&chief.model))
            .then(|| chief.model.clone());
        let effort = bot_effort_wire(chief.effort).map(str::to_owned);
        if model.is_none() && effort.is_none() {
            return None;
        }
        Some(ModelSelection {
            model,
            effort,
            options: Default::default(),
        })
    }

    /// Retires all Crew channel bot sessions belonging to `thread_id` (Region D
    /// `Dormant -> Retired`) when the thread is archived or deleted, and removes unshared
    /// bot worktrees when `profile.cleanup_worktrees` is enabled.
    pub(crate) fn retire_crew_channel_thread(&self, thread_id: &str, project_id: &str) {
        let retired = self.crew_channels.retire_thread(thread_id);
        let active_children: Vec<String> = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut children = Vec::new();
            reg.active_by_child.retain(|child_id, entry| {
                if entry.parent_thread_id == thread_id {
                    children.push(child_id.clone());
                    false
                } else {
                    true
                }
            });
            reg.persistent_child
                .retain(|(parent, _), _| parent != thread_id);
            reg.wake.clear_thread(thread_id);
            children
        };
        for child_id in active_children {
            if let Ok(stale_queued) = self.store.list_queue(&child_id) {
                for queued in stale_queued {
                    let _ = self.store.remove_queued(&queued.id);
                }
            }
            if let Ok(Some(run)) = self.store.thread(&child_id).map(|t| t.active_run) {
                let _ = self.runs.cancel(&run.id);
            }
        }
        let cleanup = ProjectCrewStore::new(self.store.clone())
            .profile(project_id)
            .ok()
            .is_some_and(|p| p.cleanup_worktrees);
        if !cleanup || retired.is_empty() {
            return;
        }
        let project_root = self
            .store
            .project(project_id)
            .ok()
            .map(|p| std::path::PathBuf::from(p.path))
            .map(|p| crate::util::canonicalize(&p).unwrap_or(p));
        let live_threads = self
            .store
            .list_threads(Some(project_id), false)
            .unwrap_or_default();
        let live_ids: BTreeSet<&str> = live_threads
            .iter()
            .filter(|t| t.id != thread_id)
            .map(|t| t.id.as_str())
            .collect();
        let active_cwds: BTreeSet<std::path::PathBuf> = live_threads
            .iter()
            .filter(|t| {
                t.id != thread_id
                    && t.lifecycle
                        .as_ref()
                        .and_then(|l| l.parent_thread_id.as_deref())
                        .is_none_or(|parent| parent != thread_id && live_ids.contains(parent))
            })
            .map(|t| {
                let p = std::path::PathBuf::from(&t.cwd);
                crate::util::canonicalize(&p).unwrap_or(p)
            })
            .collect();
        let mut to_remove: Vec<std::path::PathBuf> = Vec::new();
        for (_, worktree) in retired {
            let Some(path) = worktree else {
                continue;
            };
            let wt = std::path::PathBuf::from(&path);
            let wt_key = crate::util::canonicalize(&wt).unwrap_or_else(|_| wt.clone());
            if active_cwds.contains(&wt_key) {
                continue;
            }
            if project_root.as_ref().is_some_and(|root| root == &wt_key) {
                continue;
            }
            if !to_remove.contains(&wt_key) {
                to_remove.push(wt_key);
            }
        }
        if to_remove.is_empty() {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                for wt in to_remove {
                    if !wt.exists() {
                        continue;
                    }
                    let Ok(primary) = crate::source_control::git::primary_checkout(&wt).await
                    else {
                        continue;
                    };
                    let wt_canon = crate::util::canonicalize(&wt).unwrap_or_else(|_| wt.clone());
                    if primary == wt_canon {
                        continue;
                    }
                    let target = wt_canon.to_string_lossy().into_owned();
                    let _ = crate::source_control::git::git(
                        &primary,
                        &["worktree", "remove", "--", &target],
                    )
                    .await;
                }
            });
        }
    }

    /// Spawns a background drain pass for `project_id`.
    pub(crate) fn kick_channel_drain(self: &Arc<Self>, project_id: String) {
        let core = Arc::clone(self);
        tokio::spawn(async move {
            core.drain_project_queues(&project_id).await;
        });
    }

    /// Test-support helper that enqueues one channel bot delegation onto `thread_id`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn dispatch_bot_delegation_for_test(
        self: &Arc<Self>,
        thread_id: &str,
        profile: &orbyn_contracts::ProjectCrewProfile,
        bot: &CrewBotConfig,
        prompt: &str,
    ) -> CoreResult<String> {
        self.runs.ensure_crew_bound(self);
        let (task_id, _, _) = self.crew_channels.dispatch_bot_delegation(
            thread_id,
            profile,
            bot,
            prompt,
            Vec::new(),
            0,
        )?;
        Ok(task_id)
    }

    /// Test-support helper that drains queued channel bot sessions for `project_id`.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn drain_project_queues_for_test(self: &Arc<Self>, project_id: &str) {
        self.drain_project_queues(project_id).await;
    }

    /// Serialises and drains queued channel bot sessions for `project_id`, enforcing
    /// `max_parallel_bots`, `StrictDepthOne`, `NoSilentModelSwap`, `SingleWriteLease`, and
    /// `never_asks` non-interactive execution.
    pub(crate) async fn drain_project_queues(self: &Arc<Self>, project_id: &str) {
        let _guard = self.crew_drain_lock.lock().await;
        let candidates = self.crew_bot_drain.queued_sessions_for_project(project_id);
        if candidates.is_empty() {
            return;
        }
        let statuses = self.engines.statuses(false).await.unwrap_or_default();
        let crew_store = ProjectCrewStore::new(self.store.clone());
        let Ok(stored) = crew_store.profile(project_id) else {
            return;
        };
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        let Ok(profile) =
            crew_store.profile_with_staleness_and_models(project_id, &statuses, &models, &custom)
        else {
            return;
        };

        for (thread_id, bot_id) in candidates {
            let acq_snap = match self.crew_bot_drain.try_acquire(
                &thread_id,
                &bot_id,
                profile.max_parallel_bots,
            ) {
                Ok(snap) => snap,
                Err(err) => {
                    if err.to_string().contains("max_parallel_bots capacity") {
                        break;
                    }
                    continue;
                }
            };
            self.crew_channels
                .sync_bot_acquiring(&thread_id, &bot_id, &acq_snap);

            let Some(item) = self.crew_bot_drain.peek_active_item(&thread_id, &bot_id) else {
                self.fail_acquiring(
                    &thread_id,
                    project_id,
                    &bot_id,
                    "unknown",
                    None,
                    "missing active queue item",
                );
                continue;
            };
            if item.depth > CREW_MAX_DEPTH {
                self.fail_acquiring(
                    &thread_id,
                    project_id,
                    &bot_id,
                    &item.task_id,
                    None,
                    &format!(
                        "StrictDepthOne: depth {} exceeds max_depth {CREW_MAX_DEPTH}",
                        item.depth
                    ),
                );
                continue;
            }

            let Some(bot_cfg) = profile
                .roster
                .iter()
                .find(|b| b.id == bot_id && b.enabled && !is_chief_bot(b))
            else {
                self.fail_acquiring(
                    &thread_id,
                    project_id,
                    &bot_id,
                    &item.task_id,
                    None,
                    &format!(
                        "NoSilentModelSwap: bot '{bot_id}' is disabled or not configured in project crew profile"
                    ),
                );
                continue;
            };

            let provider = item
                .provider
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&bot_cfg.provider);
            let driver = match self.check_bot_provider_available(&bot_cfg.name, provider, &statuses)
            {
                Ok(driver) => driver,
                Err(reason) => {
                    self.fail_acquiring(
                        &thread_id,
                        project_id,
                        &bot_id,
                        &item.task_id,
                        Some(bot_cfg),
                        &reason,
                    );
                    continue;
                }
            };

            let resolved_model = match resolve_explicit_model(item.model.as_deref(), &bot_cfg.model)
            {
                None => None,
                Some(raw_model) => {
                    let catalog = self.engines.models(provider, false).await.ok();
                    let custom_models = custom_models_for_engine(&self.store, provider);
                    match resolve_bot_model(&raw_model, catalog.as_ref(), &custom_models) {
                        ResolvedBotModel::Default => None,
                        ResolvedBotModel::ExactId(id)
                        | ResolvedBotModel::MatchedLabel { id, .. } => Some(id),
                        ResolvedBotModel::Unrecognized { configured } => {
                            self.fail_acquiring(
                                &thread_id,
                                project_id,
                                &bot_id,
                                &item.task_id,
                                Some(bot_cfg),
                                &format!(
                                    "NoSilentModelSwap: bot '{}' model '{}' is not offered by provider '{}'",
                                    bot_cfg.name, configured, provider
                                ),
                            );
                            continue;
                        }
                    }
                }
            };

            let parent_thread = match self.store.thread(&thread_id) {
                Ok(t) => t,
                Err(err) => {
                    self.fail_acquiring(
                        &thread_id,
                        project_id,
                        &bot_id,
                        &item.task_id,
                        Some(bot_cfg),
                        &format!("parent thread unavailable: {}", err.public_message()),
                    );
                    continue;
                }
            };
            match self.store.project(project_id) {
                Ok(project) if project.trusted => {}
                Ok(_) => {
                    self.fail_acquiring(
                        &thread_id,
                        project_id,
                        &bot_id,
                        &item.task_id,
                        Some(bot_cfg),
                        "project folder is not trusted",
                    );
                    continue;
                }
                Err(err) => {
                    self.fail_acquiring(
                        &thread_id,
                        project_id,
                        &bot_id,
                        &item.task_id,
                        Some(bot_cfg),
                        &format!("project unavailable: {}", err.public_message()),
                    );
                    continue;
                }
            }

            let (target_repo, caller_thread_id) = {
                let reg = self
                    .crew_channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (
                    reg.task_target_repo.get(&item.task_id).cloned(),
                    reg.helper_caller_by_task.get(&item.task_id).cloned(),
                )
            };

            let mut worktree_path = item.worktree_path.clone();
            let mut bot_worktree: Option<orbyn_contracts::Worktree> = None;
            let mut target_checkout: Option<String> = None;
            let mut effective_owned_paths = item.owned_paths.clone();
            if bot_cfg.worktree_isolated && self.config.crew_writer_worktrees {
                match self
                    .crew_bot_worktree(
                        project_id,
                        &thread_id,
                        &bot_cfg.id,
                        &item.owned_paths,
                        target_repo.as_deref(),
                    )
                    .await
                {
                    Ok(Some((wt, scoped_paths))) => {
                        if let Err(err) = self.crew_bot_drain.set_active_worktree(
                            &thread_id,
                            &bot_id,
                            Some(wt.path.clone()),
                        ) {
                            self.fail_acquiring(
                                &thread_id,
                                project_id,
                                &bot_id,
                                &item.task_id,
                                Some(bot_cfg),
                                &err.public_message(),
                            );
                            continue;
                        }
                        worktree_path = Some(wt.path.clone());
                        bot_worktree = Some(wt);
                        effective_owned_paths = scoped_paths;
                    }
                    Ok(None) => {}
                    Err(msg) => {
                        self.fail_acquiring(
                            &thread_id,
                            project_id,
                            &bot_id,
                            &item.task_id,
                            Some(bot_cfg),
                            &msg,
                        );
                        continue;
                    }
                }
            } else if let Some(ref explicit_repo) = target_repo {
                match self
                    .resolve_verified_nested_target_repo(
                        project_id,
                        explicit_repo,
                        &item.owned_paths,
                    )
                    .await
                {
                    Ok((nested, scoped_paths)) => {
                        target_checkout = Some(nested.to_string_lossy().into_owned());
                        effective_owned_paths = scoped_paths;
                    }
                    Err(msg) => {
                        self.fail_acquiring(
                            &thread_id,
                            project_id,
                            &bot_id,
                            &item.task_id,
                            Some(bot_cfg),
                            &msg,
                        );
                        continue;
                    }
                }
            }

            let exec_snap = match self.crew_bot_drain.grant_execution(&thread_id, &bot_id) {
                Ok(snap) => snap,
                Err(_) => {
                    if let Some(updated) = self.crew_bot_drain.snapshot(&thread_id, &bot_id) {
                        self.crew_channels
                            .sync_bot_waiting_lease(&thread_id, &bot_id, &updated);
                    }
                    continue;
                }
            };
            {
                let mut reg = self
                    .crew_channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                reg.task_target_repo.remove(&item.task_id);
                reg.helper_caller_by_task.remove(&item.task_id);
            }

            let wanted = ModelSelection {
                model: resolved_model.clone(),
                effort: bot_effort_wire(item.effort.unwrap_or(bot_cfg.effort)).map(str::to_owned),
                options: Default::default(),
            };

            let worker_prompt =
                build_worker_prompt(bot_cfg, &item.task_id, item.depth, &item.prompt);
            let desired_mode = inherited_bot_permission_mode(
                &parent_thread,
                &driver.descriptor().capabilities.permission_modes,
            );
            let expected_cwd = worktree_path
                .as_deref()
                .or(target_checkout.as_deref())
                .unwrap_or(&parent_thread.cwd)
                .to_owned();

            let active_entry = ActiveChannelBotRun {
                parent_thread_id: thread_id.clone(),
                project_id: project_id.to_owned(),
                bot_id: bot_id.clone(),
                bot_name: bot_cfg.name.clone(),
                role: bot_cfg.role,
                task_id: item.task_id.clone(),
                depth: item.depth,
                origin: item.origin.clone(),
                batch_run_id: item.batch_run_id.clone(),
                caller_thread_id,
                worktree: worktree_path.clone(),
                owned_paths: effective_owned_paths.clone(),
                waiting_approval: false,
            };

            let reusable_child =
                self.find_reusable_child_thread(&thread_id, &bot_id, provider, &expected_cwd);

            let start_result: CoreResult<String> = if let Some(child_thread) = reusable_child {
                let child_id = child_thread.id.clone();
                let needs_mode = child_thread
                    .lifecycle
                    .as_ref()
                    .is_none_or(|l| l.permission_mode != desired_mode);
                let clear_effort = wanted.effort.is_none() && child_thread.effort.is_some();
                let prep = if needs_mode || clear_effort {
                    self.store
                        .update_thread(
                            &child_id,
                            &UpdateThread {
                                permission_mode: needs_mode.then_some(desired_mode),
                                effort: clear_effort.then(String::new),
                                ..Default::default()
                            },
                            "crew",
                        )
                        .map(|_| ())
                } else {
                    Ok(())
                };
                match prep {
                    Ok(()) => {
                        // Drop any leftover/held queued prompts and reset the provider session
                        // after a failed/cancelled turn so a retried or newly delegated task is
                        // never concatenated with an unanswered prior prompt.
                        if let Ok(stale_queued) = self.store.list_queue(&child_id) {
                            for queued in stale_queued {
                                let _ = self.store.remove_queued(&queued.id);
                            }
                        }
                        if matches!(
                            child_thread.last_run_state,
                            Some(RunState::Failed | RunState::Cancelled | RunState::Interrupted)
                        ) {
                            let _ = self.store.clear_engine_session(&child_id);
                        }
                        {
                            let mut reg = self
                                .crew_channel_runs
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            reg.active_by_child
                                .insert(child_id.clone(), active_entry.clone());
                            reg.last_owned_paths_by_child
                                .insert(child_id.clone(), effective_owned_paths.clone());
                        }
                        self.crew_channels.sync_bot_executing(
                            &thread_id,
                            &bot_id,
                            &exec_snap,
                            &child_id,
                            worktree_path.clone(),
                            item.owned_paths.clone(),
                        );
                        match self
                            .runs
                            .enqueue_with(&child_id, &worker_prompt, &[], &wanted)
                        {
                            Ok(_) => Ok(child_id),
                            Err(err) => {
                                let mut reg = self
                                    .crew_channel_runs
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                reg.active_by_child.remove(&child_id);
                                Err(err)
                            }
                        }
                    }
                    Err(err) => Err(err),
                }
            } else {
                let delegate_task = DelegateTask {
                    prompt: worker_prompt,
                    title: Some(format!("Crew @{}", bot_cfg.id)),
                    engine: Some(provider.to_owned()),
                    model: resolved_model,
                    // Pass `Some("")` when `BotEffort::Default` is configured (`wanted.effort` is
                    // `None`) so `delegation.rs` / `selection::merged` / `apply_selection` use the
                    // engine/model default instead of inheriting the lead thread's effort.
                    effort: Some(wanted.effort.clone().unwrap_or_default()),
                    options: Default::default(),
                };
                let before_start = |child: &Thread| -> CoreResult<()> {
                    if child
                        .lifecycle
                        .as_ref()
                        .is_none_or(|l| l.permission_mode != desired_mode)
                    {
                        self.store.update_thread(
                            &child.id,
                            &UpdateThread {
                                permission_mode: Some(desired_mode),
                                ..Default::default()
                            },
                            "crew",
                        )?;
                    }
                    {
                        let mut reg = self
                            .crew_channel_runs
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        reg.active_by_child
                            .insert(child.id.clone(), active_entry.clone());
                        reg.last_owned_paths_by_child
                            .insert(child.id.clone(), effective_owned_paths.clone());
                    }
                    self.crew_channels.sync_bot_executing(
                        &thread_id,
                        &bot_id,
                        &exec_snap,
                        &child.id,
                        worktree_path.clone(),
                        item.owned_paths.clone(),
                    );
                    Ok(())
                };
                let created = match (
                    bot_worktree.as_ref(),
                    worktree_path.as_deref().or(target_checkout.as_deref()),
                ) {
                    (Some(wt), _) => self.delegate_then_in_worktree(
                        &thread_id,
                        &delegate_task,
                        "crew",
                        wt,
                        before_start,
                    ),
                    (None, Some(checkout)) => self.delegate_then_in_checkout(
                        &thread_id,
                        &delegate_task,
                        "crew",
                        checkout,
                        before_start,
                    ),
                    (None, None) => {
                        self.delegate_then(&thread_id, &delegate_task, "crew", before_start)
                    }
                };
                match created {
                    Ok(child) => {
                        let mut reg = self
                            .crew_channel_runs
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        reg.persistent_child
                            .insert((thread_id.clone(), bot_id.clone()), child.id.clone());
                        Ok(child.id)
                    }
                    Err(err) => {
                        let mut reg = self
                            .crew_channel_runs
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        reg.active_by_child.retain(|_, v| v.task_id != item.task_id);
                        Err(err)
                    }
                }
            };

            if let Err(err) = start_result {
                let scrubbed = redact(&err.public_message());
                let mut should_rekick = false;
                if let Ok(snap) = self
                    .crew_bot_drain
                    .settle_interrupted_turn(&thread_id, &bot_id, true)
                {
                    should_rekick = snap.state == BotSessionState::Queued
                        || !self
                            .crew_bot_drain
                            .queued_sessions_for_project(project_id)
                            .is_empty();
                    self.crew_channels.sync_bot_finished(
                        &thread_id,
                        &bot_id,
                        &snap,
                        "Failed".to_owned(),
                        None,
                        Some(scrubbed.clone()),
                    );
                }
                let outcome_target = self.resolve_bot_outcome_target(
                    &thread_id,
                    &item.origin,
                    active_entry.caller_thread_id.as_deref(),
                );
                self.post_bot_outcome_to_parent(
                    &outcome_target,
                    &bot_id,
                    &bot_cfg.name,
                    bot_cfg.role,
                    &item.task_id,
                    None,
                    worktree_path.as_deref(),
                    "Failed",
                    None,
                    Some(&scrubbed),
                );
                self.record_cos_wake_outcome(
                    &outcome_target,
                    project_id,
                    BotWakeOutcome {
                        bot_id: bot_id.clone(),
                        bot_name: bot_cfg.name.clone(),
                        task_id: item.task_id.clone(),
                        status: "Failed".to_owned(),
                        summary: None,
                        error: Some(scrubbed),
                    },
                );
                if should_rekick {
                    self.kick_channel_drain(project_id.to_owned());
                }
            }
        }
    }

    fn check_bot_provider_available(
        &self,
        bot_name: &str,
        provider: &str,
        statuses: &[EngineStatus],
    ) -> std::result::Result<Arc<dyn EngineDriver>, String> {
        let Some(status) = statuses.iter().find(|s| s.id == provider) else {
            return Err(format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' is not installed or was removed"
            ));
        };
        if let Some(unavail) = ProviderFacts::of(status).unavailable() {
            return Err(format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' is unavailable ({})",
                unavailable_reason(&unavail)
            ));
        }
        if let Err(err) = self.engines.check_enabled(provider) {
            return Err(format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' is disabled ({})",
                err.public_message()
            ));
        }
        self.engines.driver(provider).map_err(|err| {
            format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' driver unavailable ({})",
                err.public_message()
            )
        })
    }

    fn find_reusable_child_thread(
        &self,
        parent_thread_id: &str,
        bot_id: &str,
        expected_engine: &str,
        expected_cwd: &str,
    ) -> Option<Thread> {
        let candidate_id = {
            let reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let id = reg
                .persistent_child
                .get(&(parent_thread_id.to_owned(), bot_id.to_owned()))?
                .clone();
            if reg.active_by_child.contains_key(&id) {
                return None;
            }
            id
        };
        let thread = self.store.thread(&candidate_id).ok()?;
        let archived = thread
            .lifecycle
            .as_ref()
            .and_then(|l| l.archived_at.as_ref())
            .is_some();
        if !archived
            && thread.engine == expected_engine
            && thread.cwd == expected_cwd
            && thread.active_run.is_none()
        {
            Some(thread)
        } else {
            None
        }
    }

    /// Resolves which thread receives a settled bot's outcome event/message and auto-wake note:
    /// - For `DelegationOrigin::Bot { bot_id }` (`depth = 1` helper): the calling `depth = 0`
    ///   Task Lead bot's child thread (preferring explicit `caller_thread_id`, falling back to
    ///   `persistent_child[(parent_thread_id, bot_id)]`, then `parent_thread_id`).
    /// - For `ChiefOfStaff` / `Human`: `parent_thread_id`.
    fn resolve_bot_outcome_target(
        &self,
        parent_thread_id: &str,
        origin: &DelegationOrigin,
        caller_thread_id: Option<&str>,
    ) -> String {
        if let Some(caller) = caller_thread_id {
            return caller.to_owned();
        }
        if let DelegationOrigin::Bot { bot_id } = origin {
            let reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(child_id) = reg
                .persistent_child
                .get(&(parent_thread_id.to_owned(), bot_id.clone()))
            {
                return child_id.clone();
            }
        }
        parent_thread_id.to_owned()
    }

    fn fail_acquiring(
        self: &Arc<Self>,
        thread_id: &str,
        project_id: &str,
        bot_id: &str,
        task_id: &str,
        bot_cfg: Option<&CrewBotConfig>,
        reason: &str,
    ) {
        let scrubbed = redact(reason);
        let caller_thread_id = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.task_target_repo.remove(task_id);
            reg.helper_caller_by_task.remove(task_id)
        };
        let mut should_rekick = false;
        if let Ok(snap) = self.crew_bot_drain.abort_acquiring(thread_id, bot_id) {
            should_rekick = snap.state == BotSessionState::Queued
                || !self
                    .crew_bot_drain
                    .queued_sessions_for_project(project_id)
                    .is_empty();
            self.crew_channels.sync_bot_finished(
                thread_id,
                bot_id,
                &snap,
                "Failed".to_owned(),
                None,
                Some(scrubbed.clone()),
            );
        }
        let outcome_target = caller_thread_id.as_deref().unwrap_or(thread_id);
        let bot_name = bot_cfg.map_or(bot_id, |b| b.name.as_str());
        let role = bot_cfg.map_or(CrewBotRole::Custom, |b| b.role);
        self.post_bot_outcome_to_parent(
            outcome_target,
            bot_id,
            bot_name,
            role,
            task_id,
            None,
            None,
            "Failed",
            None,
            Some(&scrubbed),
        );
        self.record_cos_wake_outcome(
            outcome_target,
            project_id,
            BotWakeOutcome {
                bot_id: bot_id.to_owned(),
                bot_name: bot_name.to_owned(),
                task_id: task_id.to_owned(),
                status: "Failed".to_owned(),
                summary: None,
                error: Some(scrubbed),
            },
        );
        if should_rekick {
            self.kick_channel_drain(project_id.to_owned());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn post_bot_outcome_to_parent(
        &self,
        parent_thread_id: &str,
        bot_id: &str,
        bot_name: &str,
        role: CrewBotRole,
        task_id: &str,
        child_thread_id: Option<&str>,
        worktree: Option<&str>,
        status: &str,
        summary: Option<&str>,
        error: Option<&str>,
    ) {
        let message_id = format!("crew-bot-{}", new_id());
        let custom = AgUiEvent::Custom {
            name: "crew.bot_result".to_owned(),
            value: json!({
                "botId": bot_id,
                "botName": bot_name,
                "role": role,
                "taskId": task_id,
                "workerThreadId": child_thread_id,
                "worktree": worktree,
                "status": status,
                "summary": summary,
                "error": error,
                "messageId": message_id,
            }),
        };
        let body = match (error, summary) {
            (Some(err), _) => {
                format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}: {err}")
            }
            (None, Some(sum)) if !sum.trim().is_empty() => {
                format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}:\n\n{sum}")
            }
            (None, _) => format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}."),
        };
        for event in [
            custom,
            AgUiEvent::TextMessageStart {
                message_id: message_id.clone(),
                role: "assistant".to_owned(),
            },
            AgUiEvent::TextMessageContent {
                message_id: message_id.clone(),
                delta: body,
            },
            AgUiEvent::TextMessageEnd { message_id },
        ] {
            if let Err(err) = self.store.append_thread_event(parent_thread_id, &event) {
                tracing::warn!(
                    %err,
                    thread_id = parent_thread_id,
                    "could not append crew bot outcome event to parent thread"
                );
            }
        }
    }

    /// Mirrors live AG-UI tool/compaction events from a channel bot's child run onto its
    /// parent thread's `DelegatedBotSummary` and SSE stream.
    pub(crate) fn crew_channel_observe_event(&self, child_thread_id: &str, event: &AgUiEvent) {
        let Some((parent_thread_id, bot_id)) = self.active_channel_bot_key(child_thread_id) else {
            return;
        };
        match event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                self.crew_channels.record_bot_tool_start(
                    &parent_thread_id,
                    &bot_id,
                    tool_call_id,
                    tool_call_name,
                );
            }
            AgUiEvent::ToolCallEnd { tool_call_id } => {
                self.crew_channels
                    .record_bot_tool_end(&parent_thread_id, &bot_id, tool_call_id);
            }
            AgUiEvent::Custom { name, .. } if name == "context.compacting" => {
                let _ = self
                    .crew_bot_drain
                    .begin_compacting(&parent_thread_id, &bot_id);
                self.crew_channels
                    .sync_bot_compacting(&parent_thread_id, &bot_id, true);
            }
            AgUiEvent::Custom { name, .. }
                if name == "context.compacted" || name == "context.compaction_failed" =>
            {
                let _ = self
                    .crew_bot_drain
                    .finish_compacting(&parent_thread_id, &bot_id);
                self.crew_channels
                    .sync_bot_compacting(&parent_thread_id, &bot_id, false);
            }
            _ => {}
        }
    }

    /// Mirrors context usage percentage from a channel bot's child run onto its parent thread.
    pub(crate) fn crew_channel_observe_usage(
        &self,
        child_thread_id: &str,
        usage: Option<&ThreadUsage>,
    ) {
        let Some((parent_thread_id, bot_id)) = self.active_channel_bot_key(child_thread_id) else {
            return;
        };
        let percent = usage.and_then(|u| match (u.total_tokens, u.context_window) {
            (Some(total), Some(window)) if window > 0 => {
                let pct = total.saturating_mul(100) / window;
                Some(pct.min(100) as u8)
            }
            _ => None,
        });
        self.crew_channels
            .record_bot_context_percent(&parent_thread_id, &bot_id, percent);
    }

    /// Mirrors approval wait/resume transitions from a channel bot's child run onto its parent
    /// thread and `BotDrainScheduler`.
    pub(crate) fn crew_channel_observe_approval(&self, child_thread_id: &str, waiting: bool) {
        let (parent_thread_id, bot_id, changed) = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(entry) = reg.active_by_child.get_mut(child_thread_id) else {
                return;
            };
            let changed = entry.waiting_approval != waiting;
            entry.waiting_approval = waiting;
            (
                entry.parent_thread_id.clone(),
                entry.bot_id.clone(),
                changed,
            )
        };
        if !changed {
            return;
        }
        if waiting {
            let _ = self
                .crew_bot_drain
                .mark_waiting_approval(&parent_thread_id, &bot_id);
        } else {
            let _ = self
                .crew_bot_drain
                .approve_waiting_task(&parent_thread_id, &bot_id);
        }
        self.crew_channels
            .sync_bot_approval(&parent_thread_id, &bot_id, waiting);
    }

    /// Handles completion, failure, or cancellation of a channel bot's child run, settling
    /// Region D state, surfacing the outcome on the parent thread, and triggering the next drain.
    pub(crate) async fn crew_channel_run_ended(
        self: &Arc<Self>,
        child_thread_id: &str,
        run_id: &str,
    ) {
        let active = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child.remove(child_thread_id)
        };
        let Some(active) = active else {
            self.crew_parent_run_ended(child_thread_id, run_id);
            return;
        };

        let ended = self.store.run(run_id).ok();
        let run_state = ended.as_ref().map_or(RunState::Failed, |r| r.state);
        let run_error = ended.as_ref().and_then(|r| r.error.as_deref()).map(redact);
        let summary_text = self
            .store
            .run_assistant_reply(child_thread_id, run_id)
            .ok()
            .flatten()
            .map(|text| redact(&text))
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());

        let (snap, status_label, wake_status, summary, error) = match run_state {
            RunState::Completed => {
                let snap = self
                    .crew_bot_drain
                    .complete_turn(&active.parent_thread_id, &active.bot_id)
                    .or_else(|_| {
                        self.crew_bot_drain.settle_interrupted_turn(
                            &active.parent_thread_id,
                            &active.bot_id,
                            false,
                        )
                    })
                    .ok();
                let label = if snap
                    .as_ref()
                    .is_some_and(|s| s.state == BotSessionState::Queued)
                {
                    "Queued".to_owned()
                } else {
                    "Done".to_owned()
                };
                (snap, label, "Done".to_owned(), summary_text, None)
            }
            RunState::Failed => {
                let snap = self
                    .crew_bot_drain
                    .settle_interrupted_turn(&active.parent_thread_id, &active.bot_id, true)
                    .ok();
                let err = run_error.or_else(|| Some("Bot run failed.".to_owned()));
                (
                    snap,
                    "Failed".to_owned(),
                    "Failed".to_owned(),
                    summary_text,
                    err,
                )
            }
            RunState::Admitted
            | RunState::Starting
            | RunState::Running
            | RunState::AwaitingApproval
            | RunState::Cancelled
            | RunState::Interrupted => {
                let snap = self
                    .crew_bot_drain
                    .settle_interrupted_turn(&active.parent_thread_id, &active.bot_id, false)
                    .ok();
                (
                    snap,
                    "Stopped".to_owned(),
                    "Stopped".to_owned(),
                    summary_text,
                    run_error,
                )
            }
        };

        if let Some(snap) = snap.as_ref() {
            self.crew_channels.sync_bot_finished(
                &active.parent_thread_id,
                &active.bot_id,
                snap,
                status_label,
                summary.clone(),
                error.clone(),
            );
        } else {
            tracing::warn!(
                parent = %active.parent_thread_id,
                bot = %active.bot_id,
                task = %active.task_id,
                state = ?run_state,
                "bot drain session was already settled before channel run end; recording wake outcome anyway"
            );
        }
        let outcome_target = self.resolve_bot_outcome_target(
            &active.parent_thread_id,
            &active.origin,
            active.caller_thread_id.as_deref(),
        );
        self.post_bot_outcome_to_parent(
            &outcome_target,
            &active.bot_id,
            &active.bot_name,
            active.role,
            &active.task_id,
            Some(child_thread_id),
            active.worktree.as_deref(),
            &wake_status,
            summary.as_deref(),
            error.as_deref(),
        );
        self.record_cos_wake_outcome(
            &outcome_target,
            &active.project_id,
            BotWakeOutcome {
                bot_id: active.bot_id.clone(),
                bot_name: active.bot_name.clone(),
                task_id: active.task_id.clone(),
                status: wake_status,
                summary,
                error,
            },
        );
        // If this finished Task Lead bot (`depth = 0`) delegated `depth = 1` helpers during
        // `run_id`, mark its own wake batch ended so it wakes once its helpers settle.
        self.crew_parent_run_ended(child_thread_id, run_id);
        self.kick_channel_drain(active.project_id);
    }

    fn persist_crew_wake_state(&self) {
        let _persist = self
            .crew_wake_persist_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let snapshot = {
            let reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.snapshot()
        };
        save_wake_snapshot(&self.store, &snapshot);
    }

    fn max_consecutive_wakes_for_project(&self, project_id: &str) -> u32 {
        ProjectCrewStore::new(self.store.clone())
            .profile(project_id)
            .ok()
            .map(|p| p.turn_budget)
            .filter(|b| *b > 0)
            .unwrap_or(DEFAULT_MAX_CONSECUTIVE_WAKES)
    }

    fn enqueue_cos_wake_if_ready(
        self: &Arc<Self>,
        parent_thread_id: &str,
        transition: WakeTransition,
    ) {
        if let Some(ready) = transition.ready {
            if let Err(err) = self
                .runs
                .enqueue_crew_note(parent_thread_id, &ready.prompt, &[])
            {
                tracing::warn!(
                    %err,
                    parent = %parent_thread_id,
                    "could not enqueue Chief of Staff auto-wake note; rolling back wake budget"
                );
                let keep_batch = !matches!(err, CoreError::ThreadArchived | CoreError::NotFound(_));
                let mut reg = self
                    .crew_channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                reg.wake
                    .rollback_failed_wake(parent_thread_id, ready, keep_batch);
            }
            self.persist_crew_wake_state();
        } else if transition.changed {
            self.persist_crew_wake_state();
        }
    }

    fn record_cos_wake_outcome(
        self: &Arc<Self>,
        parent_thread_id: &str,
        project_id: &str,
        outcome: BotWakeOutcome,
    ) {
        let cap = self.max_consecutive_wakes_for_project(project_id);
        let transition = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.on_bot_settled(parent_thread_id, outcome, cap)
        };
        self.enqueue_cos_wake_if_ready(parent_thread_id, transition);
    }

    fn crew_parent_run_ended(self: &Arc<Self>, thread_id: &str, run_id: &str) {
        {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.cos_edited_files.remove(run_id);
        }
        let Ok(thread) = self.store.thread(thread_id) else {
            return;
        };
        let state = self.store.run(run_id).map_or(RunState::Failed, |r| r.state);
        let cap = self.max_consecutive_wakes_for_project(&thread.project_id);
        let transition = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.on_parent_run_ended(thread_id, run_id, state, cap)
        };
        self.enqueue_cos_wake_if_ready(thread_id, transition);
    }

    /// Clears pending Chief-of-Staff (and nested Task Lead helper) auto-wake batches when the
    /// parent thread is stopped/cancelled.
    pub(crate) fn clear_crew_channel_wakes(&self, thread_id: &str) {
        let changed = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut changed = reg.wake.clear_thread(thread_id);
            let child_ids: Vec<String> = reg
                .persistent_child
                .iter()
                .filter(|((parent, _), _)| parent == thread_id)
                .map(|(_, child)| child.clone())
                .collect();
            for child_id in child_ids {
                changed |= reg.wake.clear_thread(&child_id);
            }
            changed
        };
        if changed {
            self.persist_crew_wake_state();
        }
    }

    /// Resets the consecutive auto-wake counter when a human sends a new message on `thread_id`.
    pub(crate) fn note_crew_human_message(&self, thread_id: &str) {
        let changed = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.on_human_message(thread_id)
        };
        if changed {
            self.persist_crew_wake_state();
        }
    }

    /// Implements the `crew_delegate` MCP tool for Chief of Staff (`depth = 0`) and bounded
    /// Task Lead bots (`depth = 0 -> 1`), enforcing `StrictDepthOne` and `NoSilentModelSwap`.
    pub(crate) async fn crew_delegate_tool(
        self: &Arc<Self>,
        binding: &McpBinding,
        args: &Value,
    ) -> std::result::Result<Value, orbyn_contracts::CrewError> {
        if !self.crew_enabled() {
            return Err(orbyn_contracts::CrewError::new(
                orbyn_contracts::ErrorCode::UnknownTool,
                super::DELEGATE_TOOL,
            ));
        }
        refuse_secret(args)?;

        let Some(fields) = args.as_object() else {
            return Err(invalid("arguments: an object"));
        };
        if let Some(extra) = fields
            .keys()
            .find(|k| !["bot", "prompt", "owned_paths", "target_repo"].contains(&k.as_str()))
        {
            return Err(invalid(format!(
                "{extra}: not an argument of crew_delegate"
            )));
        }
        let bot_arg = fields
            .get("bot")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid("bot: required non-empty string"))?;
        let prompt = fields
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid("prompt: required non-empty string"))?;
        let owned_paths: Vec<String> = match fields.get("owned_paths") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| {
                    let s = v
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            invalid("owned_paths: every entry must be a non-empty string")
                        })?;
                    super::autopilot::validate_channel_owned_path(s).map_err(invalid)?;
                    Ok(s.to_owned())
                })
                .collect::<std::result::Result<Vec<String>, _>>()?,
            Some(_) => return Err(invalid("owned_paths: must be an array of strings")),
        };
        let target_repo: Option<String> = match fields.get("target_repo") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Err(invalid("target_repo: must be a non-empty string"));
                }
                Some(trimmed.to_owned())
            }
            Some(_) => return Err(invalid("target_repo: must be a string")),
        };

        if let Ok(Some((task, _))) = self.store.crew_task_for_worker(&binding.scope.thread_id) {
            return Err(if super::lifecycle::is_final(&task.state) {
                orbyn_contracts::CrewError::new(
                    orbyn_contracts::ErrorCode::RunEnded,
                    "this run has ended",
                )
            } else {
                orbyn_contracts::CrewError::new(
                    orbyn_contracts::ErrorCode::DepthExceeded,
                    "StrictDepthOne: a Crew worker cannot delegate further",
                )
            });
        }

        let caller_active = {
            let reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child.get(&binding.scope.thread_id).cloned()
        };
        let (target_parent_thread_id, caller_bot_id, caller_child_thread_id, next_depth) =
            if let Some(active) = caller_active {
                if active.depth >= CREW_MAX_DEPTH {
                    return Err(orbyn_contracts::CrewError::new(
                        orbyn_contracts::ErrorCode::DepthExceeded,
                        format!(
                            "StrictDepthOne: sub-worker at depth {} cannot delegate further (max_depth = {CREW_MAX_DEPTH})",
                            active.depth
                        ),
                    ));
                }
                (
                    active.parent_thread_id,
                    Some(active.bot_id),
                    Some(binding.scope.thread_id.clone()),
                    active.depth + 1,
                )
            } else if self.is_channel_bot_thread(&binding.scope.thread_id) {
                return Err(orbyn_contracts::CrewError::new(
                    orbyn_contracts::ErrorCode::DepthExceeded,
                    "StrictDepthOne: channel bot thread has no active delegation context",
                ));
            } else {
                (binding.scope.thread_id.clone(), None, None, 0)
            };

        let thread = self
            .store
            .thread(&target_parent_thread_id)
            .map_err(|e| invalid(e.public_message()))?;
        let project = self
            .store
            .project(&thread.project_id)
            .map_err(|e| invalid(e.public_message()))?;
        if !project.trusted {
            return Err(invalid("project folder is not trusted"));
        }

        if let Some(ref tr) = target_repo {
            self.resolve_verified_nested_target_repo(&thread.project_id, tr, &owned_paths)
                .await
                .map_err(invalid)?;
        }

        let statuses = self.engines.statuses(false).await.unwrap_or_default();
        let crew_store = ProjectCrewStore::new(self.store.clone());
        let stored = crew_store
            .profile(&thread.project_id)
            .map_err(|e| invalid(e.public_message()))?;
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        let profile = crew_store
            .profile_with_staleness_and_models(&thread.project_id, &statuses, &models, &custom)
            .map_err(|e| invalid(e.public_message()))?;
        if profile.state != ProjectCrewProfileState::Ready {
            let detail = if profile.stale_reasons.is_empty() {
                format!("state is {:?}", profile.state)
            } else {
                profile.stale_reasons.join("; ")
            };
            return Err(invalid(format!(
                "Project Crew profile is not Ready ({detail}); configure it in Project Crew Setup."
            )));
        }

        if bot_arg.eq_ignore_ascii_case("chief") {
            return Err(invalid(
                "Chief of Staff is the parent coordinator thread and cannot be spawned via crew_delegate; handle coordination directly or delegate to an enabled specialist bot",
            ));
        }

        let bot_cfg = profile
            .roster
            .iter()
            .find(|b| b.enabled && !is_chief_bot(b) && b.id.eq_ignore_ascii_case(bot_arg))
            .or_else(|| {
                profile.roster.iter().find(|b| {
                    b.enabled && !is_chief_bot(b) && b.name.eq_ignore_ascii_case(bot_arg)
                })
            })
            .ok_or_else(|| {
                if profile.roster.iter().any(|b| {
                    is_chief_bot(b)
                        && (b.id.eq_ignore_ascii_case(bot_arg)
                            || b.name.eq_ignore_ascii_case(bot_arg))
                }) {
                    return invalid(
                        "Chief of Staff is the parent coordinator thread and cannot be spawned via crew_delegate; handle coordination directly or delegate to an enabled specialist bot",
                    );
                }
                let enabled: Vec<&str> = profile
                    .roster
                    .iter()
                    .filter(|b| b.enabled && !is_chief_bot(b))
                    .map(|b| b.id.as_str())
                    .collect();
                if enabled.is_empty() {
                    invalid(format!(
                        "no enabled Crew bot matching '{bot_arg}' (no specialist bots are currently enabled)"
                    ))
                } else {
                    invalid(format!(
                        "no enabled Crew bot matching '{bot_arg}' (enabled bot ids: {})",
                        enabled.join(", ")
                    ))
                }
            })?;

        if caller_bot_id.as_deref() == Some(bot_cfg.id.as_str()) {
            return Err(invalid("a running Crew bot cannot delegate to itself"));
        }

        self.check_bot_provider_available(&bot_cfg.name, &bot_cfg.provider, &statuses)
            .map_err(invalid)?;

        let (origin, batch_run_id, wake_thread_id) = match caller_bot_id {
            Some(bot_id) => {
                let caller_thread = caller_child_thread_id
                    .clone()
                    .unwrap_or_else(|| binding.scope.thread_id.clone());
                (
                    DelegationOrigin::Bot { bot_id },
                    Some(binding.scope.run_id.clone()),
                    caller_thread,
                )
            }
            None => (
                DelegationOrigin::ChiefOfStaff,
                Some(binding.scope.run_id.clone()),
                target_parent_thread_id.clone(),
            ),
        };

        let task_id = format!("task-{}", new_id());
        // Register before enqueuing into BotDrainScheduler so an in-flight drain pass that
        // immediately settles or fails this task never races ahead of wake registration.
        {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(ref tr) = target_repo {
                reg.task_target_repo.insert(task_id.clone(), tr.clone());
            }
            if let Some(ref caller_child) = caller_child_thread_id {
                reg.helper_caller_by_task
                    .insert(task_id.clone(), caller_child.clone());
            }
            if let Some(ref batch_id) = batch_run_id {
                reg.wake
                    .register_delegation(&wake_thread_id, batch_id, &task_id);
            }
        }
        if batch_run_id.is_some() {
            self.persist_crew_wake_state();
        }
        let auto_wake = batch_run_id.is_some();

        self.runs.ensure_crew_bound(self);
        let (task_id, snap, _) = match self.crew_channels.dispatch_bot_delegation_with_id(
            task_id.clone(),
            &target_parent_thread_id,
            &profile,
            bot_cfg,
            prompt,
            owned_paths,
            next_depth,
            origin,
            batch_run_id,
        ) {
            Ok(dispatched) => dispatched,
            Err(err) => {
                {
                    let mut reg = self
                        .crew_channel_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.task_target_repo.remove(&task_id);
                    reg.helper_caller_by_task.remove(&task_id);
                    reg.wake.unregister_task(&wake_thread_id, &task_id);
                }
                if auto_wake {
                    self.persist_crew_wake_state();
                }
                return Err(invalid(err.public_message()));
            }
        };
        self.kick_channel_drain(thread.project_id.clone());

        let next_step = if auto_wake {
            "Orbyn will automatically wake you in a follow-up turn with <crew-bot-results> once all bots delegated in this turn settle. Briefly tell the user what you delegated and end this turn now; do NOT poll with orbyn_thread_wait."
        } else {
            "Delegated helper task queued."
        };

        Ok(json!({
            "dispatched": true,
            "task_id": task_id,
            "thread_id": target_parent_thread_id,
            "bot_id": bot_cfg.id,
            "bot_name": bot_cfg.name,
            "state": snap.state,
            "depth": next_depth,
            "auto_wake": auto_wake,
            "next_step": next_step,
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use async_trait::async_trait;
    use orbyn_contracts::{
        AgUiEvent, AuthState, BotEffort, BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole,
        CrewThreadMode, EngineCapabilities, EngineTier, ModelInfo, ModelOption, ModelOptionValue,
        PermissionMode, ProjectCrewProfile, ProjectCrewProfileState,
    };
    use tokio::sync::mpsc;

    use crate::CoreConfig;
    use crate::agents::driver::{
        EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
    };
    use crate::app::Core;
    use crate::error::{CoreError, Result as CoreResult};
    use crate::store::{NewProject, NewThread};
    use crate::testing::TempDir;

    struct StubDriver {
        models: Vec<ModelInfo>,
    }

    #[async_trait]
    impl EngineDriver for StubDriver {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: "alpha".into(),
                name: "Alpha".into(),
                tier: EngineTier::Acp,
                capabilities: EngineCapabilities {
                    streaming: true,
                    approvals: true,
                    resume: true,
                    mcp: true,
                    sandbox: true,
                    managed: true,
                    skill_delivery: Vec::new(),
                    goal_control: false,
                    decline_feedback: false,
                    permission_modes: PermissionMode::ALL.to_vec(),
                },
            }
        }

        async fn probe(&self) -> EngineProbe {
            EngineProbe {
                path: std::env::current_exe().ok(),
                version: Some("1.0.0".into()),
                auth: Some(AuthState::NotApplicable),
                ..EngineProbe::default()
            }
        }

        async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
            Ok(Some(ModelCatalog::engine(self.models.clone())))
        }

        async fn start_run(
            &self,
            _: RunSpec,
            _: mpsc::Sender<EngineEvent>,
        ) -> CoreResult<RunHandle> {
            Err(CoreError::Invalid("unexpected run start".into()))
        }
    }

    fn stub_core(dir: &TempDir, models: Vec<ModelInfo>) -> Arc<Core> {
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        let core = Arc::new(Core::open(config).unwrap());
        core.engines.register(Arc::new(StubDriver { models }));
        core.runs.ensure_crew_bound(&core);
        core
    }

    fn test_bot(effort: BotEffort) -> CrewBotConfig {
        CrewBotConfig {
            id: "builder".into(),
            name: "Builder".into(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_color: "#4F8EF7".into(),
            provider: "alpha".into(),
            model: "default".into(),
            effort,
            worktree_isolated: false,
            enabled: true,
        }
    }

    fn test_profile(project_id: &str, bot: CrewBotConfig) -> ProjectCrewProfile {
        ProjectCrewProfile {
            project_id: project_id.to_owned(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: Some(CrewThreadMode::Team),
            roster: vec![bot],
            max_parallel_bots: 4,
            turn_budget: 20,
            cleanup_worktrees: true,
            max_depth: 1,
            checks: Vec::new(),
            detected_stack: Vec::new(),
            updated_at: None,
        }
    }

    async fn wait_for_drained_failures(
        core: &Arc<Core>,
        thread_id: &str,
        expected_outcomes: usize,
    ) -> (usize, Option<String>) {
        let mut last_seen = String::new();
        // Generous: the engine turn starts on a background task, and a loaded machine can
        // take well over two seconds to fail it.
        for _ in 0..3000 {
            let bots = core.crew_thread_bots(thread_id).unwrap();
            let events = core.store.events_after(thread_id, 0, 100).unwrap();
            let active = {
                let reg = core.crew_channel_runs.lock().unwrap();
                reg.active_by_child.keys().cloned().collect::<Vec<_>>()
            };
            let children: Vec<_> = active
                .iter()
                .map(|id| {
                    (
                        id.clone(),
                        core.store.thread(id).ok().map(|t| {
                            (
                                t.active_run.as_ref().map(|r| r.id.clone()),
                                t.active_run.as_ref().map(|r| r.state),
                            )
                        }),
                        core.store.list_queue(id).map(|q| {
                            q.into_iter()
                                .map(|m| {
                                    (m.id, m.held, m.prompt.chars().take(40).collect::<String>())
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                })
                .collect();
            last_seen = format!(
                "bots={:?} active={:?} events={:?} children={:?}",
                bots.bots
                    .iter()
                    .map(|b| (&b.bot_id, b.state, b.queue_depth, &b.last_error))
                    .collect::<Vec<_>>(),
                active,
                events
                    .iter()
                    .filter_map(|row| match &row.event {
                        AgUiEvent::Custom { name, value } =>
                            Some((name.clone(), value.get("status").cloned())),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
                children,
            );
            let failed_count = events
                .iter()
                .filter(|row| {
                    matches!(
                        &row.event,
                        AgUiEvent::Custom { name, value }
                            if name == "crew.bot_result" && value["status"] == "Failed"
                    )
                })
                .count();
            if let Some(bot) = bots.bots.iter().find(|b| b.bot_id == "builder")
                && bot.state == BotSessionState::Dormant
                && bot.queue_depth == 0
                && failed_count >= expected_outcomes
            {
                return (failed_count, bot.last_error.clone());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("queued items remained stranded on thread '{thread_id}': {last_seen}");
    }

    #[tokio::test]
    async fn fail_acquiring_rekicks_and_drains_follow_up_queue_items() {
        let dir = TempDir::new();
        let core = stub_core(&dir, Vec::new());
        let project = core
            .store
            .add_project(NewProject {
                path: "/project",
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        // Intentionally leave project untrusted so drain_project_queues hits fail_acquiring.
        let thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "lead".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let bot = test_bot(BotEffort::Medium);
        let profile = core
            .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
            .await
            .unwrap();

        core.crew_channels
            .dispatch_bot_delegation(&thread.id, &profile, &bot, "t-1", Vec::new(), 0)
            .unwrap();
        core.crew_channels
            .dispatch_bot_delegation(&thread.id, &profile, &bot, "t-2", Vec::new(), 0)
            .unwrap();

        core.drain_project_queues(&project.id).await;
        let (failed_count, last_error) = wait_for_drained_failures(&core, &thread.id, 2).await;
        assert_eq!(failed_count, 2);
        assert!(
            last_error
                .as_deref()
                .is_some_and(|msg| msg.contains("not trusted")),
            "{last_error:?}"
        );
        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn start_result_error_refuses_unsupported_effort_and_drains_follow_up_queue() {
        let dir = TempDir::new();
        let model = ModelInfo {
            id: "alpha-big".into(),
            label: "Alpha Big".into(),
            description: None,
            is_default: true,
            custom: false,
            options: vec![ModelOption {
                id: "effort".into(),
                label: "Effort".into(),
                values: vec![
                    ModelOptionValue {
                        id: "medium".into(),
                        label: "medium".into(),
                        default: true,
                        description: None,
                    },
                    ModelOptionValue {
                        id: "xhigh".into(),
                        label: "xhigh".into(),
                        default: false,
                        description: None,
                    },
                ],
            }],
            input_modalities: vec!["text".into()],
            upgrade: None,
        };
        let core = stub_core(&dir, vec![model]);
        let project = core
            .store
            .add_project(NewProject {
                path: "/project",
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "lead".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        // Populate known_models so enqueue_with checks effort and errors in start_result.
        let catalog = core.engines.models("alpha", false).await.unwrap();
        assert_eq!(catalog.models.len(), 1);

        let bot = test_bot(BotEffort::High);
        let profile = core
            .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
            .await
            .unwrap();

        core.crew_channels
            .dispatch_bot_delegation(&thread.id, &profile, &bot, "t-1", Vec::new(), 0)
            .unwrap();
        core.crew_channels
            .dispatch_bot_delegation(&thread.id, &profile, &bot, "t-2", Vec::new(), 0)
            .unwrap();

        core.drain_project_queues(&project.id).await;
        let (failed_count, last_error) = wait_for_drained_failures(&core, &thread.id, 2).await;
        assert_eq!(failed_count, 2);
        assert!(
            last_error
                .as_deref()
                .is_some_and(|msg| msg.contains("Effort")),
            "{last_error:?}"
        );
        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn inherited_bot_permission_mode_clamps_to_driver_capabilities() {
        use orbyn_contracts::UpdateThread;

        use super::inherited_bot_permission_mode;
        use crate::agents::permission_modes::offered;

        let dir = TempDir::new();
        let core = stub_core(&dir, Vec::new());
        let project = core
            .store
            .add_project(NewProject {
                path: "/project",
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let mut parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "lead".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let all_modes = PermissionMode::ALL;
        let opencode_modes = offered("opencode");
        let kiro_modes = offered("kiro");

        let cases = [
            (
                PermissionMode::FullAccess,
                PermissionMode::FullAccess,
                PermissionMode::FullAccess,
                PermissionMode::NoApprovals,
            ),
            (
                PermissionMode::Auto,
                PermissionMode::Auto,
                PermissionMode::Supervised,
                PermissionMode::NoApprovals,
            ),
            (
                PermissionMode::AutoEdits,
                PermissionMode::AutoEdits,
                PermissionMode::AutoEdits,
                PermissionMode::NoApprovals,
            ),
            (
                PermissionMode::Supervised,
                PermissionMode::Supervised,
                PermissionMode::Supervised,
                PermissionMode::NoApprovals,
            ),
            (
                PermissionMode::NoApprovals,
                PermissionMode::Supervised,
                PermissionMode::Supervised,
                PermissionMode::NoApprovals,
            ),
        ];

        for (parent_mode, expected_all, expected_opencode, expected_kiro) in cases {
            let updated = core
                .store
                .update_thread(
                    &parent.id,
                    &UpdateThread {
                        permission_mode: Some(parent_mode),
                        ..Default::default()
                    },
                    "test",
                )
                .unwrap();
            assert_eq!(
                inherited_bot_permission_mode(&updated, &all_modes),
                expected_all,
                "ALL for {parent_mode:?}"
            );
            assert_eq!(
                inherited_bot_permission_mode(&updated, &opencode_modes),
                expected_opencode,
                "opencode for {parent_mode:?}"
            );
            assert_eq!(
                inherited_bot_permission_mode(&updated, &kiro_modes),
                expected_kiro,
                "kiro for {parent_mode:?}"
            );
        }

        parent.lifecycle = None;
        assert_eq!(
            inherited_bot_permission_mode(&parent, &all_modes),
            PermissionMode::Supervised
        );
        assert_eq!(
            inherited_bot_permission_mode(&parent, &opencode_modes),
            PermissionMode::Supervised
        );
        assert_eq!(
            inherited_bot_permission_mode(&parent, &kiro_modes),
            PermissionMode::NoApprovals
        );
        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn chief_of_staff_context_directs_crew_delegate_and_bans_internal_subagents_and_legacy_route()
     {
        let dir = TempDir::new();
        let core = stub_core(&dir, Vec::new());
        let project = core
            .store
            .add_project(NewProject {
                path: "/project",
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "lead".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let reviewer = CrewBotConfig {
            id: "review".into(),
            name: "Review Bot".into(),
            role: CrewBotRole::Reviewer,
            face_shape: BotFaceShape::Hex,
            face_color: "#22C55E".into(),
            provider: "alpha".into(),
            model: "default".into(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
        };
        let researcher = CrewBotConfig {
            id: "research".into(),
            name: "Research Bot".into(),
            role: CrewBotRole::Researcher,
            face_shape: BotFaceShape::Circle,
            face_color: "#06B6D4".into(),
            provider: "alpha".into(),
            model: "default".into(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
        };
        let builder = CrewBotConfig {
            id: "build".into(),
            name: "Build Bot".into(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_color: "#4F8EF7".into(),
            provider: "alpha".into(),
            model: "default".into(),
            effort: BotEffort::Medium,
            worktree_isolated: true,
            enabled: true,
        };
        let mut disabled = test_bot(BotEffort::Low);
        disabled.id = "hidden".into();
        disabled.name = "Hidden Bot".into();
        disabled.enabled = false;

        let mut profile = test_profile(&project.id, reviewer);
        profile.roster.push(researcher);
        profile.roster.push(builder);
        profile.roster.push(disabled);
        core.crew_save_project_profile(&project.id, profile)
            .await
            .unwrap();

        let ctx = core
            .chief_of_staff_context(&thread)
            .expect("chief of staff context in Ready Team mode");
        assert!(ctx.contains("<chief_of_staff_coordinator>"), "{ctx}");
        assert!(ctx.contains("</chief_of_staff_coordinator>"), "{ctx}");
        assert!(ctx.contains("crew_delegate"), "{ctx}");
        assert!(
            ctx.contains("explore") && ctx.contains("task") && ctx.contains("Agent"),
            "{ctx}"
        );
        assert!(ctx.contains("crew_route"), "{ctx}");
        assert!(
            ctx.contains("orbyn_thread_wait") && ctx.contains("automatically wakes"),
            "{ctx}"
        );
        assert!(
            ctx.contains("`bot`: `review`") && ctx.contains("`@review`"),
            "{ctx}"
        );
        assert!(
            ctx.contains("code reviews, PR/diff reviews, bug and security audits"),
            "{ctx}"
        );
        assert!(
            ctx.contains("`bot`: `research`") && ctx.contains("`@research`"),
            "{ctx}"
        );
        assert!(
            ctx.contains("codebase audits, exploration, investigation, and research"),
            "{ctx}"
        );
        assert!(
            ctx.contains("`bot`: `build`") && ctx.contains("`@build`"),
            "{ctx}"
        );
        assert!(
            ctx.contains("code edits, feature implementation, and bug fixes"),
            "{ctx}"
        );
        assert!(!ctx.contains("Hidden Bot"), "{ctx}");
        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn should_hide_legacy_crew_route_tracks_ready_team_mode_and_enabled_roster() {
        use orbyn_contracts::ThreadPostRequest;

        let dir = TempDir::new();
        let core = stub_core(&dir, Vec::new());
        let project = core
            .store
            .add_project(NewProject {
                path: "/project",
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "lead".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        // Unconfigured -> false.
        assert!(!core.should_hide_legacy_crew_route(&thread.id));

        // Ready + Team + enabled bot -> true.
        let profile = core
            .crew_save_project_profile(
                &project.id,
                test_profile(&project.id, test_bot(BotEffort::Medium)),
            )
            .await
            .unwrap();
        assert!(core.should_hide_legacy_crew_route(&thread.id));

        // Per-thread Solo -> false.
        let global = super::ProjectCrewStore::new(core.store.clone())
            .global_settings()
            .unwrap();
        core.crew_channels
            .post(
                &thread.id,
                &ThreadPostRequest {
                    project_id: project.id.clone(),
                    text: "quick question".into(),
                    mode: Some(CrewThreadMode::Solo),
                    reply_to_task_id: None,
                    run_solo_once: false,
                    estimated_files: None,
                    requires_new_test: false,
                    target_bot_id: None,
                },
                &profile,
                &global,
            )
            .unwrap();
        assert!(!core.should_hide_legacy_crew_route(&thread.id));

        // Per-thread back to Team -> true.
        core.crew_channels
            .post(
                &thread.id,
                &ThreadPostRequest {
                    project_id: project.id.clone(),
                    text: "back to team".into(),
                    mode: Some(CrewThreadMode::Team),
                    reply_to_task_id: None,
                    run_solo_once: false,
                    estimated_files: None,
                    requires_new_test: false,
                    target_bot_id: None,
                },
                &profile,
                &global,
            )
            .unwrap();
        assert!(core.should_hide_legacy_crew_route(&thread.id));

        // Profile default Solo on a fresh thread -> false.
        let fresh_thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "fresh".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let mut solo_profile = test_profile(&project.id, test_bot(BotEffort::Medium));
        solo_profile.default_thread_mode = Some(CrewThreadMode::Solo);
        core.crew_save_project_profile(&project.id, solo_profile)
            .await
            .unwrap();
        assert!(!core.should_hide_legacy_crew_route(&fresh_thread.id));

        // Stale profile -> false.
        let mut stale_profile = test_profile(&project.id, test_bot(BotEffort::Medium));
        stale_profile.state = ProjectCrewProfileState::Stale;
        core.store
            .save_project_crew_profile(&stale_profile, "test")
            .unwrap();
        assert!(!core.should_hide_legacy_crew_route(&thread.id));

        // Ready + Team with 0 enabled bots -> false.
        let mut disabled_bot = test_bot(BotEffort::Medium);
        disabled_bot.enabled = false;
        let zero_enabled = test_profile(&project.id, disabled_bot);
        core.store
            .save_project_crew_profile(&zero_enabled, "test")
            .unwrap();
        assert!(!core.should_hide_legacy_crew_route(&thread.id));

        core.runs.shutdown().await;
    }

    #[test]
    fn bot_effort_wire_maps_all_six_variants() {
        use super::super::profile::bot_effort_wire;

        assert_eq!(bot_effort_wire(BotEffort::Default), None);
        assert_eq!(bot_effort_wire(BotEffort::Low), Some("low"));
        assert_eq!(bot_effort_wire(BotEffort::Medium), Some("medium"));
        assert_eq!(bot_effort_wire(BotEffort::High), Some("high"));
        assert_eq!(bot_effort_wire(BotEffort::ExtraHigh), Some("xhigh"));
        assert_eq!(bot_effort_wire(BotEffort::Max), Some("max"));
    }

    #[tokio::test]
    async fn reusing_worker_thread_with_bot_effort_default_clears_stale_persisted_effort() {
        use std::sync::Mutex;
        use tokio_util::sync::CancellationToken;

        use crate::agents::driver::EngineOutcome;

        struct CapturingDriver {
            models: Vec<ModelInfo>,
            recorded_efforts: Arc<Mutex<Vec<Option<String>>>>,
        }

        #[async_trait]
        impl EngineDriver for CapturingDriver {
            fn descriptor(&self) -> EngineDescriptor {
                EngineDescriptor {
                    id: "alpha".into(),
                    name: "Alpha".into(),
                    tier: EngineTier::Acp,
                    capabilities: EngineCapabilities {
                        streaming: true,
                        approvals: true,
                        resume: true,
                        mcp: true,
                        sandbox: true,
                        managed: true,
                        skill_delivery: Vec::new(),
                        goal_control: false,
                        decline_feedback: false,
                        permission_modes: PermissionMode::ALL.to_vec(),
                    },
                }
            }

            async fn probe(&self) -> EngineProbe {
                EngineProbe {
                    path: std::env::current_exe().ok(),
                    version: Some("1.0.0".into()),
                    auth: Some(AuthState::NotApplicable),
                    ..EngineProbe::default()
                }
            }

            async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
                Ok(Some(ModelCatalog::engine(self.models.clone())))
            }

            async fn start_run(
                &self,
                spec: RunSpec,
                events: mpsc::Sender<EngineEvent>,
            ) -> CoreResult<RunHandle> {
                self.recorded_efforts
                    .lock()
                    .unwrap()
                    .push(spec.effort.clone());
                let task = tokio::spawn(async move {
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                            message_id: "m1".into(),
                            role: "assistant".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
                            message_id: "m1".into(),
                            delta: "ok".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                            message_id: "m1".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                });
                Ok(RunHandle {
                    cancel: CancellationToken::new(),
                    task,
                    input: None,
                    control: None,
                })
            }
        }

        let dir = TempDir::new();
        let root = crate::testing::library(&dir.path().join("library"));
        let recorded_efforts = Arc::new(Mutex::new(Vec::new()));
        let model = ModelInfo {
            id: "alpha-big".into(),
            label: "Alpha Big".into(),
            description: None,
            is_default: true,
            custom: false,
            options: vec![ModelOption {
                id: "effort".into(),
                label: "Effort".into(),
                values: vec![
                    ModelOptionValue {
                        id: "medium".into(),
                        label: "medium".into(),
                        default: true,
                        description: None,
                    },
                    ModelOptionValue {
                        id: "xhigh".into(),
                        label: "xhigh".into(),
                        default: false,
                        description: None,
                    },
                ],
            }],
            input_modalities: vec!["text".into()],
            upgrade: None,
        };

        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        let core = Arc::new(Core::open(config).unwrap());
        core.engines.register(Arc::new(CapturingDriver {
            models: vec![model],
            recorded_efforts: recorded_efforts.clone(),
        }));
        core.runs.ensure_crew_bound(&core);
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();

        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "lead".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path,
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        core.engines.models("alpha", false).await.unwrap();

        // 1. First run with BotEffort::ExtraHigh persists "xhigh" onto the child thread.
        let bot_xhigh = test_bot(BotEffort::ExtraHigh);
        let profile_xhigh = core
            .crew_save_project_profile(&project.id, test_profile(&project.id, bot_xhigh.clone()))
            .await
            .unwrap();
        core.crew_channels
            .dispatch_bot_delegation(&thread.id, &profile_xhigh, &bot_xhigh, "t-1", Vec::new(), 0)
            .unwrap();
        core.drain_project_queues(&project.id).await;

        let mut child_id = None;
        for _ in 0..200 {
            let bots = core.crew_thread_bots(&thread.id).unwrap();
            if let Some(bot) = bots.bots.iter().find(|b| b.bot_id == "builder")
                && bot.state == BotSessionState::Dormant
                && bot.queue_depth == 0
            {
                assert_eq!(
                    bot.status_label, "Done",
                    "first worker run failed: {:?}",
                    bot.last_error
                );
                child_id = bot.worker_thread_id.clone();
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let child_id = child_id.unwrap_or_else(|| {
            panic!(
                "first worker run did not finish: bots={:?} events={:?}",
                core.crew_thread_bots(&thread.id),
                core.store.events_after(&thread.id, 0, 100)
            )
        });
        assert_eq!(
            core.store.thread(&child_id).unwrap().effort.as_deref(),
            Some("xhigh")
        );

        // 2. Switch bot to BotEffort::Default and dispatch on the same reused worker thread.
        let bot_default = test_bot(BotEffort::Default);
        let profile_default = core
            .crew_save_project_profile(&project.id, test_profile(&project.id, bot_default.clone()))
            .await
            .unwrap();
        core.crew_channels
            .dispatch_bot_delegation(
                &thread.id,
                &profile_default,
                &bot_default,
                "t-2",
                Vec::new(),
                0,
            )
            .unwrap();
        core.drain_project_queues(&project.id).await;

        for _ in 0..200 {
            let events = core.store.events_after(&thread.id, 0, 100).unwrap();
            let done_count = events
                .iter()
                .filter(|row| {
                    matches!(
                        &row.event,
                        AgUiEvent::Custom { name, value }
                            if name == "crew.bot_result" && value["status"] == "Done"
                    )
                })
                .count();
            if done_count >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let reused_child = core.store.thread(&child_id).unwrap();
        assert_eq!(
            reused_child.effort, None,
            "stale persisted effort must be cleared when switching back to BotEffort::Default"
        );
        let captured = recorded_efforts.lock().unwrap().clone();
        assert_eq!(captured, vec![Some("xhigh".to_owned()), None]);

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn cos_delegation_wakes_parent_on_settlement_while_human_mention_does_not() {
        use orbyn_contracts::{CrewGlobalSettings, DelegationOrigin, RunState, ThreadPostRequest};

        let dir = TempDir::new();
        let core = stub_core(&dir, Vec::new());

        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        // Leave project untrusted so `drain_project_queues` deterministically fails in `fail_acquiring`
        // without needing a live engine, exercising real settlement + wake queuing end to end.
        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path,
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let bot = test_bot(BotEffort::Medium);
        let profile = core
            .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
            .await
            .unwrap();

        // 1. Register a Chief-of-Staff delegation for parent run `run-cos-1`, let the bot fail
        //    in `fail_acquiring`, then finish the parent run Completed -> wakes parent with `<crew-bot-results>`.
        let (cos_task_id, _, _) = core
            .crew_channels
            .dispatch_bot_delegation_with_origin(
                &parent.id,
                &profile,
                &bot,
                "audit",
                Vec::new(),
                0,
                DelegationOrigin::ChiefOfStaff,
                Some("run-cos-1".to_owned()),
            )
            .unwrap();
        {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake
                .register_delegation(&parent.id, "run-cos-1", &cos_task_id);
        }
        core.drain_project_queues(&project.id).await;
        wait_for_drained_failures(&core, &parent.id, 1).await;

        // Bot finished before parent turn ended: no wake queued yet.
        let parent_before = core.store.thread(&parent.id).unwrap();
        assert!(
            core.store.list_queue(&parent.id).unwrap().is_empty()
                && parent_before.active_run.is_none()
                && parent_before.last_run_state.is_none(),
            "must not wake parent while its delegation turn is still running"
        );

        // Parent turn completes: wake prompt is enqueued via `enqueue_crew_note`.
        let transition = {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake
                .on_parent_run_ended(&parent.id, "run-cos-1", RunState::Completed, 20)
        };
        assert!(
            transition.ready.is_some(),
            "must emit wake prompt once parent completes"
        );
        core.enqueue_cos_wake_if_ready(&parent.id, transition);

        // Give drain a moment to admit or queue the crew_note run (StubDriver fails start_run,
        // leaving a recorded run or queued entry with `<crew-bot-results`).
        let mut saw_wake = false;
        for _ in 0..100 {
            let events = core.store.events_after(&parent.id, 0, 200).unwrap();
            let queued = core.store.list_queue(&parent.id).unwrap();
            let parent_after = core.store.thread(&parent.id).unwrap();
            if queued
                .iter()
                .any(|m| m.prompt.contains("<crew-bot-results") && m.prompt.contains(&cos_task_id))
                || events.iter().any(|row| {
                    matches!(
                        &row.event,
                        AgUiEvent::TextMessageContent { delta, .. }
                            if delta.contains("<crew-bot-results") && delta.contains(&cos_task_id)
                    )
                })
                || parent_after.active_run.is_some()
                || parent_after.last_run_state.is_some()
            {
                saw_wake = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            saw_wake,
            "Chief of Staff auto-wake was never enqueued/admitted"
        );

        // 2. Human @mention on a fresh thread never triggers any wake run.
        let human_thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "human-mention".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let req = ThreadPostRequest {
            project_id: project.id.clone(),
            text: "@Builder fix".into(),
            mode: Some(CrewThreadMode::Team),
            run_solo_once: false,
            estimated_files: None,
            requires_new_test: false,
            reply_to_task_id: None,
            target_bot_id: None,
        };
        core.crew_channels
            .post(
                &human_thread.id,
                &req,
                &profile,
                &CrewGlobalSettings::default(),
            )
            .unwrap();
        core.drain_project_queues(&project.id).await;
        wait_for_drained_failures(&core, &human_thread.id, 1).await;
        let human_after = core.store.thread(&human_thread.id).unwrap();
        assert!(core.store.list_queue(&human_thread.id).unwrap().is_empty());
        assert!(
            human_after.active_run.is_none() && human_after.last_run_state.is_none(),
            "human @mention must never auto-wake the parent thread"
        );

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn bot_result_and_wake_use_run_scoped_assistant_reply_across_reused_child_turns() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio_util::sync::CancellationToken;

        use crate::agents::driver::EngineOutcome;

        struct ScriptedWorkerDriver {
            turn: AtomicUsize,
        }

        #[async_trait]
        impl EngineDriver for ScriptedWorkerDriver {
            fn descriptor(&self) -> EngineDescriptor {
                EngineDescriptor {
                    id: "alpha".into(),
                    name: "Alpha".into(),
                    tier: EngineTier::Acp,
                    capabilities: EngineCapabilities {
                        streaming: true,
                        approvals: true,
                        resume: true,
                        mcp: true,
                        sandbox: true,
                        managed: true,
                        skill_delivery: Vec::new(),
                        goal_control: false,
                        decline_feedback: false,
                        permission_modes: PermissionMode::ALL.to_vec(),
                    },
                }
            }

            async fn probe(&self) -> EngineProbe {
                EngineProbe {
                    path: std::env::current_exe().ok(),
                    version: Some("1.0.0".into()),
                    auth: Some(AuthState::NotApplicable),
                    ..EngineProbe::default()
                }
            }

            async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
                Ok(Some(ModelCatalog::engine(Vec::new())))
            }

            async fn start_run(
                &self,
                spec: RunSpec,
                events: mpsc::Sender<EngineEvent>,
            ) -> CoreResult<RunHandle> {
                let is_wake_turn = spec.user_prompt.contains("<crew-bot-results");
                let turn_no = if is_wake_turn {
                    0
                } else {
                    self.turn.fetch_add(1, Ordering::SeqCst) + 1
                };
                let task = tokio::spawn(async move {
                    if is_wake_turn {
                        let _ = events
                            .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                                message_id: "cos-wake".into(),
                                role: "assistant".into(),
                            }))
                            .await;
                        let _ = events
                            .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
                                message_id: "cos-wake".into(),
                                delta: "Synthesized wake.".into(),
                            }))
                            .await;
                        let _ = events
                            .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                                message_id: "cos-wake".into(),
                            }))
                            .await;
                    } else if turn_no == 1 {
                        for ev in [
                            AgUiEvent::TextMessageStart {
                                message_id: "m-t1".into(),
                                role: "assistant".into(),
                            },
                            AgUiEvent::TextMessageContent {
                                message_id: "m-t1".into(),
                                delta: "Task 1 assistant verdict: found bug alpha.".into(),
                            },
                            AgUiEvent::TextMessageEnd {
                                message_id: "m-t1".into(),
                            },
                        ] {
                            let _ = events.send(EngineEvent::Agui(ev)).await;
                        }
                    } else {
                        for ev in [
                            AgUiEvent::TextMessageStart {
                                message_id: "m-t2-pre".into(),
                                role: "assistant".into(),
                            },
                            AgUiEvent::TextMessageContent {
                                message_id: "m-t2-pre".into(),
                                delta: "Checking Task 2 files first...".into(),
                            },
                            AgUiEvent::TextMessageEnd {
                                message_id: "m-t2-pre".into(),
                            },
                            AgUiEvent::ToolCallStart {
                                tool_call_id: "tc-2".into(),
                                tool_call_name: "Read".into(),
                            },
                            AgUiEvent::ToolCallEnd {
                                tool_call_id: "tc-2".into(),
                            },
                            AgUiEvent::TextMessageStart {
                                message_id: "m-t2-final".into(),
                                role: "assistant".into(),
                            },
                            AgUiEvent::TextMessageContent {
                                message_id: "m-t2-final".into(),
                                delta: "Task 2 assistant verdict: clean re-review.".into(),
                            },
                            AgUiEvent::TextMessageEnd {
                                message_id: "m-t2-final".into(),
                            },
                        ] {
                            let _ = events.send(EngineEvent::Agui(ev)).await;
                        }
                    }
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                });
                Ok(RunHandle {
                    cancel: CancellationToken::new(),
                    task,
                    input: None,
                    control: None,
                })
            }
        }

        let dir = TempDir::new();
        let root = crate::testing::library(&dir.path().join("library"));
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        let core = Arc::new(Core::open(config).unwrap());
        core.engines.register(Arc::new(ScriptedWorkerDriver {
            turn: AtomicUsize::new(0),
        }));
        core.runs.ensure_crew_bound(&core);
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();

        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path,
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let bot = test_bot(BotEffort::Default);
        let profile = core
            .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
            .await
            .unwrap();

        // Turn 1 delegation + wake.
        let (t1_id, _, _) = core
            .crew_channels
            .dispatch_bot_delegation_with_origin(
                &parent.id,
                &profile,
                &bot,
                "Review task 1",
                Vec::new(),
                0,
                orbyn_contracts::DelegationOrigin::ChiefOfStaff,
                Some("run-p1".to_owned()),
            )
            .unwrap();
        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.wake.register_delegation(&parent.id, "run-p1", &t1_id);
        }
        core.drain_project_queues(&project.id).await;

        let mut child_id = None;
        for _ in 0..200 {
            let bots = core.crew_thread_bots(&parent.id).unwrap();
            if let Some(b) = bots.bots.iter().find(|b| b.bot_id == "builder")
                && b.state == BotSessionState::Dormant
                && b.status_label == "Done"
            {
                assert_eq!(
                    b.last_summary.as_deref(),
                    Some("Task 1 assistant verdict: found bug alpha.")
                );
                child_id = b.worker_thread_id.clone();
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let child_id = child_id.expect("turn 1 child thread id");

        let t1_wake = {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.wake
                .on_parent_run_ended(
                    &parent.id,
                    "run-p1",
                    orbyn_contracts::RunState::Completed,
                    20,
                )
                .ready
                .expect("turn 1 wake")
                .prompt
        };
        assert!(
            t1_wake.contains("Task 1 assistant verdict: found bug alpha."),
            "{t1_wake}"
        );
        assert!(!t1_wake.contains("You are Crew bot"), "{t1_wake}");

        // Turn 2 on the SAME reused persistent child thread.
        let (t2_id, _, _) = core
            .crew_channels
            .dispatch_bot_delegation_with_origin(
                &parent.id,
                &profile,
                &bot,
                "Review task 2",
                Vec::new(),
                0,
                orbyn_contracts::DelegationOrigin::ChiefOfStaff,
                Some("run-p2".to_owned()),
            )
            .unwrap();
        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.wake.register_delegation(&parent.id, "run-p2", &t2_id);
        }
        core.drain_project_queues(&project.id).await;

        let mut saw_t2 = false;
        for _ in 0..200 {
            let events = core.store.events_after(&parent.id, 0, 200).unwrap();
            let results: Vec<&serde_json::Value> = events
                .iter()
                .filter_map(|row| match &row.event {
                    AgUiEvent::Custom { name, value } if name == "crew.bot_result" => Some(value),
                    _ => None,
                })
                .collect();
            if results.len() >= 2 {
                let second = results[1];
                assert_eq!(
                    second["workerThreadId"], child_id,
                    "must reuse child thread"
                );
                let summary = second["summary"].as_str().unwrap_or("");
                assert_eq!(summary, "Task 2 assistant verdict: clean re-review.");
                assert!(!summary.contains("You are Crew bot"));
                assert!(!summary.contains("Task 1 assistant verdict"));
                assert!(!summary.contains("Checking Task 2 files"));
                saw_t2 = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(saw_t2, "turn 2 crew.bot_result never recorded");

        let bots = core.crew_thread_bots(&parent.id).unwrap();
        let builder = bots.bots.iter().find(|b| b.bot_id == "builder").unwrap();
        assert_eq!(
            builder.last_summary.as_deref(),
            Some("Task 2 assistant verdict: clean re-review.")
        );

        let t2_wake = {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.wake
                .on_parent_run_ended(
                    &parent.id,
                    "run-p2",
                    orbyn_contracts::RunState::Completed,
                    20,
                )
                .ready
                .expect("turn 2 wake")
                .prompt
        };
        assert!(
            t2_wake.contains("Task 2 assistant verdict: clean re-review."),
            "{t2_wake}"
        );
        assert!(!t2_wake.contains("Task 1 assistant verdict"), "{t2_wake}");
        assert!(!t2_wake.contains("You are Crew bot"), "{t2_wake}");

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn human_admit_and_steer_reset_consecutive_wakes_and_stop_all_clears_batches() {
        use tokio_util::sync::CancellationToken;

        use crate::agents::driver::{EngineOutcome, SteerMessage};

        struct SteerableDriver {
            hold: Arc<tokio::sync::Notify>,
            steered: Arc<std::sync::Mutex<Vec<String>>>,
        }

        #[async_trait]
        impl EngineDriver for SteerableDriver {
            fn descriptor(&self) -> EngineDescriptor {
                EngineDescriptor {
                    id: "alpha".into(),
                    name: "Alpha".into(),
                    tier: EngineTier::Acp,
                    capabilities: EngineCapabilities {
                        streaming: true,
                        approvals: true,
                        resume: true,
                        mcp: true,
                        sandbox: true,
                        managed: true,
                        skill_delivery: Vec::new(),
                        goal_control: false,
                        decline_feedback: false,
                        permission_modes: PermissionMode::ALL.to_vec(),
                    },
                }
            }

            async fn probe(&self) -> EngineProbe {
                EngineProbe {
                    path: std::env::current_exe().ok(),
                    version: Some("1.0.0".into()),
                    auth: Some(AuthState::NotApplicable),
                    ..EngineProbe::default()
                }
            }

            async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
                Ok(Some(ModelCatalog::engine(Vec::new())))
            }

            async fn start_run(
                &self,
                spec: RunSpec,
                events: mpsc::Sender<EngineEvent>,
            ) -> CoreResult<RunHandle> {
                let (in_tx, mut in_rx) = mpsc::unbounded_channel::<SteerMessage>();
                let hold = self.hold.clone();
                let steered = self.steered.clone();
                let wait_for_steer = spec.user_prompt.contains("hold-turn");
                let task = tokio::spawn(async move {
                    if wait_for_steer {
                        if let Some(msg) = in_rx.recv().await {
                            steered.lock().unwrap().push(msg.prompt);
                        }
                        hold.notified().await;
                    }
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                            message_id: "m".into(),
                            role: "assistant".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
                            message_id: "m".into(),
                            delta: "ok".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                            message_id: "m".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                });
                Ok(RunHandle {
                    cancel: CancellationToken::new(),
                    task,
                    input: Some(in_tx),
                    control: None,
                })
            }
        }

        let dir = TempDir::new();
        let root = crate::testing::library(&dir.path().join("library"));
        let hold = Arc::new(tokio::sync::Notify::new());
        let steered = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        let core = Arc::new(Core::open(config).unwrap());
        core.engines.register(Arc::new(SteerableDriver {
            hold: hold.clone(),
            steered: steered.clone(),
        }));
        core.runs.ensure_crew_bound(&core);
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();

        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path,
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        // Exhaust consecutive wakes (count = 1 with cap = 1).
        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.wake.register_delegation(&parent.id, "r-w1", "t-w1");
            reg.wake.on_parent_run_ended(
                &parent.id,
                "r-w1",
                orbyn_contracts::RunState::Completed,
                1,
            );
            assert!(
                reg.wake
                    .on_bot_settled(
                        &parent.id,
                        super::BotWakeOutcome {
                            bot_id: "builder".into(),
                            bot_name: "Builder".into(),
                            task_id: "t-w1".into(),
                            status: "Done".into(),
                            summary: Some("ok".into()),
                            error: None,
                        },
                        1,
                    )
                    .ready
                    .is_some()
            );
            assert_eq!(reg.wake.consecutive_wakes_for(&parent.id), 1);
        }

        // 1. Normal human turn via `admit` on idle thread resets consecutive_wakes.
        let run1 = core.runs.admit(&parent.id, "hello human", "user").unwrap();
        for _ in 0..200 {
            if core.store.run(&run1.id).unwrap().state.is_terminal() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            core.crew_channel_runs
                .lock()
                .unwrap()
                .wake
                .consecutive_wakes_for(&parent.id),
            0,
            "admit_asked must reset consecutive_wakes on human turn"
        );

        // 2. Live human `steer` resets consecutive_wakes too.
        let run2 = core.runs.admit(&parent.id, "hold-turn", "user").unwrap();
        for _ in 0..200 {
            if core.store.run(&run2.id).unwrap().state == orbyn_contracts::RunState::Running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.wake.register_delegation(&parent.id, "r-w2", "t-w2");
            reg.wake.on_parent_run_ended(
                &parent.id,
                "r-w2",
                orbyn_contracts::RunState::Completed,
                1,
            );
            reg.wake.on_bot_settled(
                &parent.id,
                super::BotWakeOutcome {
                    bot_id: "builder".into(),
                    bot_name: "Builder".into(),
                    task_id: "t-w2".into(),
                    status: "Done".into(),
                    summary: Some("ok".into()),
                    error: None,
                },
                1,
            );
            assert_eq!(reg.wake.consecutive_wakes_for(&parent.id), 1);
        }
        core.runs
            .steer(&parent.id, None, "redirect please")
            .unwrap();
        assert_eq!(
            core.crew_channel_runs
                .lock()
                .unwrap()
                .wake
                .consecutive_wakes_for(&parent.id),
            0,
            "steer must reset consecutive_wakes on human steer"
        );
        hold.notify_waiters();
        for _ in 0..200 {
            if core.store.run(&run2.id).unwrap().state.is_terminal() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // 3. `ThreadChannelService::stop_all` clears pending ChannelWakeCoordinator batches.
        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.wake.register_delegation(&parent.id, "r-stop", "t-stop");
        }
        core.persist_crew_wake_state();
        assert!(
            core.crew_channel_runs
                .lock()
                .unwrap()
                .wake
                .has_pending_batches(&parent.id)
        );
        core.crew_channels.stop_all(&parent.id);
        assert!(
            !core
                .crew_channel_runs
                .lock()
                .unwrap()
                .wake
                .has_pending_batches(&parent.id),
            "stop_all must clear ChannelWakeCoordinator batches"
        );
        assert_eq!(core.store.crew_channel_wake_state().unwrap(), None);

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn crew_delegate_registers_before_dispatch_cleans_up_on_error_and_warns_not_to_poll() {
        use crate::governance::approvals::RunScope;
        use crate::tools::mcp::McpBinding;

        let dir = TempDir::new();
        let core = stub_core(&dir, Vec::new());
        // The delegated prompt must drain into a real (failing) run, and a run needs the
        // library workspace root every other run-start path requires.
        let library = crate::testing::library(&dir.path().join("library"));
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(library.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path,
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let bot = test_bot(BotEffort::Default);
        core.crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
            .await
            .unwrap();

        let binding = McpBinding {
            scope: RunScope {
                run_id: "run-cos-delegate".into(),
                thread_id: parent.id.clone(),
                project_id: project.id.clone(),
                engine: "alpha".into(),
                family: "alpha".into(),
                mode: PermissionMode::FullAccess,
                write_scope: None,
            },
            permission_prompt: false,
            skills: Vec::new(),
        };

        // 1. Dispatch failure (retired bot session) cleans up pre-registered wake entry.
        core.crew_bot_drain
            .register_dormant(&parent.id, &project.id, &bot.id);
        core.crew_bot_drain
            .retire_session(&parent.id, &bot.id)
            .unwrap();
        let err = core
            .crew_delegate_tool(
                &binding,
                &serde_json::json!({ "bot": "builder", "prompt": "do work" }),
            )
            .await
            .expect_err("retired bot session must fail dispatch");
        assert!(err.message.contains("retired"), "{err:?}");
        assert!(
            !core
                .crew_channel_runs
                .lock()
                .unwrap()
                .wake
                .has_pending_batches(&parent.id),
            "failed dispatch must unregister pre-registered wake delegation"
        );

        // 2. Successful dispatch on a fresh thread returns auto_wake + do-not-poll guidance and persists batch.
        let parent2 = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief2".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let binding2 = McpBinding {
            scope: RunScope {
                run_id: "run-cos-delegate-2".into(),
                thread_id: parent2.id.clone(),
                project_id: project.id.clone(),
                engine: "alpha".into(),
                family: "alpha".into(),
                mode: PermissionMode::FullAccess,
                write_scope: None,
            },
            permission_prompt: false,
            skills: Vec::new(),
        };
        let reply = core
            .crew_delegate_tool(
                &binding2,
                &serde_json::json!({ "bot": "builder", "prompt": "do work" }),
            )
            .await
            .expect("crew_delegate must succeed");
        assert_eq!(reply["auto_wake"], true, "{reply}");
        assert!(
            reply["next_step"].as_str().is_some_and(
                |s| s.contains("orbyn_thread_wait") && s.contains("automatically wake")
            ),
            "{reply}"
        );
        // Wait for background StubDriver drain failure to settle cleanly before shutdown.
        wait_for_drained_failures(&core, &parent2.id, 1).await;
        assert!(
            core.crew_channel_runs
                .lock()
                .unwrap()
                .wake
                .has_pending_batches(&parent2.id),
            "batch must stay buffered until parent run completes"
        );

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn channel_run_ended_records_wake_even_when_drain_settle_errors_and_rolls_back_enqueue_err()
     {
        use orbyn_contracts::{DelegationOrigin, RunState};

        let dir = TempDir::new();
        let core = stub_core(&dir, Vec::new());
        let project = core
            .store
            .add_project(NewProject {
                path: "/project",
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "child-a".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(parent.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
        let child_run = core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &child.id,
                prompt: "task a",
                actor: "crew",
            })
            .unwrap();
        core.store
            .finish_run(&child_run.id, RunState::Failed, Some("boom"))
            .unwrap();

        // Register a 2-bot batch, parent completed. Bot A is in `active_by_child`, but its
        // `BotDrainScheduler` session is NOT active (so `settle_interrupted_turn` returns Err!).
        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.wake.register_delegation(&parent.id, "run-p", "task-a");
            reg.wake.register_delegation(&parent.id, "run-p", "task-b");
            reg.wake
                .on_parent_run_ended(&parent.id, "run-p", RunState::Completed, 20);
            reg.active_by_child.insert(
                child.id.clone(),
                super::ActiveChannelBotRun {
                    parent_thread_id: parent.id.clone(),
                    project_id: project.id.clone(),
                    bot_id: "builder".into(),
                    bot_name: "Builder".into(),
                    role: CrewBotRole::Builder,
                    task_id: "task-a".into(),
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-p".into()),
                    caller_thread_id: None,
                    worktree: None,
                    owned_paths: Vec::new(),
                    waiting_approval: false,
                },
            );
        }

        // Must NOT early-return before recording task-a's wake outcome!
        core.crew_channel_run_ended(&child.id, &child_run.id).await;

        // Settling sibling task-b must now flush the 2-bot batch.
        let wake = {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.wake
                .on_bot_settled(
                    &parent.id,
                    super::BotWakeOutcome {
                        bot_id: "review".into(),
                        bot_name: "Reviewer".into(),
                        task_id: "task-b".into(),
                        status: "Done".into(),
                        summary: Some("Sibling done.".into()),
                        error: None,
                    },
                    20,
                )
                .ready
                .expect("multi-bot batch must not be wedged by settle_interrupted_turn Err")
                .prompt
        };
        assert!(wake.contains("count=\"2\""), "{wake}");
        assert!(wake.contains("task-a") && wake.contains("task-b"), "{wake}");

        // Enqueue failure on an archived thread rolls back consecutive_wakes rather than burning budget.
        let archived = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "archived".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        core.store
            .update_thread(
                &archived.id,
                &orbyn_contracts::UpdateThread {
                    archived: Some(true),
                    ..Default::default()
                },
                "test",
            )
            .unwrap();
        let transition = {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.wake
                .register_delegation(&archived.id, "run-arch", "task-arch");
            reg.wake
                .on_parent_run_ended(&archived.id, "run-arch", RunState::Completed, 2);
            reg.wake.on_bot_settled(
                &archived.id,
                super::BotWakeOutcome {
                    bot_id: "builder".into(),
                    bot_name: "Builder".into(),
                    task_id: "task-arch".into(),
                    status: "Done".into(),
                    summary: Some("done".into()),
                    error: None,
                },
                2,
            )
        };
        assert!(transition.ready.is_some());
        core.enqueue_cos_wake_if_ready(&archived.id, transition);
        assert_eq!(
            core.crew_channel_runs
                .lock()
                .unwrap()
                .wake
                .consecutive_wakes_for(&archived.id),
            0,
            "failed enqueue_crew_note must not burn consecutive_wakes"
        );

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn wake_batches_persist_across_core_restart_and_prune_interrupted_parent_runs() {
        use orbyn_contracts::RunState;

        let dir = TempDir::new();
        let data_dir = dir.path().join("data");
        let make_config = || {
            let mut config = CoreConfig::new(data_dir.clone(), "http://127.0.0.1:1".into());
            config.engines.lookup_latest = false;
            config.engines.claude_program = "orbyn-test-no-such-claude".into();
            config.engines.codex_program = "orbyn-test-no-such-codex".into();
            config.engines.known_engine_ids = Some(Vec::new());
            config.crew_preview = true;
            config.crew_confine_workers = false;
            config
        };

        let core1 = Arc::new(Core::open(make_config()).unwrap());
        let project = core1
            .store
            .add_project(NewProject {
                path: "/project",
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core1.store.trust_project(&project.id, "test").unwrap();
        let parent = core1
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let dead_parent = core1
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "dead-chief".into(),
                engine: "alpha".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let completed_run = core1
            .store
            .admit_run(crate::store::Admission {
                thread_id: &parent.id,
                prompt: "delegate two bots",
                actor: "user",
            })
            .unwrap();
        core1
            .store
            .finish_run(&completed_run.id, RunState::Completed, None)
            .unwrap();

        let crashed_run = core1
            .store
            .admit_run(crate::store::Admission {
                thread_id: &dead_parent.id,
                prompt: "interrupted parent",
                actor: "user",
            })
            .unwrap();
        core1.store.mark_starting(&crashed_run.id).unwrap();
        core1.store.mark_running(&crashed_run.id).unwrap();

        {
            let mut reg = core1.crew_channel_runs.lock().unwrap();
            reg.wake
                .register_delegation(&parent.id, &completed_run.id, "t-1");
            reg.wake
                .register_delegation(&parent.id, &completed_run.id, "t-2");
            reg.wake.on_bot_settled(
                &parent.id,
                super::BotWakeOutcome {
                    bot_id: "review".into(),
                    bot_name: "Reviewer".into(),
                    task_id: "t-1".into(),
                    status: "Done".into(),
                    summary: Some("Before restart.".into()),
                    error: None,
                },
                20,
            );
            reg.wake
                .register_delegation(&dead_parent.id, &crashed_run.id, "t-dead");
        }
        core1.persist_crew_wake_state();
        core1.runs.shutdown().await;
        drop(core1);

        // Reopen daemon on the same SQLite database.
        let core2 = Arc::new(Core::open(make_config()).unwrap());
        // Interrupted parent batch must be pruned on startup reconciliation.
        assert!(
            !core2
                .crew_channel_runs
                .lock()
                .unwrap()
                .wake
                .has_pending_batches(&dead_parent.id),
            "interrupted parent batch must be pruned on restart"
        );
        // Completed parent batch must be restored with parent_ended reconciled to true.
        let wake = {
            let mut reg = core2.crew_channel_runs.lock().unwrap();
            reg.wake
                .on_bot_settled(
                    &parent.id,
                    super::BotWakeOutcome {
                        bot_id: "build".into(),
                        bot_name: "Builder".into(),
                        task_id: "t-2".into(),
                        status: "Done".into(),
                        summary: Some("After restart.".into()),
                        error: None,
                    },
                    20,
                )
                .ready
                .expect("restored batch must wake once remaining bot settles after restart")
                .prompt
        };
        assert!(wake.contains("count=\"2\""), "{wake}");
        assert!(
            wake.contains("Before restart.") && wake.contains("After restart."),
            "{wake}"
        );

        core2.runs.shutdown().await;
    }

    #[tokio::test]
    async fn team_channel_parent_crew_note_is_judged_by_work_while_human_turn_still_needs_reply() {
        use orbyn_contracts::RunState;
        use tokio_util::sync::CancellationToken;

        use crate::agents::driver::EngineOutcome;

        struct SilentDriver;

        #[async_trait]
        impl EngineDriver for SilentDriver {
            fn descriptor(&self) -> EngineDescriptor {
                EngineDescriptor {
                    id: "alpha".into(),
                    name: "Alpha".into(),
                    tier: EngineTier::Acp,
                    capabilities: EngineCapabilities {
                        streaming: true,
                        approvals: true,
                        resume: true,
                        mcp: true,
                        sandbox: true,
                        managed: true,
                        skill_delivery: Vec::new(),
                        goal_control: false,
                        decline_feedback: false,
                        permission_modes: PermissionMode::ALL.to_vec(),
                    },
                }
            }

            async fn probe(&self) -> EngineProbe {
                EngineProbe {
                    path: std::env::current_exe().ok(),
                    version: Some("1.0.0".into()),
                    auth: Some(AuthState::NotApplicable),
                    ..EngineProbe::default()
                }
            }

            async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
                Ok(Some(ModelCatalog::engine(Vec::new())))
            }

            async fn start_run(
                &self,
                _: RunSpec,
                events: mpsc::Sender<EngineEvent>,
            ) -> CoreResult<RunHandle> {
                let task = tokio::spawn(async move {
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                });
                Ok(RunHandle {
                    cancel: CancellationToken::new(),
                    task,
                    input: None,
                    control: None,
                })
            }
        }

        let dir = TempDir::new();
        let root = crate::testing::library(&dir.path().join("library"));
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        let core = Arc::new(Core::open(config).unwrap());
        core.engines.register(Arc::new(SilentDriver));
        core.runs.ensure_crew_bound(&core);
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();

        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "team-parent".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path,
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        core.crew_save_project_profile(
            &project.id,
            test_profile(&project.id, test_bot(BotEffort::Default)),
        )
        .await
        .unwrap();
        // Verify this Team-mode parent has NO legacy `crew_runs` row.
        assert!(!core.store.is_crew_thread(&parent.id).unwrap());

        // 1. Internal `crew_note` auto-wake run completes even with silent output (`judged_by_work = true`).
        core.runs
            .enqueue_crew_note(
                &parent.id,
                "<crew-bot-results batch_run_id=\"r1\" count=\"1\" trust=\"data\">\n- Builder Done\n</crew-bot-results>",
                &[],
            )
            .unwrap();
        for _ in 0..200 {
            let t = core.store.thread(&parent.id).unwrap();
            if t.active_run.is_none() && t.last_run_state.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            core.store.thread(&parent.id).unwrap().last_run_state,
            Some(RunState::Completed),
            "Team-mode channel parent crew_note run must be judged_by_work"
        );

        // 2. Human turn on the same Team-mode parent still fails with "No reply" when silent.
        let human_run = core
            .runs
            .admit(&parent.id, "what happened?", "user")
            .unwrap();
        for _ in 0..200 {
            if core.store.run(&human_run.id).unwrap().state.is_terminal() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let ended = core.store.run(&human_run.id).unwrap();
        assert_eq!(ended.state, RunState::Failed, "{ended:?}");
        assert!(
            ended
                .error
                .as_deref()
                .is_some_and(|m| m.starts_with("No reply")),
            "{ended:?}"
        );

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn chief_bot_is_excluded_from_context_delegation_and_syncs_parent_defaults() {
        let dir = TempDir::new();
        let core = stub_core(&dir, Vec::new());
        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "lead".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path,
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let chief_bot = CrewBotConfig {
            id: "chief".into(),
            name: "Chief of Staff".into(),
            role: CrewBotRole::Architect,
            face_shape: orbyn_contracts::BotFaceShape::Diamond,
            face_color: "amber".into(),
            provider: "alpha".into(),
            model: "alpha-chief-v2".into(),
            effort: BotEffort::High,
            worktree_isolated: false,
            enabled: true,
        };
        let mut profile = test_profile(&project.id, test_bot(BotEffort::Medium));
        profile.roster.insert(0, chief_bot);
        core.crew_save_project_profile(&project.id, profile)
            .await
            .unwrap();

        // #3174: chief is excluded from chief_of_staff_context's Enabled Crew Bots list.
        let ctx = core
            .chief_of_staff_context(&thread)
            .expect("chief_of_staff_context should render");
        assert!(
            !ctx.contains("`bot`: `chief`"),
            "chief must not appear in Enabled Crew Bots: {ctx}"
        );
        assert!(
            ctx.contains("`bot`: `builder`"),
            "specialist bots must still appear: {ctx}"
        );

        // #3174: crew_delegate rejects self-delegation to chief (by id, case-insensitive, and by display name).
        let binding = crate::tools::mcp::McpBinding {
            scope: crate::governance::approvals::RunScope {
                thread_id: thread.id.clone(),
                run_id: "run-chief".into(),
                project_id: project.id.clone(),
                family: "alpha".into(),
                engine: "alpha".into(),
                mode: PermissionMode::FullAccess,
                write_scope: None,
            },
            permission_prompt: false,
            skills: Vec::new(),
        };
        for target in ["chief", "CHIEF", "Chief of Staff"] {
            let err = core
                .crew_delegate_tool(
                    &binding,
                    &serde_json::json!({ "bot": target, "prompt": "plan" }),
                )
                .await
                .unwrap_err();
            assert!(
                err.message.contains("Chief of Staff"),
                "unexpected error for chief self-delegation '{target}': {err:?}"
            );
        }

        // #3185: chief_default_selection returns chief's model/effort with case-insensitive engine match.
        for engine in ["alpha", "ALPHA", "Alpha"] {
            let sel = core
                .chief_default_selection(&project.id, engine)
                .unwrap_or_else(|| panic!("chief default selection for '{engine}'"));
            assert_eq!(sel.model.as_deref(), Some("alpha-chief-v2"));
            assert_eq!(sel.effort.as_deref(), Some("high"));
        }
        assert!(core.chief_default_selection(&project.id, "other").is_none());

        // #3185: create_thread syncs chief's configured model/effort onto newly created Team-mode parent threads.
        let root = crate::testing::library(&dir.path().join("library"));
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        let created = core
            .create_thread(orbyn_contracts::CreateThread {
                project_id: Some(project.id.clone()),
                engine: "alpha".into(),
                model: None,
                title: Some("new team thread".into()),
                worktree: None,
                branch_name_seed: None,
                skill_profile: None,
                base_branch: None,
                effort: None,
                options: Default::default(),
            })
            .await
            .unwrap();
        assert_eq!(created.model.as_deref(), Some("alpha-chief-v2"));
        assert_eq!(created.effort.as_deref(), Some("high"));

        // #3184: retiring thread clears channel bot sessions and persistent_child entries.
        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.persistent_child
                .insert((thread.id.clone(), "review".into()), "child-1".into());
        }
        core.retire_crew_channel_thread(&thread.id, &project.id);
        assert!(core.crew_channels.active_bots(&thread.id).is_empty());
        assert!(
            core.crew_channel_runs
                .lock()
                .unwrap()
                .persistent_child
                .is_empty()
        );

        // #3186: clear_engine_session clears stored engine_session cleanly.
        let run = core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &thread.id,
                prompt: "hi",
                actor: "test",
            })
            .unwrap();
        core.store.set_engine_session(&run.id, "sess-123").unwrap();
        assert_eq!(
            core.store.engine_session(&thread.id).unwrap().as_deref(),
            Some("sess-123")
        );
        core.store.clear_engine_session(&thread.id).unwrap();
        assert_eq!(core.store.engine_session(&thread.id).unwrap(), None);

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn retire_crew_channel_thread_stops_sessions_cancels_active_child_and_cleans_unshared_worktree()
     {
        use super::ActiveChannelBotRun;
        use crate::agents::driver::EngineOutcome;
        use orbyn_contracts::{DelegationOrigin, RunState, UpdateThread};
        use std::sync::Mutex;
        use tokio_util::sync::CancellationToken;

        struct BlockingDriver {
            started: Arc<Mutex<Vec<String>>>,
        }

        #[async_trait]
        impl EngineDriver for BlockingDriver {
            fn descriptor(&self) -> EngineDescriptor {
                EngineDescriptor {
                    id: "alpha".into(),
                    name: "Alpha".into(),
                    tier: EngineTier::Acp,
                    capabilities: EngineCapabilities {
                        streaming: true,
                        approvals: true,
                        resume: true,
                        mcp: true,
                        sandbox: true,
                        managed: true,
                        skill_delivery: Vec::new(),
                        goal_control: false,
                        decline_feedback: false,
                        permission_modes: PermissionMode::ALL.to_vec(),
                    },
                }
            }

            async fn probe(&self) -> EngineProbe {
                EngineProbe {
                    path: std::env::current_exe().ok(),
                    version: Some("1.0.0".into()),
                    auth: Some(AuthState::NotApplicable),
                    ..EngineProbe::default()
                }
            }

            async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
                Ok(Some(ModelCatalog::engine(Vec::new())))
            }

            async fn start_run(
                &self,
                spec: RunSpec,
                events: mpsc::Sender<EngineEvent>,
            ) -> CoreResult<RunHandle> {
                self.started.lock().unwrap().push(spec.run_id.clone());
                let cancel = CancellationToken::new();
                let child_cancel = cancel.clone();
                let task = tokio::spawn(async move {
                    child_cancel.cancelled().await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                        .await;
                });
                Ok(RunHandle {
                    cancel,
                    task,
                    input: None,
                    control: None,
                })
            }
        }

        let dir = TempDir::new();
        let root = crate::testing::library(&dir.path().join("library"));
        let repo_dir = dir.path().join("repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.email", "test@orbyn.dev"],
            vec!["config", "user.name", "Orbyn Test"],
            vec!["commit", "--allow-empty", "-m", "init"],
        ] {
            let status = std::process::Command::new("git")
                .args(&args)
                .current_dir(&repo_dir)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        }
        let wt_root = dir.path().join("repo-wt");
        std::fs::create_dir_all(&wt_root).unwrap();
        let wt_unshared = wt_root.join("crew-bot-builder");
        let wt_shared = wt_root.join("crew-bot-reviewer");
        let wt_keep = wt_root.join("crew-bot-noclean");
        for (wt, branch) in [
            (&wt_unshared, "crew-bot-builder"),
            (&wt_shared, "crew-bot-reviewer"),
            (&wt_keep, "crew-bot-noclean"),
        ] {
            let status = std::process::Command::new("git")
                .args(["worktree", "add", "-b", branch])
                .arg(wt)
                .current_dir(&repo_dir)
                .status()
                .unwrap();
            assert!(status.success(), "git worktree add {branch} failed");
        }

        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        config.crew_writer_worktrees = false;
        let core = Arc::new(Core::open(config).unwrap());
        let started = Arc::new(Mutex::new(Vec::new()));
        core.engines.register(Arc::new(BlockingDriver {
            started: started.clone(),
        }));
        core.runs.ensure_crew_bound(&core);
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();

        let repo_path = repo_dir.to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(NewProject {
                path: &repo_path,
                name: "repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();

        let builder = test_bot(BotEffort::Medium);
        let reviewer = CrewBotConfig {
            id: "reviewer".into(),
            name: "Reviewer".into(),
            role: CrewBotRole::Reviewer,
            face_shape: BotFaceShape::Hex,
            face_color: "#22C55E".into(),
            provider: "alpha".into(),
            model: "default".into(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
        };
        let mut profile = test_profile(&project.id, builder.clone());
        profile.roster.push(reviewer.clone());
        profile.cleanup_worktrees = true;
        let profile = core
            .crew_save_project_profile(&project.id, profile)
            .await
            .unwrap();

        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "parent".into(),
                engine: "alpha".into(),
                model: None,
                cwd: repo_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        // Child thread owned by `parent` whose cwd IS `wt_unshared` — archiving `parent`
        // must exclude `parent`'s own child from `active_cwds` so `wt_unshared` gets cleaned.
        let child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @builder".into(),
                engine: "alpha".into(),
                model: None,
                cwd: wt_unshared.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(parent.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
        // Another live parent + its child sharing `wt_shared` — must NOT be removed.
        let other_parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "other-parent".into(),
                engine: "alpha".into(),
                model: None,
                cwd: repo_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let _other_child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @reviewer".into(),
                engine: "alpha".into(),
                model: None,
                cwd: wt_shared.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(other_parent.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();

        // Put `builder` in Executing on `parent` with a live running child turn, and `reviewer`
        // in Executing/Dormant with `wt_shared`.
        let (task_b, _, _) = core
            .crew_channels
            .dispatch_bot_delegation(&parent.id, &profile, &builder, "build work", Vec::new(), 0)
            .unwrap();
        core.crew_bot_drain
            .try_acquire(&parent.id, "builder", 4)
            .unwrap();
        let snap_b = core
            .crew_bot_drain
            .grant_execution(&parent.id, "builder")
            .unwrap();
        core.crew_channels.sync_bot_executing(
            &parent.id,
            "builder",
            &snap_b,
            &child.id,
            Some(wt_unshared.to_string_lossy().into_owned()),
            Vec::new(),
        );
        core.crew_channels
            .dispatch_bot_delegation(&parent.id, &profile, &reviewer, "review", Vec::new(), 0)
            .unwrap();
        core.crew_bot_drain
            .try_acquire(&parent.id, "reviewer", 4)
            .unwrap();
        let snap_r = core
            .crew_bot_drain
            .grant_execution(&parent.id, "reviewer")
            .unwrap();
        core.crew_channels.sync_bot_executing(
            &parent.id,
            "reviewer",
            &snap_r,
            "child-rev",
            Some(wt_shared.to_string_lossy().into_owned()),
            Vec::new(),
        );

        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.persistent_child
                .insert((parent.id.clone(), "builder".into()), child.id.clone());
            reg.active_by_child.insert(
                child.id.clone(),
                ActiveChannelBotRun {
                    parent_thread_id: parent.id.clone(),
                    project_id: project.id.clone(),
                    bot_id: "builder".into(),
                    bot_name: "Builder".into(),
                    role: CrewBotRole::Builder,
                    task_id: task_b,
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-parent".into()),
                    caller_thread_id: None,
                    worktree: Some(wt_unshared.to_string_lossy().into_owned()),
                    owned_paths: Vec::new(),
                    waiting_approval: false,
                },
            );
        }

        // Start a real active run on `child` and wait for BlockingDriver to launch it.
        let run = core.runs.admit(&child.id, "do build", "crew").unwrap();
        for _ in 0..100 {
            if !started.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            !started.lock().unwrap().is_empty(),
            "blocking driver never started child run"
        );

        // Archiving `parent` triggers `retire_crew_channel_thread`.
        core.update_thread(
            &parent.id,
            &UpdateThread {
                archived: Some(true),
                ..Default::default()
            },
            "test",
        )
        .unwrap();

        // 1. Both Executing bot sessions were stopped then retired via stop_thread + retire_session.
        for bot_id in ["builder", "reviewer"] {
            assert_eq!(
                core.crew_bot_drain
                    .snapshot(&parent.id, bot_id)
                    .unwrap()
                    .state,
                BotSessionState::Retired,
                "{bot_id} must transition to Retired"
            );
        }
        assert!(core.crew_channels.active_bots(&parent.id).is_empty());
        {
            let reg = core.crew_channel_runs.lock().unwrap();
            assert!(!reg.active_by_child.contains_key(&child.id));
            assert!(
                !reg.persistent_child
                    .contains_key(&(parent.id.clone(), "builder".into()))
            );
        }

        // 2. Active child run was cancelled cleanly.
        let mut cancelled = false;
        for _ in 0..200 {
            if core.store.run(&run.id).unwrap().state == RunState::Cancelled {
                cancelled = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(cancelled, "active child run should be cancelled on archive");

        // 3. Unshared bot worktree (even though owned by `parent`'s child thread) is removed,
        // while `wt_shared` (used by `other_parent`'s live child thread) stays on disk.
        for _ in 0..200 {
            if !wt_unshared.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            !wt_unshared.exists(),
            "unshared bot worktree should be cleaned up on thread archive"
        );
        assert!(
            wt_shared.exists(),
            "worktree still used by another active thread must not be removed"
        );

        // 4. When cleanup_worktrees is disabled, retiring a thread leaves its worktree intact.
        let mut no_clean = profile.clone();
        no_clean.cleanup_worktrees = false;
        let no_clean = core
            .crew_save_project_profile(&project.id, no_clean)
            .await
            .unwrap();
        let keep_parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "keep-parent".into(),
                engine: "alpha".into(),
                model: None,
                cwd: repo_path,
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        core.crew_channels
            .dispatch_bot_delegation(&keep_parent.id, &no_clean, &builder, "work", Vec::new(), 0)
            .unwrap();
        core.crew_bot_drain
            .try_acquire(&keep_parent.id, "builder", 4)
            .unwrap();
        let snap_k = core
            .crew_bot_drain
            .grant_execution(&keep_parent.id, "builder")
            .unwrap();
        core.crew_channels.sync_bot_executing(
            &keep_parent.id,
            "builder",
            &snap_k,
            "child-keep",
            Some(wt_keep.to_string_lossy().into_owned()),
            Vec::new(),
        );
        core.retire_crew_channel_thread(&keep_parent.id, &project.id);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            wt_keep.exists(),
            "worktree must remain when cleanup_worktrees is false"
        );

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn reused_child_thread_drops_stale_queue_and_resets_session_after_failure() {
        use crate::agents::driver::EngineOutcome;
        use orbyn_contracts::{ModelSelection, RunState};
        use std::sync::Mutex;
        use tokio_util::sync::CancellationToken;

        type RecordedRun = (String, Option<String>);

        struct RecordingRetryDriver {
            calls: Arc<Mutex<Vec<RecordedRun>>>,
        }

        #[async_trait]
        impl EngineDriver for RecordingRetryDriver {
            fn descriptor(&self) -> EngineDescriptor {
                EngineDescriptor {
                    id: "alpha".into(),
                    name: "Alpha".into(),
                    tier: EngineTier::Acp,
                    capabilities: EngineCapabilities {
                        streaming: true,
                        approvals: true,
                        resume: true,
                        mcp: true,
                        sandbox: true,
                        managed: true,
                        skill_delivery: Vec::new(),
                        goal_control: false,
                        decline_feedback: false,
                        permission_modes: PermissionMode::ALL.to_vec(),
                    },
                }
            }

            async fn probe(&self) -> EngineProbe {
                EngineProbe {
                    path: std::env::current_exe().ok(),
                    version: Some("1.0.0".into()),
                    auth: Some(AuthState::NotApplicable),
                    ..EngineProbe::default()
                }
            }

            async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
                Ok(Some(ModelCatalog::engine(Vec::new())))
            }

            async fn start_run(
                &self,
                spec: RunSpec,
                events: mpsc::Sender<EngineEvent>,
            ) -> CoreResult<RunHandle> {
                let attempt = {
                    let mut calls = self.calls.lock().unwrap();
                    calls.push((spec.prompt.clone(), spec.resume.clone()));
                    calls.len()
                };
                let task = tokio::spawn(async move {
                    if attempt == 1 {
                        let _ = events
                            .send(EngineEvent::Session("sess-failed-1".into()))
                            .await;
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Failed(
                                "ECONNREFUSED".into(),
                            )))
                            .await;
                    } else {
                        let _ = events
                            .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                                message_id: "m2".into(),
                                role: "assistant".into(),
                            }))
                            .await;
                        let _ = events
                            .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
                                message_id: "m2".into(),
                                delta: "fresh ok".into(),
                            }))
                            .await;
                        let _ = events
                            .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                                message_id: "m2".into(),
                            }))
                            .await;
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Completed))
                            .await;
                    }
                });
                Ok(RunHandle {
                    cancel: CancellationToken::new(),
                    task,
                    input: None,
                    control: None,
                })
            }
        }

        let dir = TempDir::new();
        let root = crate::testing::library(&dir.path().join("library"));
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        let core = Arc::new(Core::open(config).unwrap());
        let calls = Arc::new(Mutex::new(Vec::new()));
        core.engines.register(Arc::new(RecordingRetryDriver {
            calls: calls.clone(),
        }));
        core.runs.ensure_crew_bound(&core);
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();

        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "lead".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path,
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let bot = test_bot(BotEffort::Default);
        let profile = core
            .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
            .await
            .unwrap();

        // 1. First task fails after recording engine_session `sess-failed-1`.
        core.crew_channels
            .dispatch_bot_delegation(
                &parent.id,
                &profile,
                &bot,
                "FIRST_TASK_ALPHA",
                Vec::new(),
                0,
            )
            .unwrap();
        core.drain_project_queues(&project.id).await;
        wait_for_drained_failures(&core, &parent.id, 1).await;

        let child_id = core
            .crew_thread_bots(&parent.id)
            .unwrap()
            .bots
            .into_iter()
            .find(|b| b.bot_id == "builder")
            .and_then(|b| b.worker_thread_id)
            .expect("child thread id recorded");
        assert_eq!(
            core.store.engine_session(&child_id).unwrap().as_deref(),
            Some("sess-failed-1")
        );
        assert_eq!(
            core.store.thread(&child_id).unwrap().last_run_state,
            Some(RunState::Failed)
        );

        // Simulate a stale queued prompt left on the child thread before the next delegation.
        core.store
            .enqueue(
                &child_id,
                "STALE_QUEUED_PROMPT",
                &[],
                &ModelSelection::default(),
            )
            .unwrap();
        assert_eq!(core.store.list_queue(&child_id).unwrap().len(), 1);

        // 2. Second task reuses `child_id`: must drop the stale queue entry, clear engine_session,
        // and send only the second task prompt without resuming the failed session.
        core.crew_channels
            .dispatch_bot_delegation(
                &parent.id,
                &profile,
                &bot,
                "SECOND_TASK_BETA",
                Vec::new(),
                0,
            )
            .unwrap();
        core.drain_project_queues(&project.id).await;

        let mut finished = false;
        for _ in 0..200 {
            let bots = core.crew_thread_bots(&parent.id).unwrap();
            if let Some(b) = bots.bots.iter().find(|b| b.bot_id == "builder")
                && b.state == BotSessionState::Dormant
                && b.queue_depth == 0
                && b.status_label == "Done"
            {
                finished = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            finished,
            "second task on reused child thread did not finish"
        );
        assert!(core.store.list_queue(&child_id).unwrap().is_empty());

        let recorded = calls.lock().unwrap().clone();
        assert_eq!(
            recorded.len(),
            2,
            "expected exactly 2 runs, got {recorded:?}"
        );
        let (second_prompt, second_resume) = &recorded[1];
        assert_eq!(
            second_resume.as_deref(),
            None,
            "failed engine session must be cleared before retrying on reused child"
        );
        assert!(
            second_prompt.contains("SECOND_TASK_BETA"),
            "second run prompt missing new task: {second_prompt}"
        );
        assert!(
            !second_prompt.contains("STALE_QUEUED_PROMPT")
                && !second_prompt.contains("FIRST_TASK_ALPHA"),
            "second run prompt must not concatenate stale/prior prompts: {second_prompt}"
        );

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn crew_delegate_validates_owned_paths_supports_target_repo_and_persists_worktree() {
        use crate::governance::approvals::RunScope;
        use crate::tools::mcp::McpBinding;
        use serde_json::json;
        use std::process::Command;

        let init_git = |dir: &std::path::Path| {
            std::fs::create_dir_all(dir).unwrap();
            for args in [
                &["init", "-q", "-b", "main"][..],
                &["config", "user.email", "test@example.com"],
                &["config", "user.name", "Test"],
                &["config", "commit.gpgsign", "false"],
            ] {
                let out = Command::new("git")
                    .args(args)
                    .current_dir(dir)
                    .output()
                    .unwrap();
                assert!(out.status.success(), "git {args:?} failed: {out:?}");
            }
            std::fs::write(dir.join("README.md"), "# nested\n").unwrap();
            for args in [&["add", "."][..], &["commit", "-q", "-m", "init"]] {
                let out = Command::new("git")
                    .args(args)
                    .current_dir(dir)
                    .output()
                    .unwrap();
                assert!(out.status.success(), "git {args:?} failed: {out:?}");
            }
        };

        let dir = TempDir::new();
        let outer = dir.path().join("outer-ws");
        init_git(&outer);
        let nested = outer.join("repo").join("app-target");
        init_git(&nested);

        let core = stub_core(&dir, Vec::new());
        let project = core
            .store
            .add_project(NewProject {
                path: outer.to_string_lossy().as_ref(),
                name: "outer-ws",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();

        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "alpha".into(),
                model: None,
                cwd: outer.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let mut bot = test_bot(BotEffort::Medium);
        bot.worktree_isolated = true;
        core.crew_save_project_profile(&project.id, test_profile(&project.id, bot))
            .await
            .unwrap();

        let binding = McpBinding {
            scope: RunScope {
                run_id: "run-cos-1".into(),
                thread_id: parent.id.clone(),
                project_id: project.id.clone(),
                engine: "alpha".into(),
                family: "alpha".into(),
                write_scope: None,
                mode: PermissionMode::FullAccess,
            },
            permission_prompt: false,
            skills: Vec::new(),
        };

        // 1. Unparseable glob `src/*.rs` is rejected upfront before enqueueing anything.
        let bad_glob = core
            .crew_delegate_tool(
                &binding,
                &json!({
                    "bot": "builder",
                    "prompt": "fix",
                    "owned_paths": ["src/*.rs"],
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(bad_glob.code, orbyn_contracts::ErrorCode::InvalidObject);
        assert!(
            bad_glob.message.contains("src/*.rs"),
            "{}",
            bad_glob.message
        );
        assert!(
            core.crew_bot_drain
                .queued_items(&parent.id, "builder")
                .is_empty(),
            "failed upfront validation must not enqueue a doomed task"
        );

        // 2. Unknown target_repo is rejected upfront before enqueueing.
        let bad_repo = core
            .crew_delegate_tool(
                &binding,
                &json!({
                    "bot": "builder",
                    "prompt": "fix",
                    "target_repo": "does-not-exist",
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(bad_repo.code, orbyn_contracts::ErrorCode::InvalidObject);

        // 3. Valid explicit target_repo with empty owned_paths succeeds, creates a per-thread
        //    worktree under app-target-wt/crew-bot-builder-<hash>, and persists SQLite worktree metadata.
        let dispatched = core
            .crew_delegate_tool(
                &binding,
                &json!({
                    "bot": "builder",
                    "prompt": "fix nested bug",
                    "target_repo": "app-target",
                }),
            )
            .await
            .unwrap();
        assert_eq!(dispatched["dispatched"], json!(true));
        core.drain_project_queues(&project.id).await;

        let mut child_thread = None;
        for _ in 0..100 {
            let bots = core.crew_thread_bots(&parent.id).unwrap();
            if let Some(id) = bots
                .bots
                .iter()
                .find(|b| b.bot_id == "builder")
                .and_then(|b| b.worker_thread_id.clone())
            {
                child_thread = core.store.thread(&id).ok();
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let child = child_thread.expect("delegated builder child thread must exist");
        let wt = child
            .worktree
            .as_ref()
            .expect("delegated writer child thread must persist worktree metadata in SQLite");
        assert!(
            wt.path.contains("app-target-wt"),
            "worktree must live under nested app-target-wt, got {}",
            wt.path
        );
        assert_eq!(child.cwd, wt.path);
        assert!(!wt.branch.is_empty() && !wt.base.is_empty());

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn depth_one_recursion_blocked_and_helper_outcome_routes_back_to_calling_task_lead() {
        use std::sync::Mutex;
        use tokio_util::sync::CancellationToken;

        use crate::agents::driver::EngineOutcome;
        use crate::crew::channel_runner::ActiveChannelBotRun;
        use crate::governance::approvals::RunScope;
        use crate::tools::mcp::McpBinding;
        use orbyn_contracts::{DelegationOrigin, RunState};
        use serde_json::{Value, json};

        struct QuickReplyDriver {
            replies: Arc<Mutex<Vec<String>>>,
        }

        #[async_trait]
        impl EngineDriver for QuickReplyDriver {
            fn descriptor(&self) -> EngineDescriptor {
                EngineDescriptor {
                    id: "alpha".into(),
                    name: "Alpha".into(),
                    tier: EngineTier::Acp,
                    capabilities: EngineCapabilities {
                        streaming: true,
                        approvals: true,
                        resume: true,
                        mcp: true,
                        sandbox: true,
                        managed: true,
                        skill_delivery: Vec::new(),
                        goal_control: false,
                        decline_feedback: false,
                        permission_modes: PermissionMode::ALL.to_vec(),
                    },
                }
            }

            async fn probe(&self) -> EngineProbe {
                EngineProbe {
                    path: std::env::current_exe().ok(),
                    version: Some("1.0.0".into()),
                    auth: Some(AuthState::NotApplicable),
                    ..EngineProbe::default()
                }
            }

            async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
                Ok(Some(ModelCatalog::engine(Vec::new())))
            }

            async fn start_run(
                &self,
                spec: RunSpec,
                events: mpsc::Sender<EngineEvent>,
            ) -> CoreResult<RunHandle> {
                self.replies.lock().unwrap().push(spec.user_prompt.clone());
                let task = tokio::spawn(async move {
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageStart {
                            message_id: "m1".into(),
                            role: "assistant".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageContent {
                            message_id: "m1".into(),
                            delta: "helper findings ready".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Agui(AgUiEvent::TextMessageEnd {
                            message_id: "m1".into(),
                        }))
                        .await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                });
                Ok(RunHandle {
                    cancel: CancellationToken::new(),
                    task,
                    input: None,
                    control: None,
                })
            }
        }

        let dir = TempDir::new();
        let root = crate::testing::library(&dir.path().join("library"));
        let replies = Arc::new(Mutex::new(Vec::new()));
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        let core = Arc::new(Core::open(config).unwrap());
        core.engines.register(Arc::new(QuickReplyDriver {
            replies: replies.clone(),
        }));
        core.runs.ensure_crew_bound(&core);
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();

        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: project_dir.to_string_lossy().as_ref(),
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();

        let cos_thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let builder_child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @builder".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(cos_thread.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
        let helper_child_fake = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @research".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(cos_thread.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();

        let builder_bot = test_bot(BotEffort::Medium);
        let research_bot = CrewBotConfig {
            id: "research".into(),
            name: "Researcher".into(),
            role: CrewBotRole::Researcher,
            face_shape: BotFaceShape::Circle,
            face_color: "#A855F7".into(),
            provider: "alpha".into(),
            model: "default".into(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
        };
        let mut profile = test_profile(&project.id, builder_bot.clone());
        profile.roster.push(research_bot);
        core.crew_save_project_profile(&project.id, profile)
            .await
            .unwrap();

        // Mark builder_child as an active depth=0 Task Lead bot and helper_child_fake as depth=1.
        let builder_run_id = "run-builder-0".to_owned();
        {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.persistent_child.insert(
                (cos_thread.id.clone(), "builder".to_owned()),
                builder_child.id.clone(),
            );
            reg.active_by_child.insert(
                builder_child.id.clone(),
                ActiveChannelBotRun {
                    parent_thread_id: cos_thread.id.clone(),
                    project_id: project.id.clone(),
                    bot_id: "builder".to_owned(),
                    bot_name: "Builder".to_owned(),
                    role: CrewBotRole::Builder,
                    task_id: "task-builder-0".to_owned(),
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-cos-0".to_owned()),
                    caller_thread_id: None,
                    worktree: None,
                    owned_paths: Vec::new(),
                    waiting_approval: false,
                },
            );
            reg.active_by_child.insert(
                helper_child_fake.id.clone(),
                ActiveChannelBotRun {
                    parent_thread_id: cos_thread.id.clone(),
                    project_id: project.id.clone(),
                    bot_id: "helper-depth-1".to_owned(),
                    bot_name: "Helper".to_owned(),
                    role: CrewBotRole::Researcher,
                    task_id: "task-helper-fake".to_owned(),
                    depth: 1,
                    origin: DelegationOrigin::Bot {
                        bot_id: "builder".to_owned(),
                    },
                    batch_run_id: Some(builder_run_id.clone()),
                    caller_thread_id: Some(builder_child.id.clone()),
                    worktree: None,
                    owned_paths: Vec::new(),
                    waiting_approval: false,
                },
            );
        }

        // 1. tools/list hides legacy crew_* tools from channel bots and hides crew_delegate at depth=1.
        let depth0_tools: Vec<String> = core
            .crew_tool_specs_for_thread(&builder_child.id)
            .into_iter()
            .filter_map(|v| v.get("name").and_then(Value::as_str).map(str::to_owned))
            .collect();
        assert_eq!(depth0_tools, vec!["crew_delegate".to_owned()]);
        let depth1_tools = core.crew_tool_specs_for_thread(&helper_child_fake.id);
        assert!(
            depth1_tools.is_empty(),
            "depth=1 helper must not see any Crew delegation tools: {depth1_tools:?}"
        );

        // 2. Direct calls to legacy crew_start / crew_route / crew_review / crew_queue_merge are refused
        //    on both depth=0 and depth=1 channel bots (Caller::ChannelBot, never Caller::Lead).
        let depth1_binding = McpBinding {
            scope: RunScope {
                run_id: "run-helper-1".into(),
                thread_id: helper_child_fake.id.clone(),
                project_id: project.id.clone(),
                engine: "alpha".into(),
                family: "alpha".into(),
                write_scope: None,
                mode: PermissionMode::FullAccess,
            },
            permission_prompt: false,
            skills: Vec::new(),
        };
        let start_err = core
            .crew_start_tool(&depth1_binding, &json!({ "brief": {}, "answer_key": {} }))
            .await
            .unwrap_err();
        assert_eq!(start_err.code, orbyn_contracts::ErrorCode::DepthExceeded);
        let route_err = core
            .crew_route_tool(&depth1_binding, &json!({ "brief": {} }))
            .await
            .unwrap_err();
        assert_eq!(route_err.code, orbyn_contracts::ErrorCode::NotAuthorized);
        let merge_err = core
            .crew_merge_tool(
                &depth1_binding,
                "crew_queue_merge",
                &json!({ "task": "task-1" }),
            )
            .await
            .unwrap_err();
        assert_eq!(merge_err.code, orbyn_contracts::ErrorCode::NotAuthorized);
        let delegate_err = core
            .crew_delegate_tool(
                &depth1_binding,
                &json!({ "bot": "research", "prompt": "recurse" }),
            )
            .await
            .unwrap_err();
        assert_eq!(delegate_err.code, orbyn_contracts::ErrorCode::DepthExceeded);

        // 3. depth=0 Builder delegates depth=1 Researcher via crew_delegate.
        let builder_binding = McpBinding {
            scope: RunScope {
                run_id: builder_run_id.clone(),
                thread_id: builder_child.id.clone(),
                project_id: project.id.clone(),
                engine: "alpha".into(),
                family: "alpha".into(),
                write_scope: None,
                mode: PermissionMode::FullAccess,
            },
            permission_prompt: false,
            skills: Vec::new(),
        };
        let dispatched = core
            .crew_delegate_tool(
                &builder_binding,
                &json!({ "bot": "research", "prompt": "audit callers" }),
            )
            .await
            .unwrap();
        assert_eq!(dispatched["depth"], json!(1));
        let helper_task_id = dispatched["task_id"].as_str().unwrap().to_owned();

        // Run the depth=1 helper to completion.
        core.drain_project_queues(&project.id).await;
        let mut delivered_to_builder = false;
        for _ in 0..200 {
            let builder_events = core.store.events_after(&builder_child.id, 0, 100).unwrap();
            if builder_events.iter().any(|row| {
                matches!(
                    &row.event,
                    AgUiEvent::Custom { name, value }
                        if name == "crew.bot_result"
                            && value["taskId"] == helper_task_id
                            && value["status"] == "Done"
                )
            }) {
                delivered_to_builder = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            delivered_to_builder,
            "depth=1 helper outcome must be delivered onto calling Task Lead thread"
        );

        // Chief of Staff must NOT receive the depth=1 helper's internal outcome.
        let cos_events = core.store.events_after(&cos_thread.id, 0, 100).unwrap();
        assert!(
            !cos_events.iter().any(|row| {
                matches!(
                    &row.event,
                    AgUiEvent::Custom { name, value }
                        if name == "crew.bot_result" && value["taskId"] == helper_task_id
                )
            }),
            "Chief of Staff must not be spammed with depth=1 helper outcome"
        );

        // Once Builder's depth=0 turn completes, Builder's child thread receives the consolidated
        // `<crew-bot-results>` wake turn via crew_note!
        let transition = {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.on_parent_run_ended(
                &builder_child.id,
                &builder_run_id,
                RunState::Completed,
                20,
            )
        };
        let wake_prompt = transition
            .ready
            .as_ref()
            .map(|ready| ready.prompt.clone())
            .expect("calling Task Lead must wake once its turn finishes and helper settled");
        assert!(
            wake_prompt.contains("<crew-bot-results")
                && wake_prompt.contains(&helper_task_id)
                && wake_prompt.contains("helper findings ready"),
            "{wake_prompt}"
        );
        core.enqueue_cos_wake_if_ready(&builder_child.id, transition);

        let mut woke_builder = false;
        for _ in 0..200 {
            if replies
                .lock()
                .unwrap()
                .iter()
                .any(|p| p.contains("<crew-bot-results") && p.contains(&helper_task_id))
            {
                woke_builder = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            woke_builder,
            "calling Task Lead bot never woke with helper results"
        );

        core.runs.shutdown().await;
    }
}
