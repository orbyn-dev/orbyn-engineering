use orbyn_contracts::{
    CREW_MAX_DEPTH, CrewBotConfig, CrewBotRole, CrewWorkMode, ModelSelection, ProjectCrewProfile,
    ProjectCrewProfileState, Thread, ThreadChannelState,
};
use serde_json::{Value, json};

use super::{is_chief_bot, parallel};
use crate::app::Core;
use crate::crew::channel_runner::context_restore::{
    context_candidates_tool_spec, restore_context_worker_tool_spec,
};
use crate::crew::channel_runner::restore::restore_plan_tool_spec;
use crate::crew::counterexamples::{COUNTEREXAMPLE_DISPATCH_TOOL, COUNTEREXAMPLE_DRAFT_TOOL};
use crate::crew::profile::selection::provider_wire_id;
use crate::crew::profile::{ProjectCrewStore, goal_roster_readiness};
use crate::crew::{DELEGATE_TOOL, START_TOOL, delegate_tool_spec, tool, tool_specs_for_thread};

pub(super) fn append_writer_guidance(
    text: &mut String,
    profile: &ProjectCrewProfile,
    worktrees_enabled: bool,
) {
    let ready = goal_roster_readiness(profile);
    let expandable = worktrees_enabled
        && profile.work_mode == CrewWorkMode::Parallel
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

pub(super) fn build_worker_prompt(
    bot: &CrewBotConfig,
    task_id: &str,
    depth: u8,
    prompt: &str,
) -> String {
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

impl Core {
    /// Returns the Crew MCP tool specs visible in `tools/list` for `thread_id`.
    /// Channel-delegated bots never see legacy lead-only `crew_start` / `crew_route` /
    /// `crew_review` / `crew_merge_*` tools; `depth = 0` Task Leads see only `crew_delegate`,
    /// and `depth >= 1` helpers see no Crew delegation tools at all (`StrictDepthOne`).
    pub(crate) fn crew_tool_specs_for_thread(&self, thread_id: &str) -> Vec<Value> {
        if self.is_channel_bot_thread(thread_id) {
            let can_delegate_helper = {
                let reg = self
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                reg.active_by_child.get(thread_id).is_some_and(|run| {
                    run.depth < CREW_MAX_DEPTH && !parallel::temporary(&run.task_id)
                })
            };
            let mut tools = Vec::new();
            if can_delegate_helper {
                tools.push(delegate_tool_spec());
            }
            tools.push(restore_plan_tool_spec());
            tools.push(context_candidates_tool_spec());
            tools.push(restore_context_worker_tool_spec());
            return tools;
        }
        let include_legacy_route = !self.should_hide_legacy_crew_route(thread_id);
        let mut tools = tool_specs_for_thread(include_legacy_route);
        // Crew workers and subagents are refused Counterexamples tool calls; do not advertise
        // tools they cannot use.
        let worker = self
            .store
            .crew_task_for_worker(thread_id)
            .ok()
            .flatten()
            .is_some();
        let subagent = self.store.thread(thread_id).ok().is_some_and(|thread| {
            thread
                .lifecycle
                .as_ref()
                .is_some_and(|life| life.relation.as_deref() == Some("subagent"))
        });
        if worker || subagent {
            tools.retain(|spec| {
                let name = spec["name"].as_str().unwrap_or_default();
                name != COUNTEREXAMPLE_DRAFT_TOOL
                    && name != COUNTEREXAMPLE_DISPATCH_TOOL
                    && name != crate::crew::RESTORE_CONTEXT_TOOL
            });
        }
        if worker {
            tools.push(restore_plan_tool_spec());
            tools.push(context_candidates_tool_spec());
            tools.push(restore_context_worker_tool_spec());
        }
        if self
            .store
            .thread(thread_id)
            .ok()
            .is_some_and(|t| self.is_solo_thread(&t))
        {
            tools.retain(|spec| spec["name"].as_str() != Some(DELEGATE_TOOL));
        }
        if !include_legacy_route && let Ok(thread) = self.store.thread(thread_id) {
            let goals = self.goal_lead_allowed(&thread);
            let parallel = self.config.crew_writer_worktrees
                && self
                    .ready_team_profile_for_thread(&thread)
                    .is_some_and(|profile| {
                        profile.work_mode == CrewWorkMode::Parallel
                            && profile.roster.iter().any(parallel::eligible)
                    });
            for spec in &mut tools {
                match spec["name"].as_str() {
                    Some(DELEGATE_TOOL) => {
                        if goals {
                            tool::enable_goal_actions(spec);
                        }
                        if parallel {
                            spec["inputSchema"]["properties"]["parallel"] = json!({
                                "type":"boolean",
                                "description":"For independent scoped coding tasks, reuse one isolated Builder ID with parallel=true on each call. The service allocates temporary slots within project limits."
                            });
                        }
                    }
                    Some(START_TOOL) if goals => tool::enable_goal_start(spec),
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
             You are the only conversational contact. Treat @mentions as specialist requests, not direct messages. Keep replies in this parent thread and summarize worker handoffs here.\n\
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
             - **Counterexamples:** when the person states an explicit correction in this thread, \
             you may call `crew_counterexample_draft` to propose a closed, allowlisted DRAFT scenario bound \
             to that person message. It never accepts the scenario, starts a run or creates policy; only \
             a person accepts a scenario, runs it or binds a rule. If a finding already has a \
             Person-assigned repair owner and a different verifier, `crew_counterexample_dispatch` queues \
             exactly one repair task for the owner; never assign, verify, dismiss or decide for the person, \
             and never dispatch a second owner.\n\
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

        let channel = self.crew.channels.thread_bots(&thread.id);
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

        if let Some((review_id, _)) = self.crew.channels.review_scope(&thread.id)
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
        let active = self.crew.channels.active_bots(&thread.id);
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
        if let Ok(cu) = self.store.computer_use_config()
            && cu.enabled
            && cu.mode != orbyn_contracts::ComputerMode::Off
        {
            let mode_label = match cu.mode {
                orbyn_contracts::ComputerMode::GuideOnly => {
                    "Guide-only (read desktop state, inspect windows, and draw click-through overlay annotations; physical input clicks and typing are disabled)"
                }
                orbyn_contracts::ComputerMode::Controlled => {
                    "Controlled (full desktop and browser control subject to per-app consent and approvals)"
                }
                orbyn_contracts::ComputerMode::Off => unreachable!(),
            };
            text.push_str(&format!(
                "\n<computer_use>\nActive mode: {mode_label}\n\
                 Priority 1 — Code, files, Git, tests, APIs: Always use normal code, terminal, MCP, and Crew tools; never drive a GUI for tasks a CLI or API can perform.\n\
                 Priority 2 — Localhost & web checks: Prefer headless/CDP browser tools over moving the physical cursor.\n\
                 Priority 3 — Native GUI apps & visual guidance: Use `computer_*` tools only when the user explicitly references a desktop app or visible screen, or when a task requires a GUI app with no CLI/API.\n\
                 </computer_use>\n"
            ));
        }
        text.push_str("</chief_of_staff_coordinator>");
        Some(text)
    }

    /// Server-created chats (for example, an issue draft) have no provider picker.
    /// Only a saved Ready Chief can replace that launcher's default. Creation revalidates it.
    pub(crate) fn configured_chief_provider(
        &self,
        project_id: &str,
    ) -> crate::error::Result<Option<String>> {
        if !self.crew_enabled() {
            return Ok(None);
        }
        let saved = ProjectCrewStore::new(self.store.clone()).profile(project_id)?;
        if saved.state != ProjectCrewProfileState::Ready {
            return Ok(None);
        }
        let Some(bot) = saved
            .roster
            .into_iter()
            .find(|bot| bot.enabled && is_chief_bot(bot))
        else {
            return Ok(None);
        };
        // A saved project or inherited global v2 record can name a different provider than the
        // project copy's legacy mirror; the effective record is what a new Chief thread would use.
        let provider = self
            .crew_bot_selection(Some(project_id), &bot.id)?
            .map(|record| record.provider)
            .filter(|provider| !provider.trim().is_empty())
            .unwrap_or(bot.provider);
        Ok(Some(provider))
    }

    /// Returns the Chief of Staff's default selection when `engine` matches an
    /// enabled Chief in a Ready profile, honoring any explicit overrides in `request`.
    pub(crate) async fn new_chief_selection(
        &self,
        project_id: &str,
        engine: &str,
        request: Option<&orbyn_contracts::CreateThread>,
    ) -> crate::error::Result<Option<ModelSelection>> {
        use crate::agents::selection;
        use crate::error::CoreError;

        if self.configured_chief_provider(project_id)?.is_none() {
            return Ok(None);
        }
        let profile = self.crew_project_profile(project_id).await?;
        let chief = profile
            .roster
            .iter()
            .find(|bot| bot.enabled && is_chief_bot(bot));
        let Some(chief) = chief.filter(|_| profile.state == ProjectCrewProfileState::Ready) else {
            return Ok(None);
        };
        // The saved project record (or an inherited global default-roster record) supplies the
        // Chief's default selection; explicit overrides in `request` take precedence.
        let resolved = self
            .resolve_crew_bot_selection(Some(project_id), chief)
            .await?;
        let provider = resolved.record.provider.clone();
        if !provider_wire_id(&provider).eq_ignore_ascii_case(&provider_wire_id(engine)) {
            return Ok(None);
        }
        let (model, same_model) = match request.and_then(|draft| draft.model.as_deref()) {
            Some(raw) => {
                let explicit = selection::explicit_model(Some(raw)).map(str::to_owned);
                let same = explicit == resolved.model;
                (explicit, same)
            }
            None => (resolved.model.clone(), true),
        };
        let explicit_effort = request.and_then(|draft| draft.effort.as_deref());
        if resolved.ambiguous && same_model && explicit_effort.is_none() {
            let saved = resolved
                .record
                .legacy_original
                .as_deref()
                .unwrap_or("effort");
            return Err(CoreError::Invalid(format!(
                "Choose a model for the Chief of Staff before starting a thread: saved Effort '{saved}' has no unique match offered by '{provider}'."
            )));
        }
        let effort = match explicit_effort {
            Some(raw) => {
                let trimmed = raw.trim();
                (!trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("default"))
                    .then(|| trimmed.to_owned())
            }
            None => same_model.then(|| resolved.effort.clone()).flatten(),
        };
        // Saved v2 options reach the first run only when keeping the Chief's model;
        // explicit draft options always apply.
        let mut options = if same_model {
            resolved.record.options.clone()
        } else {
            Default::default()
        };
        if let Some(draft) = request {
            options.extend(draft.options.clone());
        }
        let chosen = ModelSelection {
            model,
            effort,
            options,
        };
        let catalog = self
            .engines
            .models_for(engine, &[chosen.model.as_deref()])
            .await?;
        selection::check(&catalog, &chosen)?;
        Ok(Some(chosen))
    }
}
