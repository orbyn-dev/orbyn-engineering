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
mod goals;
pub(super) mod parallel;
mod planning;
mod verification;

pub(super) use checkout::{BuilderStart, TeamReviewCheckout};

pub(super) use verification::VerifiedReview;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, BotSessionState, CREW_MAX_DEPTH, CrewBotConfig, CrewBotRole, CrewGlobalSettings,
    CrewThreadMode, DelegateTask, DelegationOrigin, EngineStartIssueKind, EngineStatus,
    FlowSubagents, ModelSelection, PermissionMode, ProjectCrewProfile, ProjectCrewProfileState,
    RunState, Thread, ThreadBotsResponse, ThreadChannelState, ThreadUsage, UpdateThread,
};
use serde_json::{Value, json};

use super::channel_router::{ReviewVerdict, bot_matches_identifier};
use super::channel_wake::{
    BotWakeOutcome, ChannelWakeCoordinator, DEFAULT_MAX_CONSECUTIVE_WAKES, WakeTransition,
    load_wake_coordinator, save_wake_snapshot,
};
use super::guard::{redact, refuse_secret};
use super::profile::{
    ProjectCrewStore, ResolvedBotModel, ReviewerSetupError, bot_effort_wire,
    custom_models_for_engine, resolve_bot_model,
};
use super::tool::invalid;
use crate::agents::driver::{EngineDriver, diagnostics};
use crate::agents::engines::start_issue;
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

fn append_writer_guidance(
    text: &mut String,
    profile: &ProjectCrewProfile,
    worktrees_enabled: bool,
) {
    let ready = super::profile::goal_roster_readiness(profile);
    let expandable = worktrees_enabled
        && profile.work_mode == orbyn_contracts::CrewWorkMode::Parallel
        && ready.writers.iter().any(|b| parallel::eligible(b));
    let capacity = if expandable {
        profile.max_parallel_bots as usize
    } else {
        ready.writer_capacity(profile.max_parallel_bots, worktrees_enabled)
    };
    let ids = ready
        .writers
        .iter()
        .map(|bot| bot.id.as_str())
        .collect::<Vec<_>>();
    text.push_str(&format!(
        "\nImplementation bot IDs: {}. Project limit: {} bots total. Coding concurrency ceiling: {capacity}. \
         These are configured limits, not free slots. Respect active work, leases and remaining budget.\n",
        if ids.is_empty() { "none".into() } else { ids.join(", ") },
        profile.max_parallel_bots,
    ));
    if capacity == 0 {
        text.push_str("No implementation writer is configured. Do not assign coding to a read-only bot or verifier.\n");
        return;
    }
    text.push_str(
        "Map prerequisites before dispatch. Give each task a named owner, expected output, \
         explicit owned_paths and acceptance check. Before a consequential change, replay a prior \
         decision against a plausible new requirement and compare two approaches on that case. \
         Settle shared contracts first. Give shared \
         generated files, migrations and exclusive resources one owner at a time. Keep Tester and \
         Reviewer separate from implementation. Check the combined changes for conflicting \
         assumptions even when paths are disjoint. Require evidence from the integrated revision \
         before claiming success. Each bot ID has one serial queue.\n",
    );
    if expandable && capacity > 1 {
        text.push_str(
            "Choose how many Builders the task needs. For independent coding tasks in this Git project, \
             call crew_delegate once per ready task in the same turn with parallel=true, disjoint owned_paths \
             and the same enabled isolated Builder ID. Orbyn assigns temporary copies as needed up to the \
             project limit, preserving that Builder's provider, model and effort. Never invent IDs or ask \
             the user to size the team. Use one writer for small changes, shared files and coupled work. \
             Omit parallel for other roles, nested repositories and sequential follow-ups.\n",
        );
    } else if capacity > 1 {
        text.push_str(
            "Split independent changes across distinct available bot IDs with isolated worktrees \
             and disjoint owned_paths. Dispatch ready tasks in the same turn, prioritizing tasks \
             that unblock others. Keep small or coupled changes with one writer.\n",
        );
    } else {
        text.push_str(
            "Use one writer at a time. Independent research can proceed alongside coding.\n",
        );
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

fn role_sem_guidance(role: CrewBotRole) -> &'static str {
    match role {
        CrewBotRole::Researcher => {
            "Prefer built-in `sem_find` (exact/callers/refs/context) and `sem_impact` when \
             available to trace symbols and dependencies; fall back cleanly to standard \
             search/git when `available` is `false`."
        }
        CrewBotRole::Builder => {
            "Prefer built-in `sem_find`, `sem_impact`, and `sem_diff` when available to scope \
             callers, affected tests, and entity diffs before reporting; fall back cleanly to \
             standard search/git when `available` is `false`."
        }
        CrewBotRole::Reviewer => {
            "Prefer built-in `sem_certify`, `sem_diff`, `sem_impact`, and `sem_find` when \
             available to inspect changed entities, untouched callers, and affected tests; fall \
             back cleanly to standard search/git when `available` is `false`."
        }
        _ => {
            "Prefer built-in `sem_find`, `sem_diff`, `sem_impact`, and `sem_certify` when \
             available for symbol, diff, and blast-radius queries; fall back cleanly to standard \
             search/git when `available` is `false`."
        }
    }
}

fn build_worker_prompt(bot: &CrewBotConfig, task_id: &str, depth: u8, prompt: &str) -> String {
    let depth_note = if depth >= CREW_MAX_DEPTH || parallel::temporary(task_id) {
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
    let sem_note = role_sem_guidance(bot.role);
    format!(
        "You are Crew bot **{}** (`@{bot_id}`, role: {:?}) executing delegated task `{task_id}`.\n\
         {depth_note}\n\
         {sem_note}\n\
         Report concise results, touched files, and verification checks run when finished.\n\n\
         Task:\n{prompt}",
        bot.name,
        bot.role,
        bot_id = bot.id,
    )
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
                .crew_channel_runs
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
        self.crew_bot_drain
            .allow_goal_task(parent_thread_id, None)?;
        let target = {
            let reg = self
                .crew_channel_runs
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
                reg.active_by_child.get(thread_id).is_some_and(|run| {
                    run.depth < CREW_MAX_DEPTH && !parallel::temporary(&run.task_id)
                })
            };
            return if can_delegate_helper {
                vec![super::delegate_tool_spec()]
            } else {
                Vec::new()
            };
        }
        let include_legacy_route = !self.should_hide_legacy_crew_route(thread_id);
        let mut tools = super::tool_specs_for_thread(include_legacy_route);
        if !include_legacy_route && let Ok(thread) = self.store.thread(thread_id) {
            let goals = self.goal_lead_allowed(&thread);
            let parallel = self.config.crew_writer_worktrees
                && self
                    .ready_team_profile_for_thread(&thread)
                    .is_some_and(|profile| {
                        profile.work_mode == orbyn_contracts::CrewWorkMode::Parallel
                            && profile.roster.iter().any(parallel::eligible)
                    });
            for spec in &mut tools {
                match spec["name"].as_str() {
                    Some(super::DELEGATE_TOOL) => {
                        if goals {
                            super::tool::enable_goal_actions(spec);
                        }
                        if parallel {
                            spec["inputSchema"]["properties"]["parallel"] = json!({
                                "type":"boolean",
                                "description":"For independent scoped coding tasks, reuse one isolated Builder ID with parallel=true on each call. The service allocates temporary slots within project limits."
                            });
                        }
                    }
                    Some(super::START_TOOL) if goals => super::tool::enable_goal_start(spec),
                    _ => {}
                }
            }
        }
        tools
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
             - **Auto-wake (do NOT poll):** After dispatching all ready workers via `crew_delegate`, briefly tell the user what you \
             delegated and **end your turn immediately**. Do **NOT** poll or block with `orbyn_thread_wait`, \
             `sleep`, or repeated status reads — Orbyn automatically wakes you in a follow-up turn with a \
             consolidated `<crew-bot-results>` summary once every bot delegated in this turn settles. \
             An active Crew goal can wake earlier when a prerequisite unlocks more work. \
             Check current attempts before assigning new work. Leave running siblings alone.\n\
             - **Structural scoping (`sem_*`):** Before splitting work across parallel `Builder` bots \
             alongside `SingleWriteLease`, use `sem_impact` / `sem_find` when available to map entity \
             boundaries and affected tests; instruct delegated `Researcher`, `Builder`, and `Reviewer` \
             bots to prefer built-in `sem_find`, `sem_diff`, `sem_impact`, and `sem_certify` tools when \
             available, falling back cleanly to standard search/git when `available` is `false`.\n\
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
                    "- {} (`bot`: `{}`, mention: `@{}`): role={:?} — use for {}; provider={}, model={}, effort={:?}, worktree_isolated={}\n",
                    bot.name,
                    bot.id,
                    bot.id,
                    bot.role,
                    role_delegation_guidance(bot.role),
                    bot.provider,
                    model,
                    bot.effort,
                    bot.worktree_isolated
                ));
            }
        }

        append_writer_guidance(&mut text, &profile, self.config.crew_writer_worktrees);

        let channel = self.crew_channels.thread_bots(&thread.id);
        if channel.state == ThreadChannelState::Reviewing {
            let reviewer_hint = profile
                .roster
                .iter()
                .find(|b| b.enabled && b.role == CrewBotRole::Reviewer)
                .map(|b| format!("`@{}` ({})", b.id, b.name))
                .unwrap_or_else(|| "an independent Reviewer bot".to_owned());
            text.push_str(&format!(
                "\nIndependentReviewGate (state=reviewing): substantial Builder work is awaiting \
                 independent review by {reviewer_hint} before closing. Delegate review via \
                 `crew_delegate` rather than closing unreviewed.\n"
            ));
        }

        if let Some((review_id, _)) = self.crew_channels.review_scope(&thread.id)
            && self.store.crew_goal(&thread.id).is_ok_and(|goal| {
                !goal.is_some_and(|g| matches!(g.state.as_str(), "planning" | "active" | "paused"))
            })
        {
            text.push_str(&format!(
                "\nReview batch {review_id}: a completed bot turn does not prove checks passed. \
                 For authorized verification only, the lead may use a separate read-only `crew_start` \
                 test brief limited to read_repo and run_checks with the exact text input `team-review:{review_id}` \
                 and approved checks. The core selects a clean builder checkout containing all successful heads \
                 and checks from the pre-builder base. If heads diverge, arrange authorized integration in a builder \
                 checkout first or report unverified. Use separate batches for separate repositories. \
                 Give the resulting task ID and full reviewed commit to \
                 the Reviewer through `crew_delegate`. Never forward the answer key. If this proof \
                 cannot be obtained, report the work as unverified and stop.\n"
            ));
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

        self.append_goal_context(thread, &profile, &mut text);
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
        if let Err(err) = self.stop_active_goal(thread_id) {
            tracing::warn!(%err, %thread_id, "could not close archived Crew goal");
        }
        let retired = self.crew_channels.retire_thread(thread_id);
        let active_children: Vec<String> = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut children = Vec::new();
            reg.goal_reminders.remove(thread_id);
            let ChannelRunRegistry {
                active_by_child,
                goal_proofs,
                ..
            } = &mut *reg;
            active_by_child.retain(|child_id, entry| {
                if entry.parent_thread_id == thread_id {
                    goal_proofs.remove(&entry.task_id);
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

        // Region A / NoSilentModelSwap gate: never execute queued bots on a non-Ready (Stale,
        // Unconfigured, Probing, or Proposed) profile. Fail queued items cleanly with explicit
        // stale reasons so nothing launches on a broken provider or hangs silently.
        if profile.state != ProjectCrewProfileState::Ready {
            let detail = if profile.stale_reasons.is_empty() {
                format!("state is {:?}", profile.state)
            } else {
                profile.stale_reasons.join("; ")
            };
            let reason = format!(
                "NoSilentModelSwap: Project Crew profile is {:?} ({detail}); open Project Crew Setup to confirm or reconnect providers.",
                profile.state
            );
            for (thread_id, bot_id) in candidates {
                let Ok(acq_snap) = self.crew_bot_drain.try_acquire(
                    &thread_id,
                    &bot_id,
                    profile.max_parallel_bots.max(1),
                ) else {
                    continue;
                };
                self.crew_channels
                    .sync_bot_acquiring(&thread_id, &bot_id, &acq_snap);
                let task_id = self
                    .crew_bot_drain
                    .peek_active_item(&thread_id, &bot_id)
                    .map(|item| item.task_id)
                    .unwrap_or_else(|| "unknown".to_owned());
                let bot_cfg = profile.roster.iter().find(|b| b.id == bot_id);
                self.fail_acquiring(&thread_id, project_id, &bot_id, &task_id, bot_cfg, &reason);
            }
            return;
        }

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

            let resolved = parallel::queued_config(&profile, &item);
            let Some(bot_cfg) = resolved.as_ref() else {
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
            let isolated_dispatch = parallel::requires_isolation(&item.task_id);
            match self.store.project(project_id) {
                Ok(project) if project.trusted => {
                    if isolated_dispatch
                        && (!self.config.crew_writer_worktrees
                            || self.ready_team_profile_for_thread(&parent_thread).is_none()
                            || super::worktree::resolve_nested_target_repo(
                                std::path::Path::new(&project.path),
                                &item.owned_paths,
                            )
                            .is_some())
                    {
                        self.fail_acquiring(&thread_id, project_id, &bot_id, &item.task_id, Some(bot_cfg),
                            "Parallel Builders require isolated worktrees in the current Team project.");
                        continue;
                    }
                }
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
                        // Git may already have the bot branch checked out in the lead's folder.
                        if isolated_dispatch
                            && !std::fs::canonicalize(&wt.path)
                                .and_then(|worker| {
                                    std::fs::canonicalize(&parent_thread.cwd)
                                        .map(|lead| !lead.starts_with(worker))
                                })
                                .unwrap_or(false)
                        {
                            self.fail_acquiring(
                                &thread_id,
                                project_id,
                                &bot_id,
                                &item.task_id,
                                Some(bot_cfg),
                                "A parallel Builder must run outside the lead's checkout.",
                            );
                            continue;
                        }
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
                    Ok(None) if isolated_dispatch => {
                        self.fail_acquiring(
                            &thread_id,
                            project_id,
                            &bot_id,
                            &item.task_id,
                            Some(bot_cfg),
                            "Could not isolate this parallel Builder in a Git worktree.",
                        );
                        continue;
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

            // Region C: enforce per-task `turn_budget` (`TurnBudgetHit -> Stopped/Paused`).
            let prior_turns = self
                .crew_channels
                .task_turns_used(&thread_id, &item.task_id);
            if profile.turn_budget > 0 && prior_turns >= profile.turn_budget {
                let budget_msg = format!(
                    "Turn budget ({}) reached for task '{}'. Reply \"continue\" to grant another turn window and resume.",
                    profile.turn_budget, item.task_id
                );
                let _ = self.crew_channels.pause_bot_task(
                    &thread_id,
                    &bot_id,
                    &item.task_id,
                    "Stopped · turn budget".to_owned(),
                    None,
                    Some(budget_msg.clone()),
                );
                let outcome_target = self.resolve_bot_outcome_target(
                    &thread_id,
                    &item.origin,
                    caller_thread_id.as_deref(),
                );
                self.post_bot_outcome_to_parent(
                    &outcome_target,
                    &bot_id,
                    &bot_cfg.name,
                    bot_cfg.role,
                    &item.task_id,
                    None,
                    worktree_path.as_deref(),
                    "Stopped",
                    None,
                    Some(&budget_msg),
                    None,
                    item.batch_run_id.as_deref(),
                );
                self.record_cos_wake_outcome(
                    &outcome_target,
                    project_id,
                    BotWakeOutcome {
                        review_notice: None,
                        bot_id: bot_id.clone(),
                        bot_name: bot_cfg.name.clone(),
                        task_id: item.task_id.clone(),
                        status: "Stopped".to_owned(),
                        summary: None,
                        error: Some(budget_msg),
                    },
                );
                continue;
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

            let turns_used = self
                .crew_channels
                .record_task_turn_started(&thread_id, &item.task_id);

            let wanted = ModelSelection {
                model: resolved_model.clone(),
                effort: bot_effort_wire(item.effort.unwrap_or(bot_cfg.effort)).map(str::to_owned),
                options: Default::default(),
            };

            let mut worker_prompt =
                build_worker_prompt(bot_cfg, &item.task_id, item.depth, &item.prompt);
            if bot_cfg.role == CrewBotRole::Reviewer
                && self.crew_channels.thread_bots(&thread_id).state == ThreadChannelState::Reviewing
                && let Some((id, _)) = self.crew_channels.review_scope(&thread_id)
            {
                worker_prompt.push_str(&verification::instructions(&id));
            }
            let desired_mode = inherited_bot_permission_mode(
                &parent_thread,
                &driver.descriptor().capabilities.permission_modes,
            );
            let expected_cwd = worktree_path
                .as_deref()
                .or(target_checkout.as_deref())
                .unwrap_or(&parent_thread.cwd)
                .to_owned();

            if is_writer_bot_config(bot_cfg)
                && let Some(start) = Box::pin(BuilderStart::capture(&expected_cwd)).await
            {
                self.crew_channels
                    .record_builder_start(&thread_id, &item.task_id, start);
            }
            let reports_subagents =
                self.engines
                    .engine_tier_and_family(provider)
                    .is_some_and(|(tier, family)| {
                        crate::crew::flow::map::reports_subagents(tier, &family)
                    });
            let active_entry = ActiveChannelBotRun {
                parent_thread_id: thread_id.clone(),
                project_id: project_id.to_owned(),
                bot_id: bot_id.clone(),
                bot_name: bot_cfg.name.clone(),
                role: bot_cfg.role,
                worktree_isolated: bot_cfg.worktree_isolated,
                task_id: item.task_id.clone(),
                depth: item.depth,
                origin: item.origin.clone(),
                batch_run_id: item.batch_run_id.clone(),
                caller_thread_id,
                worktree: worktree_path.clone(),
                owned_paths: effective_owned_paths.clone(),
                engine: provider.to_owned(),
                reports_subagents,
                native_subagents: crate::crew::flow::helpers::NativeSubagentTracker::default(),
                waiting_approval: false,
                turn_budget: profile.turn_budget,
                turns_used,
                step_count: 0,
                turn_budget_hit: false,
            };

            let effective_skill_profile = bot_cfg
                .skill_profile
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| parent_thread.skill_profile.clone());
            let reusable_child = self.find_reusable_child_thread(
                &thread_id,
                &bot_id,
                provider,
                &expected_cwd,
                effective_skill_profile.as_deref(),
            );

            let start_result: CoreResult<String> = if let Err(error) = self
                .start_goal_attempt(
                    &parent_thread,
                    &active_entry,
                    &expected_cwd,
                    &profile,
                    (provider, &wanted),
                    &mut worker_prompt,
                )
                .await
            {
                Err(error)
            } else if let Some(child_thread) = reusable_child {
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
                            Some(if active_entry.reports_subagents {
                                FlowSubagents::Reported
                            } else {
                                FlowSubagents::NotReported
                            }),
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
                    skill_profile: bot_cfg.skill_profile.clone(),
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
                        Some(if active_entry.reports_subagents {
                            FlowSubagents::Reported
                        } else {
                            FlowSubagents::NotReported
                        }),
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
                self.crew_channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .goal_proofs
                    .remove(&item.task_id);
                let scrubbed = redact(&err.public_message());
                let mut should_rekick = false;
                let failed_snap =
                    self.crew_bot_drain
                        .fail_turn(&thread_id, &bot_id)
                        .or_else(|_| {
                            self.crew_bot_drain
                                .settle_interrupted_turn(&thread_id, &bot_id, true)
                        });
                if let Ok(snap) = failed_snap {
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
                self.crew_channels
                    .mark_task_failed(&thread_id, &item.task_id);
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
                    None,
                    active_entry.batch_run_id.as_deref(),
                );
                self.record_cos_wake_outcome(
                    &outcome_target,
                    project_id,
                    BotWakeOutcome {
                        review_notice: None,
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
        expected_skill_profile: Option<&str>,
    ) -> Option<Thread> {
        let key = (parent_thread_id.to_owned(), bot_id.to_owned());
        let cached_id = {
            let reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.persistent_child.get(&key).cloned()
        };

        let mut candidate_ids: Vec<String> = Vec::new();
        if let Some(id) = cached_id {
            candidate_ids.push(id);
        }
        // Rehydrate persistent child thread bindings from SQLite after daemon restarts so follow-up
        // delegations reuse the existing `Crew @<bot_id>` subagent thread instead of spawning duplicates.
        if let Ok(stored_ids) = self.store.find_crew_child_threads(parent_thread_id, bot_id) {
            for id in stored_ids {
                if !candidate_ids.contains(&id) {
                    candidate_ids.push(id);
                }
            }
        }

        for candidate_id in candidate_ids {
            {
                let reg = self
                    .crew_channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if reg.active_by_child.contains_key(&candidate_id) {
                    continue;
                }
            }
            let Ok(thread) = self.store.thread(&candidate_id) else {
                continue;
            };
            let archived = thread
                .lifecycle
                .as_ref()
                .and_then(|l| l.archived_at.as_ref())
                .is_some();
            if !archived
                && thread.engine == expected_engine
                && thread.cwd == expected_cwd
                && thread.skill_profile.as_deref() == expected_skill_profile
                && thread.active_run.is_none()
            {
                let mut reg = self
                    .crew_channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                reg.persistent_child.insert(key, thread.id.clone());
                return Some(thread);
            }
        }
        None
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
        let caller_run_id = self
            .crew_bot_drain
            .peek_active_item(thread_id, bot_id)
            .and_then(|item| item.batch_run_id);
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
        self.crew_channels.mark_task_failed(thread_id, task_id);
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
            None,
            caller_run_id.as_deref(),
        );
        self.record_cos_wake_outcome(
            outcome_target,
            project_id,
            BotWakeOutcome {
                review_notice: None,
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
        review_gate: Option<&ReviewGateMeta>,
        caller_run_id: Option<&str>,
    ) {
        let message_id = format!("crew-bot-{}", new_id());
        let mut payload = json!({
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
        });
        if let Some(run_id) = caller_run_id.filter(|r| !r.trim().is_empty())
            && let Some(obj) = payload.as_object_mut()
        {
            obj.insert("callerRunId".to_owned(), json!(run_id));
        }
        match review_gate {
            Some(ReviewGateMeta::Required { reviewer, .. }) => {
                payload["reviewRequired"] = json!(true);
                payload["reviewerBotId"] = json!(reviewer);
            }
            Some(ReviewGateMeta::Unverified { reviewer, note }) => {
                payload["reviewRequired"] = json!(true);
                payload["reviewWarning"] = json!(note);
                if let Some(id) = reviewer {
                    payload["reviewerBotId"] = json!(id);
                }
            }
            Some(ReviewGateMeta::Decision(note)) => payload["reviewDecision"] = json!(note),
            None => {}
        }
        let custom = AgUiEvent::Custom {
            name: "crew.bot_result".to_owned(),
            value: payload,
        };
        let mut body = match (error, summary) {
            (Some(err), _) => {
                format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}: {err}")
            }
            (None, Some(sum)) if !sum.trim().is_empty() => {
                format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}:\n\n{sum}")
            }
            (None, _) => format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}."),
        };
        if let Some(gate) = review_gate {
            if let ReviewGateMeta::Decision(note) = gate {
                body = format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}:\n\n{note}");
            } else {
                body.push_str(&format!("\n\n{}", gate.note()));
            }
        }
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
        let is_helper_event = matches!(event, AgUiEvent::ToolCallResult { .. })
            || matches!(
                event,
                AgUiEvent::Custom { name, .. }
                    if matches!(name.as_str(), "subagent.activity" | "tool.outcome")
            );
        let live_helpers = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let ChannelRunRegistry {
                active_by_child,
                goal_proofs,
                ..
            } = &mut *reg;
            if let Some(active) = active_by_child.get_mut(child_thread_id) {
                if let Some(proof) = goal_proofs.get_mut(&active.task_id) {
                    proof.observe(event);
                }
                if is_helper_event
                    && active.reports_subagents
                    && active.native_subagents.observe_event(event)
                {
                    Some((active.engine.clone(), active.native_subagents.clone()))
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((engine, tracker)) = live_helpers {
            let person = self.display_redactor().ok();
            let scrub_title = |raw: &str| {
                crate::crew::flow::helpers::scrub_display_text(person.as_deref(), raw, 160)
            };
            let scrub_engine = |raw: &str| {
                crate::crew::flow::helpers::scrub_display_text(person.as_deref(), raw, 60)
            };
            let rows = tracker.to_rows(&engine, &scrub_title, &scrub_engine);
            self.crew_channels.record_bot_helpers(
                &parent_thread_id,
                &bot_id,
                Some(FlowSubagents::Reported),
                rows,
            );
        }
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
            AgUiEvent::Custom { name, value } if name == "background.task.started" => {
                if let Some(task_id) = value.get("taskId").and_then(serde_json::Value::as_str) {
                    let call_id = value
                        .get("toolCallId")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("bg:{task_id}"));
                    let label = value
                        .get("command")
                        .and_then(serde_json::Value::as_str)
                        .or_else(|| value.get("tool").and_then(serde_json::Value::as_str))
                        .or_else(|| value.get("kind").and_then(serde_json::Value::as_str))
                        .unwrap_or("background");
                    self.crew_channels.record_bot_tool_start(
                        &parent_thread_id,
                        &bot_id,
                        &call_id,
                        label,
                    );
                }
            }
            AgUiEvent::Custom { name, value } if name == "background.task.progress" => {
                let elapsed = value
                    .get("elapsedSecs")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                let label = if elapsed >= 60 {
                    format!("Background · {}m", elapsed / 60)
                } else {
                    format!("Background · {elapsed}s")
                };
                self.crew_channels
                    .record_bot_status_progress(&parent_thread_id, &bot_id, &label);
            }
            AgUiEvent::Custom { name, value } if name == "background.task.ended" => {
                if let Some(task_id) = value.get("taskId").and_then(serde_json::Value::as_str) {
                    let call_id = value
                        .get("toolCallId")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("bg:{task_id}"));
                    self.crew_channels
                        .record_bot_tool_end(&parent_thread_id, &bot_id, &call_id);
                }
            }
            AgUiEvent::Custom { name, value } if name == "tool.heartbeat" => {
                let elapsed = value
                    .get("elapsed_secs")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                let tool = value
                    .get("tools")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|tools| tools.first())
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("tool");
                let duration = if elapsed >= 60 {
                    format!("{}m", elapsed / 60)
                } else {
                    format!("{elapsed}s")
                };
                let label = format!("Working · {tool} ({duration})");
                self.crew_channels
                    .record_bot_status_progress(&parent_thread_id, &bot_id, &label);
            }
            _ => {}
        }
    }

    /// Mirrors context usage percentage from a channel bot's child run onto its parent thread,
    /// and enforces per-task `turn_budget` (`TurnBudgetHit`) across engine steps.
    pub(crate) fn crew_channel_observe_usage(
        &self,
        child_thread_id: &str,
        usage: Option<&ThreadUsage>,
    ) {
        let is_post_compaction = usage.is_some_and(|u| {
            u.raw.get("compacted").is_some()
                || u.raw.get("used").is_some()
                || u.raw.pointer("/last/totalTokens").is_some()
        });
        let (parent_thread_id, bot_id, hit_budget) = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(entry) = reg.active_by_child.get_mut(child_thread_id) else {
                return;
            };
            let mut hit = false;
            if usage.is_some() && !is_post_compaction {
                entry.step_count = entry.step_count.saturating_add(1);
                let effective_turns = entry
                    .turns_used
                    .saturating_add(entry.step_count.saturating_sub(1));
                if entry.turn_budget > 0
                    && effective_turns > entry.turn_budget
                    && !entry.turn_budget_hit
                {
                    entry.turn_budget_hit = true;
                    hit = true;
                }
            }
            (entry.parent_thread_id.clone(), entry.bot_id.clone(), hit)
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
        if hit_budget
            && let Ok(child) = self.store.thread(child_thread_id)
            && let Some(active_run) = child.active_run
        {
            let _ = self.runs.cancel(&active_run.id);
        }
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
    /// Region B/C/D state, enforcing `IndependentReviewGate` & `TurnBudgetHit`, surfacing the
    /// outcome on the parent thread, and triggering the next drain.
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
            if !self.is_channel_bot_thread(child_thread_id) {
                self.crew_parent_run_ended(child_thread_id, run_id);
            }
            return;
        };

        let ended = self
            .store
            .run(run_id)
            .ok()
            .filter(|run| run.thread_id == child_thread_id);
        let mut run_state = ended.as_ref().map_or(RunState::Failed, |r| r.state);
        let mut run_error = ended.as_ref().and_then(|r| r.error.as_deref()).map(redact);
        let summary_text = self
            .store
            .run_assistant_reply(child_thread_id, run_id)
            .ok()
            .flatten()
            .map(|text| redact(&text))
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());

        let proof = self
            .crew_channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .goal_proofs
            .remove(&active.task_id);
        let goal_step = proof.is_some();
        if !active.turn_budget_hit
            && run_state == RunState::Completed
            && let Some(proof) = proof
            && let Err(err) = self
                .finish_goal_attempt(
                    &active,
                    child_thread_id,
                    &proof,
                    summary_text.as_deref().unwrap_or_default(),
                )
                .await
        {
            run_state = RunState::Failed;
            run_error = Some(redact(&err.public_message()));
        }

        let stopped_or_budget =
            active.turn_budget_hit || !matches!(run_state, RunState::Completed | RunState::Failed);

        if stopped_or_budget {
            let (status_label, err) = if active.turn_budget_hit {
                (
                    "Stopped · turn budget".to_owned(),
                    Some(format!(
                        "Turn budget ({}) reached. Reply \"continue\" to grant another turn window and resume.",
                        active.turn_budget
                    )),
                )
            } else {
                ("Stopped".to_owned(), run_error)
            };
            let _ = self.crew_channels.pause_bot_task(
                &active.parent_thread_id,
                &active.bot_id,
                &active.task_id,
                status_label,
                summary_text.clone(),
                err.clone(),
            );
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
                "Stopped",
                summary_text.as_deref(),
                err.as_deref(),
                None,
                active.batch_run_id.as_deref(),
            );
            self.record_cos_wake_outcome(
                &outcome_target,
                &active.project_id,
                BotWakeOutcome {
                    review_notice: None,
                    bot_id: active.bot_id.clone(),
                    bot_name: active.bot_name.clone(),
                    task_id: active.task_id.clone(),
                    status: "Stopped".to_owned(),
                    summary: summary_text,
                    error: err,
                },
            );
            self.kick_channel_drain(active.project_id);
            return;
        }

        // Freeze the reported revision before releasing this bot's execution slot.
        let is_builder = !goal_step
            && !is_read_only_bot_role(active.role)
            && (active.role == CrewBotRole::Builder || active.worktree_isolated);
        let finished = if is_builder
            && run_state == RunState::Completed
            && let Ok(child) = self.store.thread(child_thread_id)
        {
            Box::pin(BuilderStart::capture(&child.cwd)).await
        } else {
            None
        };
        let (snap, status_label, mut wake_status, summary, error, succeeded) = match run_state {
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
                (snap, label, "Done".to_owned(), summary_text, None, true)
            }
            RunState::Failed => {
                let snap = self
                    .crew_bot_drain
                    .fail_turn(&active.parent_thread_id, &active.bot_id)
                    .or_else(|_| {
                        self.crew_bot_drain.settle_interrupted_turn(
                            &active.parent_thread_id,
                            &active.bot_id,
                            true,
                        )
                    })
                    .ok();
                if let Some(err_text) = run_error.as_deref()
                    && diagnostics::is_sign_in_failure(err_text)
                    && let Ok(child) = self.store.thread(child_thread_id)
                {
                    start_issue::note_start_issue(
                        &child.engine,
                        EngineStartIssueKind::SignedOut,
                        err_text,
                    );
                }
                let err = run_error.or_else(|| Some("Bot run failed.".to_owned()));
                (
                    snap,
                    "Failed".to_owned(),
                    "Failed".to_owned(),
                    summary_text,
                    err,
                    false,
                )
            }
            _ => unreachable!("handled above"),
        };

        let reviewing = succeeded
            && !goal_step
            && active.role == CrewBotRole::Reviewer
            && self
                .crew_channels
                .thread_bots(&active.parent_thread_id)
                .state
                == ThreadChannelState::Reviewing;
        if let Some(snap) = snap.as_ref() {
            self.crew_channels.sync_bot_finished(
                &active.parent_thread_id,
                &active.bot_id,
                snap,
                if reviewing && snap.state == BotSessionState::Dormant {
                    "Checking".into()
                } else {
                    status_label
                },
                if reviewing { None } else { summary.clone() },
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

        let mut review_gate_meta = None;
        if succeeded && !goal_step {
            if is_builder {
                let _ = self.crew_channels.report_builder_task(
                    &active.parent_thread_id,
                    &active.task_id,
                    child_thread_id,
                    finished,
                );
                match self.crew_reviewer_bot_for_project(&active.project_id).await {
                    Ok(Ok(reviewer)) if reviewer.id != active.bot_id => {
                        let note = format!(
                            "IndependentReviewGate: substantial work from @{} requires independent review by @{} ({}) before closing.",
                            active.bot_id, reviewer.id, reviewer.name
                        );
                        review_gate_meta = Some(ReviewGateMeta::Required {
                            reviewer: reviewer.id,
                            note,
                        });
                    }
                    Ok(Err(err @ ReviewerSetupError::Stale { .. })) => {
                        review_gate_meta = Some(ReviewGateMeta::Unverified {
                            reviewer: None,
                            note: format!("Unverified. {err}"),
                        });
                    }
                    _ => {
                        review_gate_meta = Some(ReviewGateMeta::Unverified {
                            reviewer: None,
                            note: "No independent reviewer available. Work remains unverified."
                                .into(),
                        });
                    }
                }
                if matches!(&review_gate_meta, Some(ReviewGateMeta::Unverified { .. }))
                    && let Some((id, _)) = self.crew_channels.review_scope(&active.parent_thread_id)
                {
                    self.crew_channels
                        .settle_unverified(&active.parent_thread_id, &id);
                }
            } else if reviewing
                && let Some((id, builders)) =
                    self.crew_channels.review_scope(&active.parent_thread_id)
            {
                let verdict = tokio::time::timeout(
                    std::time::Duration::from_secs(15),
                    Box::pin(self.finish_channel_review(
                        &active,
                        &id,
                        &builders,
                        summary.as_deref(),
                    )),
                )
                .await
                .unwrap_or_else(|_| Err("The checkout verification timed out.".into()));
                match verdict {
                    Ok(note) => review_gate_meta = Some(ReviewGateMeta::Decision(note)),
                    Err(reason) => {
                        self.crew_channels
                            .settle_unverified(&active.parent_thread_id, &id);
                        // Unknown result statuses are rendered as Done by existing clients.
                        wake_status = "Failed".into();
                        review_gate_meta = Some(ReviewGateMeta::Unverified {
                            reviewer: Some(active.bot_id.clone()),
                            note: format!("IndependentReviewGate: unverified. {reason}"),
                        });
                    }
                }
            }
        } else if !succeeded {
            self.crew_channels
                .mark_task_failed(&active.parent_thread_id, &active.task_id);
            if !goal_step
                && (active.role == CrewBotRole::Builder || active.worktree_isolated)
                && !is_read_only_bot_role(active.role)
                && self
                    .crew_channels
                    .review_scope(&active.parent_thread_id)
                    .is_some()
            {
                let warning = "Unverified. A parallel builder failed. Review the surviving work separately and resolve the failed task.";
                review_gate_meta = Some(ReviewGateMeta::Unverified {
                    reviewer: None,
                    note: warning.into(),
                });
            }
        }

        let review_notice = review_gate_meta.as_ref().map(|meta| meta.note().to_owned());
        if reviewing {
            self.crew_channels.sync_review_finished(
                &active.parent_thread_id,
                &active.bot_id,
                &wake_status,
                review_notice.clone().or_else(|| summary.clone()),
            );
        }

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
            review_gate_meta.as_ref(),
            active.batch_run_id.as_deref(),
        );
        self.record_cos_wake_outcome(
            &outcome_target,
            &active.project_id,
            BotWakeOutcome {
                review_notice,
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
            // A pause holds the next wave. The durable attempt history already has
            // these results, and a person's Resume will give the lead a fresh turn.
            let mut goal_prompt = None;
            let paused = match self.store.crew_goal(parent_thread_id) {
                Ok(Some(goal)) if ready.includes_goal(&goal) => {
                    goal_prompt = Some(format!(
                        "<crew-goal-wake id=\"{}\"/>\n{}",
                        goal.id, ready.prompt
                    ));
                    goal.state != "active"
                }
                // A partial batch belongs only to the goal that unlocked it. A
                // replacement goal must never inherit an ordinary untagged wake.
                Ok(_) => ready.partial,
                Err(error) => {
                    tracing::warn!(%error, parent = %parent_thread_id, "could not confirm lead eligibility for a Crew wake");
                    true
                }
            };
            if paused {
                self.persist_crew_wake_state();
                return;
            }
            // Save consumed results before enqueue. If this process stops between
            // these writes, the pending sibling still wakes the lead with goal status.
            if ready.partial {
                self.persist_crew_wake_state();
            }
            if let Err(err) = self.runs.enqueue_crew_note(
                parent_thread_id,
                goal_prompt.as_deref().unwrap_or(&ready.prompt),
                &[],
            ) {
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
                drop(reg);
                self.pause_current_goal(parent_thread_id, "The lead could not receive the worker results. Resume after checking the thread.");
            } else if ready.partial {
                return;
            }
            self.persist_crew_wake_state();
        } else if transition.changed {
            self.persist_crew_wake_state();
        }
    }

    // A worker can finish before or after its parent turn. Recheck readiness from
    // durable goal evidence after either transition, outside the channel lock.
    fn release_ready_goal_work(&self, thread: &str, transition: &mut WakeTransition, cap: u32) {
        if transition.changed
            && transition.ready.is_none()
            && let Ok(Some(goal)) = self.store.crew_goal(thread)
        {
            transition.ready = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .wake
                .take_goal_progress(thread, &goal, cap);
        }
    }

    fn record_cos_wake_outcome(
        self: &Arc<Self>,
        parent_thread_id: &str,
        project_id: &str,
        outcome: BotWakeOutcome,
    ) {
        if outcome.status != "Done" {
            let state = if outcome.status == "Stopped" {
                "cancelled"
            } else {
                "failed"
            };
            let evidence = [outcome.error.as_deref(), outcome.summary.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n");
            self.record_goal_outcome(parent_thread_id, &outcome.task_id, state, Some(&evidence));
            self.crew_channels.notify_goal(parent_thread_id);
        }
        let cap = self.max_consecutive_wakes_for_project(project_id);
        let mut transition = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.on_bot_settled(parent_thread_id, outcome, cap)
        };
        self.release_ready_goal_work(parent_thread_id, &mut transition, cap);
        let no_wake = transition.changed && transition.ready.is_none();
        self.enqueue_cos_wake_if_ready(parent_thread_id, transition);
        if no_wake {
            self.check_idle_goal(parent_thread_id, cap);
        }
    }

    fn crew_parent_run_ended(self: &Arc<Self>, thread_id: &str, run_id: &str) {
        {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.cos_edited_files.remove(run_id);
        }
        if self.is_channel_bot_thread(thread_id) {
            return;
        }
        let Ok(thread) = self.store.thread(thread_id) else {
            return;
        };
        // Planning can finish without any tool call. The run's closing transaction
        // records this failure, so explicitly refresh the goal inspector here.
        if self.store.crew_goal(thread_id).is_ok_and(|goal| {
            goal.is_some_and(|g| matches!(g.state.as_str(), "plan_failed" | "stopped"))
        }) {
            self.crew_channels.notify_goal(thread_id);
        }
        let state = self.store.run(run_id).map_or(RunState::Failed, |r| r.state);
        let cap = self.max_consecutive_wakes_for_project(&thread.project_id);
        let mut transition = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.on_parent_run_ended(thread_id, run_id, state, cap)
        };
        if state == RunState::Completed {
            self.release_ready_goal_work(thread_id, &mut transition, cap);
        }
        let had_wake = transition.ready.is_some();
        self.enqueue_cos_wake_if_ready(thread_id, transition);
        if state != RunState::Completed {
            self.pause_current_goal(
                thread_id,
                "The lead turn stopped before the goal was complete. Review the result and resume.",
            );
        } else if !had_wake {
            self.schedule_goal_ci_recheck(thread_id, run_id);
            self.check_idle_goal(thread_id, cap);
        }
        // Region B: `CoSDirect -> Idle` once the parent Chief of Staff turn ends with no live bots.
        if !had_wake
            && self.crew_channels.active_bots(thread_id).is_empty()
            && self.crew_channels.thread_bots(thread_id).state == ThreadChannelState::CoSDirect
        {
            let _ = self.crew_channels.complete_cos_direct(thread_id);
        }
    }

    pub(super) fn stop_goal_workers(
        self: &Arc<Self>,
        thread: &orbyn_contracts::Thread,
        goal: &orbyn_contracts::CrewGoal,
    ) -> CoreResult<()> {
        let ids: std::collections::HashSet<_> =
            goal.attempts.iter().map(|a| a.task_id.as_str()).collect();
        let children = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.goal_reminders.remove(&thread.id);
            reg.goal_ci_rechecks.remove(&thread.id);
            reg.wake.discard_goal_tasks(&thread.id, &ids);
            for task in &ids {
                reg.goal_proofs.remove(*task);
                reg.task_target_repo.remove(*task);
                reg.helper_caller_by_task.remove(*task);
            }
            let mut children = Vec::new();
            reg.active_by_child.retain(|child, run| {
                if run.parent_thread_id == thread.id && ids.contains(run.task_id.as_str()) {
                    children.push(child.clone());
                    return false;
                }
                true
            });
            children
        };
        self.persist_crew_wake_state();
        for child in children {
            if let Ok(worker) = self.store.thread(&child)
                && let Some(run) = worker.active_run
            {
                let _ = self.runs.cancel(&run.id);
            }
        }
        self.crew_channels.discard_goal_routes(&thread.id, &ids);
        for snap in self.crew_bot_drain.remove_goal_tasks(&thread.id, &ids)? {
            self.crew_channels.sync_bot_finished(
                &thread.id,
                &snap.bot_id,
                &snap,
                "Stopped".into(),
                None,
                None,
            );
        }
        if let Some(run_id) = self.store.remove_goal_wakes(&thread.id, &goal.id)? {
            let _ = self.runs.cancel(&run_id);
        }
        self.kick_channel_drain(thread.project_id.clone());
        Ok(())
    }

    /// Cancels ONLY the named bot's active worker run on `thread_id` (NEVER cancelling the parent
    /// Chief of Staff run), pauses/settles its drain slot cleanly so `"continue"` can resume it,
    /// releases its `max_parallel_bots` slot, and returns the updated thread bots snapshot.
    pub(crate) fn stop_channel_bot(
        self: &Arc<Self>,
        thread_id: &str,
        bot_id: &str,
    ) -> CoreResult<ThreadBotsResponse> {
        let needle = bot_id.trim();
        let canonical_bot_id = {
            let current = self.crew_channels.thread_bots(thread_id);
            current
                .bots
                .iter()
                .find(|b| {
                    b.bot_id.eq_ignore_ascii_case(needle) || b.bot_name.eq_ignore_ascii_case(needle)
                })
                .map(|b| b.bot_id.clone())
                .or_else(|| {
                    self.crew_bot_drain
                        .thread_snapshots(thread_id)
                        .into_iter()
                        .find(|s| s.bot_id.eq_ignore_ascii_case(needle))
                        .map(|s| s.bot_id)
                })
                .unwrap_or_else(|| needle.to_owned())
        };

        let (stopped_child, stopped_active, fallback_child_id) = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let active_key = reg
                .active_by_child
                .iter()
                .find(|(_, run)| {
                    run.parent_thread_id == thread_id
                        && (run.bot_id.eq_ignore_ascii_case(&canonical_bot_id)
                            || run.bot_name.eq_ignore_ascii_case(needle))
                })
                .map(|(child_id, _)| child_id.clone());
            let removed = active_key
                .as_ref()
                .and_then(|child_id| reg.active_by_child.remove(child_id));
            if let Some(active) = &removed {
                reg.goal_proofs.remove(&active.task_id);
            }
            let persistent = reg
                .persistent_child
                .get(&(thread_id.to_owned(), canonical_bot_id.clone()))
                .cloned();
            (active_key, removed, persistent)
        };

        // Cancel ONLY this bot's worker run — never the parent thread's run.
        let child_to_cancel = stopped_child.as_deref().or(fallback_child_id.as_deref());
        if let Some(child_id) = child_to_cancel
            && let Ok(child) = self.store.thread(child_id)
            && let Some(active_run) = child.active_run
        {
            let _ = self.runs.cancel(&active_run.id);
        }

        let handoff = child_to_cancel
            .and_then(|cid| self.store.recovery_handoff(cid).ok())
            .map(|text| redact(&text))
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());

        let task_id = stopped_active
            .as_ref()
            .map(|a| a.task_id.clone())
            .or_else(|| {
                self.crew_bot_drain
                    .snapshot(thread_id, &canonical_bot_id)
                    .and_then(|s| s.active_task_id)
            })
            .unwrap_or_default();

        if !task_id.is_empty()
            && self
                .store
                .crew_goal(thread_id)?
                .is_some_and(|g| g.attempts.iter().any(|a| a.task_id == task_id))
        {
            self.record_goal_outcome(
                thread_id,
                &task_id,
                "cancelled",
                Some("Worker stopped by the person."),
            );
            self.pause_current_goal(
                thread_id,
                "A worker was stopped. Review its changes before resuming.",
            );
        }
        let _ = self.crew_channels.pause_bot_task(
            thread_id,
            &canonical_bot_id,
            &task_id,
            "Stopped".to_owned(),
            handoff.clone(),
            None,
        );

        if let Some(active) = stopped_active {
            let outcome_target = self.resolve_bot_outcome_target(
                thread_id,
                &active.origin,
                active.caller_thread_id.as_deref(),
            );
            self.post_bot_outcome_to_parent(
                &outcome_target,
                &active.bot_id,
                &active.bot_name,
                active.role,
                &active.task_id,
                stopped_child.as_deref(),
                active.worktree.as_deref(),
                "Stopped",
                handoff.as_deref(),
                None,
                None,
                active.batch_run_id.as_deref(),
            );
            self.record_cos_wake_outcome(
                &outcome_target,
                &active.project_id,
                BotWakeOutcome {
                    review_notice: None,
                    bot_id: active.bot_id.clone(),
                    bot_name: active.bot_name.clone(),
                    task_id: active.task_id.clone(),
                    status: "Stopped".to_owned(),
                    summary: handoff,
                    error: None,
                },
            );
            self.kick_channel_drain(active.project_id);
        } else if let Some(snap) = self.crew_bot_drain.snapshot(thread_id, &canonical_bot_id) {
            self.kick_channel_drain(snap.project_id);
        }

        Ok(self.crew_channels.thread_bots(thread_id))
    }

    /// Cancels all active delegated bot runs on `thread_id`, clears queued tasks and pending
    /// Chief-of-Staff wake batches, resets `ThreadChannelService::stop_all`, and returns the
    /// updated thread bots snapshot (never cancelling the parent Chief of Staff run).
    pub(crate) fn stop_all_channel_bots(
        self: &Arc<Self>,
        thread_id: &str,
    ) -> CoreResult<ThreadBotsResponse> {
        self.stop_active_goal(thread_id)?;
        let (stopped_runs, persistent_children) = {
            let mut reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.goal_reminders.remove(thread_id);
            reg.wake.clear_thread(thread_id);
            let active_keys: Vec<String> = reg
                .active_by_child
                .iter()
                .filter(|(_, run)| run.parent_thread_id == thread_id)
                .map(|(child_id, _)| child_id.clone())
                .collect();
            let mut removed = Vec::with_capacity(active_keys.len());
            for child_id in active_keys {
                if let Some(entry) = reg.active_by_child.remove(&child_id) {
                    reg.goal_proofs.remove(&entry.task_id);
                    removed.push((child_id, entry));
                }
            }
            let persistent: Vec<String> = reg
                .persistent_child
                .iter()
                .filter(|((parent, _), _)| parent == thread_id)
                .map(|(_, child_id)| child_id.clone())
                .collect();
            (removed, persistent)
        };

        let mut affected_projects: BTreeSet<String> = self
            .crew_bot_drain
            .thread_snapshots(thread_id)
            .into_iter()
            .map(|s| s.project_id)
            .collect();

        let mut cancelled_children: BTreeSet<String> = BTreeSet::new();
        for (child_id, active) in &stopped_runs {
            affected_projects.insert(active.project_id.clone());
            cancelled_children.insert(child_id.clone());
            if let Ok(child) = self.store.thread(child_id)
                && let Some(active_run) = child.active_run
            {
                let _ = self.runs.cancel(&active_run.id);
            }
        }
        for child_id in persistent_children {
            if cancelled_children.insert(child_id.clone())
                && let Ok(child) = self.store.thread(&child_id)
                && let Some(active_run) = child.active_run
            {
                let _ = self.runs.cancel(&active_run.id);
            }
        }

        self.crew_channels.stop_all(thread_id);

        for (child_id, active) in stopped_runs {
            let handoff = self
                .store
                .recovery_handoff(&child_id)
                .ok()
                .map(|text| redact(&text))
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty());
            let outcome_target = self.resolve_bot_outcome_target(
                thread_id,
                &active.origin,
                active.caller_thread_id.as_deref(),
            );
            self.post_bot_outcome_to_parent(
                &outcome_target,
                &active.bot_id,
                &active.bot_name,
                active.role,
                &active.task_id,
                Some(&child_id),
                active.worktree.as_deref(),
                "Stopped",
                handoff.as_deref(),
                None,
                None,
                active.batch_run_id.as_deref(),
            );
        }

        for project_id in affected_projects {
            self.kick_channel_drain(project_id);
        }

        Ok(self.crew_channels.thread_bots(thread_id))
    }

    /// Kicks channel drains on daemon startup for every project that has persisted FIFO bot tasks.
    pub fn resume_persisted_crew_queues(self: &Arc<Self>) {
        if !self.crew_enabled() {
            return;
        }
        if let Err(error) = self.store.recover_crew_goals() {
            tracing::error!(%error, "could not reconcile Crew goal attempts before draining");
            return;
        }
        let projects = self.crew_bot_drain.queued_projects();
        if projects.is_empty() {
            return;
        }
        self.runs.ensure_crew_bound(self);
        for project_id in projects {
            self.kick_channel_drain(project_id);
        }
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
            reg.goal_reminders.remove(thread_id);
            reg.goal_ci_rechecks.remove(thread_id);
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
        if args.get("action").is_some() {
            return self.handle_goal_action(binding, args).await;
        }

        let Some(fields) = args.as_object() else {
            return Err(invalid("arguments: an object"));
        };
        if let Some(extra) = fields.keys().find(|k| {
            ![
                "bot",
                "prompt",
                "owned_paths",
                "parallel",
                "target_repo",
                "goal_id",
                "step_id",
                "reason",
            ]
            .contains(&k.as_str())
        }) {
            return Err(invalid(format!(
                "{extra}: not an argument of crew_delegate"
            )));
        }
        let parallel = match fields.get("parallel") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err(invalid("parallel: must be a boolean")),
        };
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
                if active.depth >= CREW_MAX_DEPTH || parallel::temporary(&active.task_id) {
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
            .find(|b| b.enabled && !is_chief_bot(b) && bot_matches_identifier(b, bot_arg))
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

        if parallel {
            if next_depth != 0
                || self.ready_team_profile_for_thread(&thread).is_none()
                || thread
                    .lifecycle
                    .as_ref()
                    .is_some_and(|l| l.relation.as_deref() == Some("subagent"))
                || thread
                    .active_run
                    .as_ref()
                    .is_none_or(|r| r.id != binding.scope.run_id)
                || profile.work_mode != orbyn_contracts::CrewWorkMode::Parallel
            {
                return Err(invalid(
                    "Only the active Team lead can request parallel Builders in Parallel work mode.",
                ));
            }
            if !parallel::eligible(bot_cfg)
                || !self.config.crew_writer_worktrees
                || target_repo.is_some()
                || super::worktree::resolve_nested_target_repo(
                    std::path::Path::new(&project.path),
                    &owned_paths,
                )
                .is_some()
                || super::bot_drain::BotDrainScheduler::is_unscoped_write_lease(&owned_paths)
            {
                return Err(invalid(
                    "Use parallel=true only for an isolated Builder with specific owned_paths in the current Git project.",
                ));
            }
        }
        // No await between slot selection and insertion. Concurrent tool calls must
        // see each other's queued identities before they claim a goal step.
        let dispatch_guard = self
            .crew_bot_drain
            .dispatch_guard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let allocated = if parallel {
            parallel::allocate(
                &self.crew_bot_drain,
                &profile,
                &thread.id,
                bot_cfg,
                &owned_paths,
            )
        } else {
            None
        };
        let task_id = if parallel {
            parallel::task_id(allocated.is_some())
        } else {
            format!("task-{}", new_id())
        };
        let bot_cfg = allocated.as_ref().unwrap_or(bot_cfg);
        let goal_step = self.claim_goal_dispatch(binding, args, &thread, bot_cfg, &task_id)?;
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
        let caller = caller_child_thread_id.as_ref().and_then(|_| {
            super::channel_router::DirectCaller::authenticated(
                self,
                binding,
                &target_parent_thread_id,
                &profile,
                bot_arg,
            )
        });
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
            goal_step,
            caller,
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
                if goal_step {
                    self.record_goal_outcome(
                        &target_parent_thread_id,
                        &task_id,
                        "failed",
                        Some(&err.public_message()),
                    );
                    self.crew_channels.notify_goal(&target_parent_thread_id);
                }
                return Err(invalid(err.public_message()));
            }
        };
        drop(dispatch_guard);
        self.kick_channel_drain(thread.project_id.clone());

        let next_step = if goal_step {
            "Dispatch any other independent ready steps now. End this turn once the batch is queued. Wait for the consolidated result without polling."
        } else if auto_wake {
            "Dispatch any other independent ready tasks now. Orbyn will automatically wake you in a follow-up turn with <crew-bot-results> once all bots delegated in this turn settle. Briefly tell the user what you delegated and end this turn; do NOT poll with orbyn_thread_wait."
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
    mod goals;
    mod handoff;
    mod parallel;

    use std::sync::Arc;
    use std::time::Duration;

    use async_trait::async_trait;
    use orbyn_contracts::{
        AgUiEvent, AuthState, BotEffort, BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole,
        CrewThreadMode, CrewWorkMode, EngineCapabilities, EngineTier, ModelInfo, ModelOption,
        ModelOptionValue, PermissionMode, ProjectCrewProfile, ProjectCrewProfileState,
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

    use super::build_worker_prompt;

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
                    permission_modes: PermissionMode::ALL.to_vec(),
                    ..Default::default()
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

    pub(super) fn stub_core(dir: &TempDir, models: Vec<ModelInfo>) -> Arc<Core> {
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

    pub(super) fn test_bot(effort: BotEffort) -> CrewBotConfig {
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
            skill_profile: None,
        }
    }

    pub(super) fn test_profile(project_id: &str, bot: CrewBotConfig) -> ProjectCrewProfile {
        ProjectCrewProfile {
            project_id: project_id.to_owned(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: Some(CrewThreadMode::Team),
            work_mode: CrewWorkMode::Isolated,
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
            skill_profile: None,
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
            skill_profile: None,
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
            skill_profile: None,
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
        assert!(
            ctx.contains("sem_impact")
                && ctx.contains("sem_find")
                && ctx.contains("sem_diff")
                && ctx.contains("sem_certify")
                && ctx.contains("SingleWriteLease"),
            "{ctx}"
        );
        assert!(ctx.contains("Implementation bot IDs: build."), "{ctx}");
        assert!(ctx.contains("Use one writer at a time"), "{ctx}");
        assert!(!ctx.contains("Hidden Bot"), "{ctx}");
        let request = "Change the default theme";
        assert_eq!(core.crew_turn_context(&thread, request, &[]).unwrap(), ctx);
        core.store.trust_project(&project.id, "test").unwrap();
        let planning = core.crew_turn_context(&thread, request, &[]).unwrap();
        assert!(planning.contains("Synthetic Theme model only"));
        let wake = "<crew-bot-results>Change the default theme</crew-bot-results>";
        assert_eq!(core.crew_turn_context(&thread, wake, &[]).unwrap(), ctx);
        core.runs.shutdown().await;
    }

    #[test]
    fn goal_roster_separates_workers_from_verifiers_and_ignores_disabled_bots_and_chief() {
        let bot = |id: &str, role: CrewBotRole| CrewBotConfig {
            id: id.into(),
            role,
            provider: "codex".into(),
            worktree_isolated: true,
            ..test_bot(BotEffort::Default)
        };
        let mut profile = test_profile("project", bot("CHIEF", CrewBotRole::Builder));
        profile.roster.extend([
            bot("research", CrewBotRole::Researcher),
            bot("qa", CrewBotRole::Tester),
            CrewBotConfig {
                enabled: false,
                ..bot("hidden", CrewBotRole::Reviewer)
            },
            CrewBotConfig {
                provider: "alpha".into(),
                ..bot("review", CrewBotRole::Reviewer)
            },
        ]);
        let ready = crate::crew::profile::goal_roster_readiness(&profile);
        assert_eq!(ready.workers, 1);
        assert_eq!(ready.writer_capacity(4, true), 0);
        assert!(ready.has_codex_tester);
        assert!(!ready.has_codex_reviewer);
        let mut text = String::new();
        super::append_writer_guidance(&mut text, &profile, true);
        assert!(text.contains("No implementation writer is configured"));
        profile.roster[2].enabled = false;
        profile.roster[3].enabled = true;
        let ready = crate::crew::profile::goal_roster_readiness(&profile);
        assert!(!ready.has_codex_tester);
        assert!(ready.has_codex_reviewer);
    }

    #[test]
    fn parallel_guidance_requires_distinct_isolated_writers_and_project_capacity() {
        let mut first = test_bot(BotEffort::Default);
        first.worktree_isolated = true;
        let mut profile = test_profile("project", first.clone());
        profile.roster.push(CrewBotConfig {
            id: "ui".into(),
            role: CrewBotRole::Designer,
            ..first
        });
        let guidance = |profile: &ProjectCrewProfile, worktrees| {
            let mut text = String::new();
            super::append_writer_guidance(&mut text, profile, worktrees);
            text
        };
        let text = guidance(&profile, true);
        assert!(text.contains("Implementation bot IDs: builder, ui."));
        assert!(text.contains("Coding concurrency ceiling: 2."));
        assert!(text.contains("disjoint owned_paths"));
        assert!(text.contains("one serial queue"));
        assert!(guidance(&profile, false).contains("Use one writer at a time"));
        profile.max_parallel_bots = 1;
        assert!(guidance(&profile, true).contains("Use one writer at a time"));
        profile.max_parallel_bots = 4;
        profile.roster[1].worktree_isolated = false;
        let text = guidance(&profile, true);
        assert!(text.contains("Implementation bot IDs: builder."));
        assert!(text.contains("Use one writer at a time"));
    }

    #[test]
    fn build_worker_prompt_includes_role_aware_sem_guidance() {
        let make_bot = |id: &str, name: &str, role: CrewBotRole| CrewBotConfig {
            id: id.into(),
            name: name.into(),
            role,
            face_shape: BotFaceShape::Circle,
            face_color: "#06B6D4".into(),
            provider: "alpha".into(),
            model: "default".into(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        };

        let researcher = build_worker_prompt(
            &make_bot("research", "Researcher", CrewBotRole::Researcher),
            "t-1",
            0,
            "Audit auth",
        );
        assert!(
            researcher.contains("sem_find") && researcher.contains("sem_impact"),
            "{researcher}"
        );
        assert!(researcher.contains("available"), "{researcher}");

        let builder = build_worker_prompt(
            &make_bot("build", "Builder", CrewBotRole::Builder),
            "t-2",
            0,
            "Fix parser",
        );
        assert!(
            builder.contains("sem_find")
                && builder.contains("sem_impact")
                && builder.contains("sem_diff"),
            "{builder}"
        );

        let reviewer = build_worker_prompt(
            &make_bot("review", "Reviewer", CrewBotRole::Reviewer),
            "t-3",
            0,
            "Review diff",
        );
        assert!(
            reviewer.contains("sem_certify")
                && reviewer.contains("sem_diff")
                && reviewer.contains("sem_impact")
                && reviewer.contains("sem_find"),
            "{reviewer}"
        );

        let custom = build_worker_prompt(
            &make_bot("custom", "Custom", CrewBotRole::Custom),
            "t-4",
            1,
            "Helper task",
        );
        assert!(
            custom.contains("sem_find") && custom.contains("sem_certify"),
            "{custom}"
        );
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
                        permission_modes: PermissionMode::ALL.to_vec(),
                        ..Default::default()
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
                        permission_modes: PermissionMode::ALL.to_vec(),
                        ..Default::default()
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
                if !is_wake_turn {
                    assert!(!spec.context.contains("<chief_of_staff_coordinator>"));
                    assert!(spec.context.contains("Check changed contracts and callers"));
                    assert_eq!(
                        spec.context.contains("Synthetic Theme model only"),
                        turn_no == 1
                    );
                    assert!(!spec.user_prompt.contains("Synthetic Theme model only"));
                }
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
                "Review task 1. Change the default theme",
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
                assert_eq!(second["reviewRequired"], true);
                assert_eq!(
                    second["reviewWarning"],
                    "No independent reviewer available. Work remains unverified."
                );
                assert!(second.get("reviewerBotId").is_none());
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
        assert!(
            t2_wake.contains("Review: No independent reviewer available. Work remains unverified."),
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
                        permission_modes: PermissionMode::ALL.to_vec(),
                        ..Default::default()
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
                            review_notice: None,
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
                    review_notice: None,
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
                    worktree_isolated: false,
                    task_id: "task-a".into(),
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-p".into()),
                    caller_thread_id: None,
                    worktree: None,
                    owned_paths: Vec::new(),
                    engine: "claude".into(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 20,
                    turns_used: 0,
                    step_count: 0,
                    turn_budget_hit: false,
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
                        review_notice: None,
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
                    review_notice: None,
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
                    review_notice: None,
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
                        review_notice: None,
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
                        permission_modes: PermissionMode::ALL.to_vec(),
                        ..Default::default()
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
            skill_profile: None,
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
            /// Signalled the moment a run reaches the driver, so a test waits for that
            /// event instead of checking on a fixed budget.
            start_signal: Arc<tokio::sync::Notify>,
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
                        permission_modes: PermissionMode::ALL.to_vec(),
                        ..Default::default()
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
                self.start_signal.notify_one();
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
        let start_signal = Arc::new(tokio::sync::Notify::new());
        core.engines.register(Arc::new(BlockingDriver {
            started: started.clone(),
            start_signal: start_signal.clone(),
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
            skill_profile: None,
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
            None,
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
            None,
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
                    worktree_isolated: false,
                    task_id: task_b,
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-parent".into()),
                    caller_thread_id: None,
                    worktree: Some(wt_unshared.to_string_lossy().into_owned()),
                    owned_paths: Vec::new(),
                    engine: "claude".into(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 20,
                    turns_used: 0,
                    step_count: 0,
                    turn_budget_hit: false,
                },
            );
        }

        // Start a real active run on `child` and wait for BlockingDriver to launch that exact
        // run. The driver signals the moment it starts, so a slow spawn costs time but cannot
        // fail the test early; the deadline only catches a run the driver never starts at all.
        let run = core.runs.admit(&child.id, "do build", "crew").unwrap();
        let deadline = Duration::from_secs(20);
        let waiting_since = std::time::Instant::now();
        let began = tokio::time::timeout(deadline, async {
            loop {
                let launched = started.lock().unwrap().contains(&run.id);
                if launched {
                    break;
                }
                start_signal.notified().await;
            }
        })
        .await;
        assert!(
            began.is_ok(),
            "BlockingDriver did not start run {} within {deadline:?} (waited {:?}); it started {:?}",
            run.id,
            waiting_since.elapsed(),
            started.lock().unwrap()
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
            None,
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
                        permission_modes: PermissionMode::ALL.to_vec(),
                        ..Default::default()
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
                        permission_modes: PermissionMode::ALL.to_vec(),
                        ..Default::default()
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
            skill_profile: None,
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
                    worktree_isolated: false,
                    task_id: "task-builder-0".to_owned(),
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-cos-0".to_owned()),
                    caller_thread_id: None,
                    worktree: None,
                    owned_paths: Vec::new(),
                    engine: "claude".to_owned(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 20,
                    turns_used: 0,
                    step_count: 0,
                    turn_budget_hit: false,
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
                    worktree_isolated: false,
                    task_id: "task-helper-fake".to_owned(),
                    depth: 1,
                    origin: DelegationOrigin::Bot {
                        bot_id: "builder".to_owned(),
                    },
                    batch_run_id: Some(builder_run_id.clone()),
                    caller_thread_id: Some(builder_child.id.clone()),
                    worktree: None,
                    owned_paths: Vec::new(),
                    engine: "claude".to_owned(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 20,
                    turns_used: 0,
                    step_count: 0,
                    turn_budget_hit: false,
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

    #[tokio::test]
    async fn rehydrates_persistent_child_thread_from_sqlite_across_restart() {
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
        let parent = core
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
        let persisted_child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @builder".into(),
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

        // Simulate restart: in-memory persistent_child map is empty, yet SQLite has `Crew @builder`.
        assert!(core.is_channel_bot_thread(&persisted_child.id));
        let reused = core
            .find_reusable_child_thread(&parent.id, "builder", "alpha", "/project", None)
            .expect("must rehydrate persistent child thread from SQLite");
        assert_eq!(reused.id, persisted_child.id);
        // Changing skill_profile must not reuse a child thread bound to a different profile.
        assert!(
            core.find_reusable_child_thread(
                &parent.id,
                "builder",
                "alpha",
                "/project",
                Some("specialist"),
            )
            .is_none()
        );

        // Now cached in memory too.
        let cached = {
            let reg = core.crew_channel_runs.lock().unwrap();
            reg.persistent_child
                .get(&(parent.id.clone(), "builder".to_owned()))
                .cloned()
        };
        assert_eq!(cached.as_deref(), Some(persisted_child.id.as_str()));
        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn drain_project_queues_refuses_stale_profile_without_running_healthy_bot() {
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

        // Save a Ready profile directly in store with healthy Builder ("alpha") + missing Reviewer ("removed-cli").
        let builder = test_bot(BotEffort::Medium);
        let reviewer = CrewBotConfig {
            id: "reviewer".into(),
            name: "Reviewer".into(),
            role: CrewBotRole::Reviewer,
            face_shape: BotFaceShape::Hex,
            face_color: "#22C55E".into(),
            provider: "removed-cli".into(),
            model: "default".into(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        };
        let mut stale_ready = test_profile(&project.id, builder.clone());
        stale_ready.roster.push(reviewer);
        core.store
            .save_project_crew_profile(&stale_ready, "test")
            .unwrap();

        core.crew_channels
            .dispatch_bot_delegation(&parent.id, &stale_ready, &builder, "edit", Vec::new(), 0)
            .unwrap();
        core.drain_project_queues(&project.id).await;

        let after_profile = core.crew_project_profile(&project.id).await.unwrap();
        assert_eq!(after_profile.state, ProjectCrewProfileState::Stale);
        let bots = core.crew_thread_bots(&parent.id).unwrap();
        assert_eq!(bots.bots[0].state, BotSessionState::Dormant);
        assert_eq!(bots.bots[0].status_label, "Failed");
        assert!(bots.bots[0].worker_thread_id.is_none());
        assert!(
            bots.bots[0]
                .last_error
                .as_deref()
                .is_some_and(|e| e.contains("NoSilentModelSwap") && e.contains("removed-cli")),
            "{:?}",
            bots.bots[0]
        );
        // No worker child thread was created on the Stale profile.
        assert_eq!(
            core.store
                .list_threads(Some(&project.id), false)
                .unwrap()
                .len(),
            1
        );
        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn region_b_builder_review_gate_cos_direct_idle_turn_budget_and_auto_setup_work() {
        use super::ActiveChannelBotRun;
        use crate::store::Admission;
        use orbyn_contracts::{
            CrewGlobalSettings, DelegationOrigin, RunState, ThreadChannelState, ThreadPostRequest,
            ThreadRouteTarget,
        };

        let dir = TempDir::new();
        let core = stub_core(&dir, Vec::new());
        let project_dir = dir.path().join("proj");
        std::fs::create_dir_all(&project_dir).unwrap();
        std::fs::write(project_dir.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
        let project_path = project_dir.to_string_lossy().into_owned();
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "proj",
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
                cwd: project_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        // 1. auto_setup_new_projects = false keeps Unconfigured while gating in SetupGate.
        let mut settings = CrewGlobalSettings {
            auto_setup_new_projects: false,
            ..CrewGlobalSettings::default()
        };
        core.crew_save_global_settings(&settings).unwrap();
        let req_gate = ThreadPostRequest {
            project_id: project.id.clone(),
            text: "Build auth".into(),
            mode: Some(CrewThreadMode::Team),
            reply_to_task_id: None,
            run_solo_once: false,
            estimated_files: None,
            requires_new_test: false,
            target_bot_id: None,
        };
        let dec = core
            .crew_post_thread_channel(&parent.id, &req_gate)
            .await
            .unwrap();
        assert_eq!(dec.state, ThreadChannelState::SetupGate);
        assert_eq!(
            core.crew_project_profile(&project.id).await.unwrap().state,
            ProjectCrewProfileState::Unconfigured
        );

        // 2. auto_setup_new_projects = true auto-probes Unconfigured -> Proposed while still gating SetupGate.
        settings.auto_setup_new_projects = true;
        core.crew_save_global_settings(&settings).unwrap();
        let dec2 = core
            .crew_post_thread_channel(&parent.id, &req_gate)
            .await
            .unwrap();
        assert_eq!(dec2.state, ThreadChannelState::SetupGate);
        assert_eq!(
            core.crew_project_profile(&project.id).await.unwrap().state,
            ProjectCrewProfileState::Proposed
        );

        // 3. Saving Ready transitions SetupGate -> Routing on waiting thread!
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
            skill_profile: None,
        };
        let mut profile = test_profile(&project.id, builder.clone());
        profile.roster.push(reviewer.clone());
        profile.turn_budget = 1;
        let profile = core
            .crew_save_project_profile(&project.id, profile)
            .await
            .unwrap();
        assert_eq!(
            core.crew_thread_bots(&parent.id).unwrap().state,
            ThreadChannelState::Routing
        );

        // 4. CoSDirect -> Idle when parent run ends with no live bots.
        let cos_dec = core
            .crew_post_thread_channel(&parent.id, &req_gate)
            .await
            .unwrap();
        assert_eq!(cos_dec.state, ThreadChannelState::CoSDirect);
        let cos_run = core
            .store
            .admit_run(Admission {
                thread_id: &parent.id,
                prompt: "Build auth",
                actor: "test",
            })
            .unwrap();
        core.store
            .finish_run(&cos_run.id, RunState::Completed, None)
            .unwrap();
        core.crew_parent_run_ended(&parent.id, &cos_run.id);
        assert_eq!(
            core.crew_thread_bots(&parent.id).unwrap().state,
            ThreadChannelState::Idle
        );

        // 5. Builder completes -> Reviewing. A completed reviewer with no
        //    answer releases the session but cannot approve or certify this batch.
        let builder_child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @builder".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(parent.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
        let reviewer_child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @reviewer".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(parent.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();

        let (b_task, _, _) = core
            .crew_channels
            .dispatch_bot_delegation(
                &parent.id,
                &profile,
                &builder,
                "build feature",
                vec!["src/a.rs".into()],
                0,
            )
            .unwrap();
        core.crew_bot_drain
            .try_acquire(&parent.id, "builder", 4)
            .unwrap();
        let b_exec = core
            .crew_bot_drain
            .grant_execution(&parent.id, "builder")
            .unwrap();
        core.crew_channels.sync_bot_executing(
            &parent.id,
            "builder",
            &b_exec,
            &builder_child.id,
            None,
            vec!["src/a.rs".into()],
            None,
        );
        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.active_by_child.insert(
                builder_child.id.clone(),
                ActiveChannelBotRun {
                    parent_thread_id: parent.id.clone(),
                    project_id: project.id.clone(),
                    bot_id: "builder".into(),
                    bot_name: "Builder".into(),
                    role: CrewBotRole::Builder,
                    worktree_isolated: false,
                    task_id: b_task.clone(),
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: None,
                    caller_thread_id: None,
                    worktree: None,
                    owned_paths: vec!["src/a.rs".into()],
                    engine: "claude".into(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 1,
                    turns_used: 1,
                    step_count: 0,
                    turn_budget_hit: false,
                },
            );
        }
        let b_run = core
            .store
            .admit_run(Admission {
                thread_id: &builder_child.id,
                prompt: "build",
                actor: "test",
            })
            .unwrap();
        core.store
            .finish_run(&b_run.id, RunState::Completed, None)
            .unwrap();
        core.crew_channel_run_ended(&builder_child.id, &b_run.id)
            .await;
        let after_builder = core.crew_thread_bots(&parent.id).unwrap();
        assert_eq!(after_builder.state, ThreadChannelState::Reviewing);
        assert!(
            after_builder
                .bots
                .iter()
                .find(|b| b.bot_id == "builder")
                .unwrap()
                .owned_paths
                .is_empty(),
            "settled builder must clear owned_paths"
        );

        // Empty reviewer reply -> unverified, with a retryable review scope.
        let (r_task, _, _) = core
            .crew_channels
            .dispatch_bot_delegation(&parent.id, &profile, &reviewer, "review diff", vec![], 0)
            .unwrap();
        assert_eq!(
            core.crew_thread_bots(&parent.id).unwrap().state,
            ThreadChannelState::Reviewing,
            "dispatching Reviewer while Reviewing must preserve Reviewing state"
        );
        core.crew_bot_drain
            .try_acquire(&parent.id, "reviewer", 4)
            .unwrap();
        let r_exec = core
            .crew_bot_drain
            .grant_execution(&parent.id, "reviewer")
            .unwrap();
        core.crew_channels.sync_bot_executing(
            &parent.id,
            "reviewer",
            &r_exec,
            &reviewer_child.id,
            None,
            vec![],
            None,
        );
        {
            let mut reg = core.crew_channel_runs.lock().unwrap();
            reg.active_by_child.insert(
                reviewer_child.id.clone(),
                ActiveChannelBotRun {
                    parent_thread_id: parent.id.clone(),
                    project_id: project.id.clone(),
                    bot_id: "reviewer".into(),
                    bot_name: "Reviewer".into(),
                    role: CrewBotRole::Reviewer,
                    worktree_isolated: false,
                    task_id: r_task,
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: None,
                    caller_thread_id: None,
                    worktree: None,
                    owned_paths: vec![],
                    engine: "claude".into(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 1,
                    turns_used: 1,
                    step_count: 0,
                    turn_budget_hit: false,
                },
            );
        }
        let r_run = core
            .store
            .admit_run(Admission {
                thread_id: &reviewer_child.id,
                prompt: "review",
                actor: "test",
            })
            .unwrap();
        core.store
            .finish_run(&r_run.id, RunState::Completed, None)
            .unwrap();
        core.crew_channel_run_ended(&reviewer_child.id, &r_run.id)
            .await;
        assert_eq!(
            core.crew_thread_bots(&parent.id).unwrap().state,
            ThreadChannelState::Idle
        );

        assert!(
            core.crew_channels
                .close_substantial_work(&parent.id)
                .is_err()
        );
        let reviewed = core.crew_thread_bots(&parent.id).unwrap();
        let review = reviewed
            .bots
            .iter()
            .find(|b| b.bot_id == "reviewer")
            .unwrap();
        assert_eq!(review.status_label, "Failed");
        assert!(
            review
                .last_summary
                .as_deref()
                .unwrap()
                .contains("unverified")
        );

        // 6. TurnBudgetHit pauses task and `"continue"` deterministically re-enqueues it.
        let (tb_task, _, _) = core
            .crew_channels
            .dispatch_bot_delegation(&parent.id, &profile, &builder, "budget task", vec![], 0)
            .unwrap();
        // Spend the 1-turn budget ahead of drain.
        core.crew_channels
            .record_task_turn_started(&parent.id, &tb_task);
        core.drain_project_queues(&project.id).await;
        let paused_bot = core
            .crew_thread_bots(&parent.id)
            .unwrap()
            .bots
            .into_iter()
            .find(|b| b.bot_id == "builder")
            .unwrap();
        assert_eq!(paused_bot.state, BotSessionState::Paused);
        assert_eq!(paused_bot.status_label, "Stopped · turn budget");

        // User sends "continue" -> deterministically resumes and resets budget window!
        let cont_req = ThreadPostRequest {
            project_id: project.id.clone(),
            text: "continue".into(),
            mode: Some(CrewThreadMode::Team),
            reply_to_task_id: None,
            run_solo_once: false,
            estimated_files: None,
            requires_new_test: false,
            target_bot_id: None,
        };
        let cont_dec = core
            .crew_channels
            .post(
                &parent.id,
                &cont_req,
                &profile,
                &CrewGlobalSettings::default(),
            )
            .unwrap();
        assert_eq!(cont_dec.llm_routing_calls, 0);
        assert_eq!(
            cont_dec.target,
            ThreadRouteTarget::Continue {
                task_id: tb_task.clone(),
                bot_id: "builder".into(),
            }
        );
        assert_eq!(
            core.crew_bot_drain
                .snapshot(&parent.id, "builder")
                .unwrap()
                .state,
            BotSessionState::Queued
        );
        assert_eq!(core.crew_channels.task_turns_used(&parent.id, &tb_task), 0);

        core.runs.shutdown().await;
    }
}
