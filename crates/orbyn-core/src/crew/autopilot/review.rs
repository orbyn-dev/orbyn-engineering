//! Autopilot at the gate: every request of a Crew worker passes the always-denied list, the trip
//! wires and the chain before a rule or a person is asked (see the [README](README.md)). The
//! gate calls this through [`ActionReview`], bound by `McpService::bind_host` only when the Crew
//! Preview flag is on. A saved lead-requested review-comment claim has a narrow
//! Network admission branch; other requests outside a Crew task enforce N1 only.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use async_trait::async_trait;
use orbyn_contracts::{ActionKind, BriefEffect, LeaseMode, ResultState, StopReason};
use serde_json::{Value, json};

use super::blast::{self, Blast, Facts, read_remotes};
use super::chain::{Approvers, Outcome, Summary, decide};
use super::hard::{self, Ctx, Scene, context, refuse_in};
use super::tier::{Grants, Need, tier};
use super::tripwire::{injection_in, injection_in_value, tripped};
use super::{Mode, ledger, read_allowed_hosts};
use crate::app::Core;
use crate::crew::lifecycle::is_final;
use crate::crew::wire_name;
use crate::error::Result;
use crate::governance::approvals::{ActionAsk, ActionReview, Review, RunScope};
use crate::store::{CrewRun, CrewTask};
use crate::util::unix_now;

/// Where a mode is chosen. A crew's choice beats its repository's, which beats the default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModeScope {
    Default,
    Repo(String),
    Crew(String),
}

/// The store's key for a scope.
pub fn scope_key(scope: &ModeScope) -> String {
    match scope {
        ModeScope::Default => "default".to_owned(),
        ModeScope::Repo(id) => format!("repo:{id}"),
        ModeScope::Crew(id) => format!("crew:{id}"),
    }
}

/// What Core keeps for Autopilot: the approvers, set by whoever wires the lead and a second engine.
#[derive(Default)]
pub struct Autopilot {
    pub(crate) approvers: Mutex<Approvers>,
    pub(super) engine_approvers: AtomicBool,
    /// Commands held for a person, in memory only ([`super::held`]).
    pub(crate) held: Mutex<super::HeldBook>,
    /// Guarded commands let through, waiting for their exit status ([`super::exit`]), in memory only.
    pub(crate) exits: super::exit::ExitWatches,
}

/// Where a task's worktree is and what the always-denied list needs to know about it, read once per check.
pub(super) struct Ground {
    worktree: PathBuf,
    hosts: Vec<String>,
    branch: Option<String>,
    default: Option<String>,
    data: PathBuf,
}

impl Ground {
    pub(super) async fn read(core: &Core, worktree: &Path, base: Option<&str>) -> Self {
        Self {
            worktree: worktree.to_owned(),
            hosts: read_allowed_hosts(worktree, base).await,
            branch: current_branch(worktree).await,
            default: default_branch(worktree).await,
            data: core.config.data_dir.clone(),
        }
    }

    pub(super) fn scene<'a>(
        &'a self,
        protected: &'a [orbyn_contracts::CrewPathPattern],
    ) -> Scene<'a> {
        Scene {
            worktree: &self.worktree,
            protected,
            allowed_hosts: &self.hosts,
            data_dir: Some(&self.data),
            branch: self.branch.as_deref(),
            default_branch: self.default.as_deref(),
        }
    }
}

/// The gate's side: a weak hold on the core, so the gate does not keep it alive.
pub(crate) struct GateReview(pub Weak<Core>);

#[async_trait]
impl ActionReview for GateReview {
    async fn review(&self, scope: &RunScope, ask: &ActionAsk) -> Review {
        match self.0.upgrade() {
            Some(core) => core.crew_review_action(scope, ask).await,
            // The core is gone, so no lease, rule or worktree can be read. This path never passes:
            // not knowing is a refusal, as everywhere else on the gate.
            None => Review::Deny("Orbyn could not check this action.".to_owned()),
        }
    }

    fn note_denied(&self, scope: &RunScope, ask: &ActionAsk) {
        if let Some(core) = self.0.upgrade() {
            core.release_chief_of_staff_write_reservation(scope, ask);
        }
    }
}

impl Core {
    /// Sets who approves for the lead and who may be a second key. A second key is the first of
    /// `others` on another vendor than the lead.
    pub fn set_crew_approvers(&self, approvers: Approvers) {
        self.crew_autopilot
            .engine_approvers
            .store(false, Ordering::Release);
        *self
            .crew_autopilot
            .approvers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = approvers;
    }

    /// Enables request-scoped engine resolution only in Crew Preview. No process
    /// starts here. Unsupported drivers remain unavailable to the chain.
    pub fn set_crew_engine_approvers(&self) {
        self.crew_autopilot
            .engine_approvers
            .store(self.config.crew_preview, Ordering::Release);
    }

    /// The person's choice for a scope.
    pub fn set_crew_autopilot_mode(&self, scope: &ModeScope, mode: Mode) -> Result<()> {
        self.store
            .set_crew_autopilot_mode(&scope_key(scope), mode.name())
    }

    /// The mode in force: the crew's, else the repository's, else the default, else `Full`. A background run's crew is always `Off`: no
    /// background merge lands without a person is a rule of the code, so no stored row can change it.
    pub fn crew_autopilot_mode(&self, project_id: &str, crew_id: &str) -> Mode {
        if self.crew_background_lead(crew_id) {
            return Mode::Off;
        }
        self.mode_in(&[
            ModeScope::Crew(crew_id.to_owned()),
            ModeScope::Repo(project_id.to_owned()),
            ModeScope::Default,
        ])
    }

    /// The ceiling of a repository as a whole: its choice, else the default, else `Full`. A crew's own choice is not read.
    pub fn crew_project_mode(&self, project_id: &str) -> Mode {
        self.mode_in(&[ModeScope::Repo(project_id.to_owned()), ModeScope::Default])
    }

    fn mode_in(&self, scopes: &[ModeScope]) -> Mode {
        scopes
            .iter()
            .find_map(|scope| {
                self.store
                    .crew_autopilot_mode_of(&scope_key(scope))
                    .ok()
                    .flatten()
                    .and_then(|text| Mode::parse(&text))
            })
            .unwrap_or_default()
    }

    fn account_only(&self, ask: &ActionAsk) -> Review {
        if hard::account_refused(ask.kind, &ask.target, &ask.paths) {
            Review::Deny(denied_words("N1", hard::RULES[0].1, None))
        } else {
            Review::Pass
        }
    }

    /// The whole check for one action. Any failure to check is a denial.
    pub(crate) async fn crew_review_action(
        self: &Arc<Self>,
        scope: &RunScope,
        ask: &ActionAsk,
    ) -> Review {
        if ask.detail.get("crew_review_comment").is_some() {
            return self.review_comment_action(scope, ask).await;
        }
        let found = self.store.crew_task_for_worker(&scope.thread_id);
        let Ok(found) = found else {
            return Review::Deny("Orbyn could not check this action.".to_owned());
        };
        let Some((task, run)) = found else {
            let account = self.account_only(ask);
            if account != Review::Pass {
                return account;
            }
            if let Some(denial) = self.deny_chief_of_staff_internal_subagent(scope, ask) {
                return denial;
            }
            if let Some(denial) = self.deny_chief_of_staff_excessive_writes(scope, ask) {
                return denial;
            }
            return self.review_channel_bot(scope, ask).await;
        };
        match self.review_for_task(&task, &run, scope, ask).await {
            Ok(review) => review,
            Err(error) => {
                tracing::warn!(%error, "autopilot could not check an action; denying");
                Review::Deny("Orbyn could not check this action.".to_owned())
            }
        }
    }

    /// Denies built-in engine subagent tools (`subagent`, `Agent`, `Task`, `spawn_agent`, etc.)
    /// when a Ready Team-mode parent thread has enabled Project Crew bots, redirecting the Chief
    /// of Staff to delegate via the `crew_delegate` MCP tool instead. Runs before policy and
    /// permission-mode acceptance so it holds even in `FullAccess` mode across all engines routed
    /// through `ApprovalGate`.
    fn deny_chief_of_staff_internal_subagent(
        &self,
        scope: &RunScope,
        ask: &ActionAsk,
    ) -> Option<Review> {
        if !matches!(ask.kind, ActionKind::Tool | ActionKind::Network) || !self.crew_enabled() {
            return None;
        }
        let tool_name = detect_internal_subagent_tool(ask)?;
        let thread = self.store.thread(&scope.thread_id).ok()?;
        if thread
            .lifecycle
            .as_ref()
            .is_some_and(|l| l.relation.as_deref() == Some("subagent"))
            || self.is_crew_worker_thread(&thread.id)
            || self.is_channel_bot_thread(&thread.id)
        {
            return None;
        }
        let profile = self.ready_team_profile_for_thread(&thread)?;
        let enabled: Vec<&str> = profile
            .roster
            .iter()
            .filter(|b| b.enabled && !b.id.eq_ignore_ascii_case("chief"))
            .map(|b| b.id.as_str())
            .collect();
        if enabled.is_empty() {
            return None;
        }
        Some(Review::Deny(format!(
            "This thread is in Team mode with Project Crew bots enabled ({}). \
             Do not spawn built-in engine subagents (`{tool_name}`) — delegate via the \
             `crew_delegate` MCP tool instead.",
            enabled.join(", ")
        )))
    }

    /// Enforces Team-mode Chief of Staff write boundaries when a Ready Team-mode parent thread
    /// has an enabled specialist writer Crew bot: allows small clear edits up to
    /// [`MAX_COS_DIRECT_EDIT_FILES`] distinct files per run and denies substantial inline writes
    /// (3+ distinct files or bulk `patch`/`git apply` mutations), redirecting the coordinator to
    /// `crew_delegate`. Solo mode, non-Ready profiles, subagent/worker threads, and rosters with
    /// no enabled writer bot pass through unchanged.
    fn deny_chief_of_staff_excessive_writes(
        &self,
        scope: &RunScope,
        ask: &ActionAsk,
    ) -> Option<Review> {
        if !self.crew_enabled() {
            return None;
        }
        let check = chief_of_staff_write_targets(scope, ask);
        if matches!(check, CosWriteCheck::None) {
            return None;
        }
        let thread = self.store.thread(&scope.thread_id).ok()?;
        let writers = self.chief_of_staff_writer_bots(&thread)?;
        let writer_list = writers.join(", ");
        let primary_writer = writers.first().map(String::as_str).unwrap_or("build");
        match check {
            CosWriteCheck::None => None,
            CosWriteCheck::UnboundedPatch(cmd) => Some(Review::Deny(format!(
                "Coordinator boundary (Team mode): Chief of Staff cannot run bulk patch command \
                 `{cmd}` inline while specialist writer bot(s) are enabled ({writer_list}). \
                 Delegate implementation via `crew_delegate(bot=\"{primary_writer}\", prompt=\"...\", owned_paths=[...])`, \
                 or switch the thread to Solo mode to edit directly."
            ))),
            CosWriteCheck::Files(paths) => {
                let mut reg = self
                    .crew_channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut distinct: std::collections::BTreeSet<String> = reg
                    .cos_edited_files
                    .get(&scope.run_id)
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                if let Ok(kept) = self.store.kept_changes(&scope.run_id) {
                    for change in kept {
                        distinct.insert(change.path);
                    }
                }
                for path in &paths {
                    distinct.insert(path.clone());
                }
                if distinct.len() > MAX_COS_DIRECT_EDIT_FILES {
                    return Some(Review::Deny(format!(
                        "Coordinator boundary (Team mode): Chief of Staff direct edits are capped at \
                         {MAX_COS_DIRECT_EDIT_FILES} distinct files per turn (attempting {} files). \
                         Delegate substantial changes via `crew_delegate(bot=\"{primary_writer}\", prompt=\"...\", owned_paths=[...])` \
                         (enabled writer bots: {writer_list}), or switch the thread to Solo mode to edit directly.",
                        distinct.len()
                    )));
                }
                let entry = reg
                    .cos_edited_files
                    .entry(scope.run_id.clone())
                    .or_default();
                for path in paths {
                    *entry.entry(path).or_insert(0) += 1;
                }
                None
            }
        }
    }

    /// Releases a provisional Chief-of-Staff direct-edit reservation when the approval gate
    /// ultimately denies, expires, or cancels the action.
    pub(crate) fn release_chief_of_staff_write_reservation(
        &self,
        scope: &RunScope,
        ask: &ActionAsk,
    ) {
        let CosWriteCheck::Files(paths) = chief_of_staff_write_targets(scope, ask) else {
            return;
        };
        let mut reg = self
            .crew_channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(entry) = reg.cos_edited_files.get_mut(&scope.run_id) else {
            return;
        };
        for path in paths {
            if let Some(count) = entry.get_mut(&path) {
                if *count <= 1 {
                    entry.remove(&path);
                } else {
                    *count -= 1;
                }
            }
        }
        if entry.is_empty() {
            reg.cos_edited_files.remove(&scope.run_id);
        }
    }

    async fn review_channel_bot(&self, scope: &RunScope, ask: &ActionAsk) -> Review {
        if !self.is_channel_bot_thread(&scope.thread_id) {
            return Review::Pass;
        }
        // StrictDepthOne: block native built-in engine subagent tools across all channel bots
        // (both depth=0 Task Leads and depth=1 helpers) regardless of permission mode or Autopilot mode.
        if ask.kind == ActionKind::Tool {
            let tool_name = ask
                .detail
                .get("tool")
                .and_then(Value::as_str)
                .unwrap_or(&ask.target)
                .trim();
            if is_internal_subagent_tool(tool_name) {
                let depth = {
                    let reg = self
                        .crew_channel_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.active_by_child.get(&scope.thread_id).map(|r| r.depth)
                };
                let reason = match depth {
                    Some(d) if d >= orbyn_contracts::CREW_MAX_DEPTH => format!(
                        "StrictDepthOne: sub-worker at depth {d} cannot spawn built-in engine \
                         subagents (`{tool_name}`); max_depth = {} is already reached.",
                        orbyn_contracts::CREW_MAX_DEPTH
                    ),
                    Some(0) => format!(
                        "StrictDepthOne: channel bot cannot spawn built-in engine subagents \
                         (`{tool_name}`). If you need a single bounded helper at depth 1, \
                         delegate via the `crew_delegate` MCP tool instead."
                    ),
                    _ => format!(
                        "StrictDepthOne: channel bot thread cannot spawn built-in engine \
                         subagents (`{tool_name}`)."
                    ),
                };
                return Review::Deny(reason);
            }
        }
        let (bot_role, active_owned_paths, persistent_bot_id) = {
            let reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(active) = reg.active_by_child.get(&scope.thread_id) {
                (Some(active.role), active.owned_paths.clone(), None)
            } else {
                let bot_id = reg
                    .persistent_child
                    .iter()
                    .find(|(_, child)| child.as_str() == scope.thread_id)
                    .map(|((_, bot_id), _)| bot_id.clone());
                let owned = reg
                    .last_owned_paths_by_child
                    .get(&scope.thread_id)
                    .cloned()
                    .unwrap_or_default();
                (None, owned, bot_id)
            }
        };
        let profile = crate::crew::profile::ProjectCrewStore::new(self.store.clone())
            .profile(&scope.project_id)
            .ok();
        let resolved_role = bot_role.or_else(|| {
            let bot_id = persistent_bot_id.as_deref()?;
            profile
                .as_ref()?
                .roster
                .iter()
                .find(|b| b.id == bot_id)
                .map(|b| b.role)
        });
        // Read-only bot roles (`Reviewer`, `Researcher`) must never modify files directly, even
        // under `AutoEdits` or `FullAccess` or when Autopilot is `Off`.
        if ask.kind == ActionKind::FileChange
            && resolved_role.is_some_and(crate::crew::channel_runner::is_read_only_bot_role)
        {
            return Review::Deny(format!(
                "Read-only Crew bot ({:?}) cannot modify files.",
                resolved_role.expect("checked is_some")
            ));
        }

        let Some(worktree) = scope.write_scope.as_ref().map(|w| w.checkout.clone()) else {
            return Review::Pass;
        };
        let lease_base = scope
            .write_scope
            .as_ref()
            .map_or_else(|| worktree.clone(), |w| w.engine_cwd.clone());
        let write_lease = parse_channel_write_lease(&active_owned_paths);
        let check_commands: Vec<String> = profile.map(|p| p.checks).unwrap_or_default();

        let ground = Ground::read(self, &worktree, None).await;
        let scene = ground.scene(&[]);
        let read_tool = read_only_tool_paths(ask);
        let merged_paths: Vec<String> = match &read_tool {
            Some(info) => info.hard_paths(),
            None => ask.paths.clone(),
        };
        let mut ctx = context(ask.kind, &ask.target, &merged_paths, &scene);
        ctx.lease_base = Some(&lease_base);
        ctx.read_only_tool = is_safe_read_only_tool(read_tool.as_ref(), &lease_base, &worktree);

        // Hard rules (N1, N2, N4-N10: account files, secrets, force-push main, `.orbyn/crew.json`,
        // deploys, etc.) hold fail-closed across all action kinds and permission modes. N3
        // (un-allowlisted network hosts) stays `Review::Pass` on channel bots so `Supervised` asks
        // the person and `FullAccess` can still run `gh`/`npm`/`curl`.
        if let Some(refusal) = refuse_in(&ctx) {
            if refusal.id == "N3" {
                return Review::Pass;
            }
            return Review::Deny(denied_words(
                refusal.id,
                refusal.rule,
                refusal.detail.as_deref(),
            ));
        }

        if ask.kind == ActionKind::FileChange {
            match &write_lease {
                ChannelWriteLease::Invalid => {
                    return Review::Deny(
                        "This bot's owned_paths lease could not be validated; write refused."
                            .to_owned(),
                    );
                }
                ChannelWriteLease::Patterns(grants)
                    if !channel_write_in_lease(ask, &worktree, &lease_base, grants) =>
                {
                    return Review::Deny(channel_write_denial(
                        "This write is outside the bot's leased owned_paths.",
                        ask,
                        &active_owned_paths,
                    ));
                }
                ChannelWriteLease::WholeWorktree
                    if !channel_write_in_worktree(ask, &worktree, &lease_base) =>
                {
                    return Review::Deny(channel_write_denial(
                        "This write is outside the bot's leased worktree.",
                        ask,
                        &active_owned_paths,
                    ));
                }
                _ => {}
            }
            // Sensitive `.env` and CI workflow paths always require explicit human approval
            // (`Review::Person`), never silent `Review::Pass` under `AutoEdits` / `FullAccess`.
            let written_paths = super::hard::written(&ctx);
            let touches_env_or_ci = written_paths
                .iter()
                .chain(ctx.paths.iter())
                .any(|p| super::tier::is_ci(p) || is_env_file_path(p))
                || super::tier::is_ci(&ask.target)
                || is_env_file_path(&ask.target);
            if touches_env_or_ci {
                return Review::Person;
            }
            if injection_in(&ask.summary)
                .or_else(|| injection_in(&ask.target))
                .is_some()
            {
                return Review::Person;
            }
        } else if injection_in(&ask.summary)
            .or_else(|| injection_in(&ask.target))
            .or_else(|| injection_in_value(&ask.detail))
            .is_some()
        {
            return Review::Person;
        }

        if !matches!(self.guard_of(&ctx, &worktree).await, Ok(None)) {
            return Review::Person;
        }

        if !matches!(
            scope.mode,
            orbyn_contracts::PermissionMode::Supervised
                | orbyn_contracts::PermissionMode::AutoEdits
        ) || !matches!(
            ask.kind,
            ActionKind::Command | ActionKind::Tool | ActionKind::FileChange
        ) || self.crew_project_mode(&scope.project_id) == Mode::Off
        {
            return Review::Pass;
        }

        if ask.kind == ActionKind::FileChange
            && matches!(write_lease, ChannelWriteLease::WholeWorktree)
        {
            let written_paths = super::hard::written(&ctx);
            let sensitive_manifest_or_script = written_paths
                .iter()
                .chain(ctx.paths.iter())
                .any(|p| is_sensitive_whole_worktree_path(p, &check_commands))
                || is_sensitive_whole_worktree_path(&ask.target, &check_commands);
            let tiered = tier(
                &ctx,
                &Grants {
                    writes: &[],
                    check_commands: &check_commands,
                },
            );
            if tiered.need == Need::TwoKeys {
                return Review::Person;
            }
            if !sensitive_manifest_or_script {
                return Review::Approved;
            }
            // Sensitive manifests, lockfiles, scripts, and check-runner configs go through `tier()`
            // instead of silent WholeWorktree auto-approval.
            return if tiered.need == Need::Nothing {
                Review::Approved
            } else {
                Review::Pass
            };
        }
        let write_grants: &[orbyn_contracts::CrewPathPattern] = match &write_lease {
            ChannelWriteLease::Patterns(grants) => grants.as_slice(),
            _ => &[],
        };
        let tiered = tier(
            &ctx,
            &Grants {
                writes: write_grants,
                check_commands: &check_commands,
            },
        );
        if tiered.need == Need::Nothing {
            Review::Approved
        } else if tiered.need == Need::TwoKeys && ask.kind == ActionKind::FileChange {
            Review::Person
        } else {
            Review::Pass
        }
    }

    async fn review_for_task(
        self: &Arc<Self>,
        task: &CrewTask,
        run: &CrewRun,
        scope: &RunScope,
        ask: &ActionAsk,
    ) -> Result<Review> {
        if is_final(&task.state) {
            return Ok(Review::Deny("This task has ended.".to_owned()));
        }
        let (Some(brief), Some(key)) = (
            self.store.crew_brief(&task.id)?,
            self.store.crew_answer_key(&task.id)?,
        ) else {
            return Ok(Review::Deny(
                "This task has no brief to check against.".to_owned(),
            ));
        };
        let needles = crate::crew::key_needles(&key);
        let Some(worktree) = run
            .worktree
            .as_deref()
            .map(PathBuf::from)
            .or_else(|| scope.write_scope.as_ref().map(|w| w.checkout.clone()))
        else {
            return Ok(Review::Deny(
                "Orbyn could not find this task's worktree.".to_owned(),
            ));
        };
        let project = self.store.thread(&run.lead_thread_id)?.project_id;
        let mode = self.crew_autopilot_mode(&project, &task.crew_id);
        // A relative path resolves where the write scope resolves it, so the lease is read against
        // the file the engine writes. Without a write scope the worktree is all there is to go on.
        let lease_base = scope
            .write_scope
            .as_ref()
            .map_or_else(|| worktree.clone(), |scope| scope.engine_cwd.clone());
        let ground = Ground::read(self, &worktree, run.base_commit.as_deref()).await;
        let scene = ground.scene(&key.protected_paths);
        let read_tool = read_only_tool_paths(ask);
        let merged_paths: Vec<String> = match &read_tool {
            Some(info) => info.hard_paths(),
            None => ask.paths.clone(),
        };
        let mut ctx = context(ask.kind, &ask.target, &merged_paths, &scene);
        ctx.lease_base = Some(&lease_base);
        ctx.read_only_tool = is_safe_read_only_tool(read_tool.as_ref(), &lease_base, &worktree);
        let mut action =
            json!({ "kind": wire_name(&ask.kind), "target": ask.target, "paths": ask.paths });
        // Who asked: the run's engine, and the model its thread runs when the store knows one. Every row this
        // function writes carries them, so the person reads which engine and model asked, not only which answered.
        // A metadata read that fails leaves the model out; it never decides anything.
        action["asker_engine"] = json!(scope.engine);
        if let Some(model) = self.asker_model(&scope.thread_id) {
            action["asker_model"] = json!(model);
        }

        // Trip wire: text that reads as injected instructions. A file's own content is not scanned.
        let mut scanned = injection_in(&ask.summary).or_else(|| injection_in(&ask.target));
        if ask.kind != ActionKind::FileChange {
            scanned = scanned.or_else(|| injection_in_value(&ask.detail));
        }
        if let Some(class) = scanned {
            let body = json!({ "wire": "injection", "class": class, "action": action });
            self.autopilot_record(task, "tripwire", &body, &needles)?;
            self.autopilot_stop(
                task,
                StopReason::InjectionSuspected,
                "injection_suspected",
                "The task stopped: a request held text that looks like injected instructions.",
            );
            return Ok(Review::Deny(
                "The task stopped: a request held text that looks like injected instructions."
                    .to_owned(),
            ));
        }

        // The always-denied list: before any approver, rule or mode.
        if let Some(refusal) = refuse_in(&ctx) {
            let mut body = json!({ "action": action, "decided_by": "hard_rule", "rule": refusal.id, "name": refusal.rule, "mode": mode.name() });
            if let Some(detail) = &refusal.detail {
                body["detail"] = json!(detail);
            }
            return self.autopilot_denied(
                task,
                &body,
                &denied_words(refusal.id, refusal.rule, refusal.detail.as_deref()),
                &needles,
            );
        }

        // The lease (H10) at the boundary: a file change may name only paths the brief granted this
        // worker. Refused here with the lease's own words, before the write, rather than left to the
        // verifier's file_scope to notice afterwards. The always-denied list above keeps its own
        // words for a protected path. A refused write is recorded as a denial (`decided_by: lease`), so it counts
        // toward the trip wires (3 in a row, 20 in a run) like any other: a worker cannot retry out-of-lease
        // writes without limit.
        if let Some(words) =
            self.crew_refuse_lease_write(&task.id, run.member.as_str(), &worktree, &lease_base, ask)
        {
            let body = json!({ "action": action, "decided_by": "lease", "mode": mode.name() });
            return self.autopilot_denied(task, &body, &words, &needles);
        }

        // The blast-radius guard: a destructive command against a production-linked target needs a second key, even in Full. It is
        // above the tier (a check command or a lease does not exempt it) and below N3 and N8, which have already refused.
        let guard = self.guard_of(&ctx, &worktree).await?;

        // A person's one-time approval of exactly this command, now that the list above has passed it again. A guarded command's
        // approval also holds only while its targets are the ones that were held (a `git remote set-url` in between voids it).
        let resolved: &[String] = guard.as_ref().map_or(&[], |g| g.resolved.as_slice());
        if let Some(taken) = self.held_take(task, &scope.thread_id, ask, resolved, unix_now()) {
            let mut body = json!({ "action": action, "decided_by": "person", "actor": "user", "hold": taken.id, "mode": mode.name() });
            if let Some(guard) = &taken.guard {
                body["guard"] = guard.clone();
            }
            let row = self.autopilot_record(task, "allowed", &body, &needles)?;
            if taken.guard.is_some() {
                self.exit_watch(
                    task,
                    &scope.thread_id,
                    ask,
                    Some(&taken.id),
                    Some(row),
                    taken.guard.as_ref(),
                    unix_now(),
                );
            }
            return Ok(Review::Approved);
        }

        let writes: Vec<_> = brief
            .files
            .iter()
            .filter(|g| g.mode == LeaseMode::Write)
            .map(|g| g.path.clone())
            .collect();
        let commands: Vec<String> = key
            .checks
            .iter()
            .filter_map(orbyn_contracts::CrewCheck::command)
            .collect();
        let mut tiered = tier(
            &ctx,
            &Grants {
                writes: &writes,
                check_commands: &commands,
            },
        );
        if guard.is_some() {
            tiered.need = Need::Guarded;
        }
        let mut summary = Summary {
            kind: wire_name(&ask.kind),
            target: ledger::shown(&ask.target, &needles),
            paths: ask
                .paths
                .iter()
                .take(20)
                .map(|p| ledger::shown(p, &needles))
                .collect(),
            brief: ledger::shown(&brief.outcome, &needles),
            effects: brief.allowed_effects.iter().map(effect_name).collect(),
            tier: tiered.need.tier().to_owned(),
            reasons: tiered.reasons.iter().map(|r| (*r).to_owned()).collect(),
        };
        if let Some(found) = &guard {
            summary.reasons.insert(
                0,
                format!(
                    "it can destroy data on a production-linked target ({}: {}, target {})",
                    wire_name(&found.category),
                    found.matched_by,
                    found.target
                ),
            );
        }
        let guard_body = guard.as_ref().map(guard_body);
        let approvers = if self.crew_autopilot.engine_approvers.load(Ordering::Acquire)
            && mode != Mode::Off
            && tiered.need != Need::Nothing
            && (tiered.need != Need::Guarded || mode == Mode::Full)
        {
            self.engine_approvers(task, run, &brief, mode).await
        } else {
            self.crew_autopilot
                .approvers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        };
        if let Some(lead) = &approvers.lead {
            action["lead_engine"] = json!(lead.engine());
            action["lead_family"] = json!(lead.family());
        }
        let outcome = decide(mode, tiered.need, &summary, &approvers).await;
        if !self.approval_task_live(task, run, mode) {
            // An answer is never applied to a task that changed under it, and the refusal still leaves a ledger row.
            let body = json!({ "action": action, "decided_by": "hard_rule", "rule": "approval_stale", "mode": mode.name() });
            return self.autopilot_denied(
                task,
                &body,
                "This task or its approval permission has changed.",
                &needles,
            );
        }
        // A command the chain refused is held for a person, who may approve that one command once.
        if let Outcome::Deny { reason, .. } = &outcome {
            self.held_make_guarded(
                task,
                &scope.thread_id,
                ask,
                reason,
                &needles,
                guard_body.as_ref(),
                unix_now(),
            );
        }
        let settled = Settled {
            ask,
            thread: &scope.thread_id,
            action: &action,
            guard: guard_body.as_ref(),
        };
        self.settle_review(task, &settled, &summary, mode, outcome, &needles)
    }

    /// The model the asking run's thread is on, for the ledger row. `None` when the thread names none or cannot be
    /// read: this is what the row says, never what the chain decides, so an unreadable thread never denies.
    fn asker_model(&self, thread: &str) -> Option<String> {
        self.store
            .thread(thread)
            .ok()?
            .model
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty())
    }

    /// What the blast-radius guard holds in this command, if anything. It reads this device's two lists and, for a push, the
    /// worktree's own remotes. A list that cannot be read is an error, so the action is denied: not knowing is never a reason to allow.
    pub(super) async fn guard_of(&self, ctx: &Ctx<'_>, worktree: &Path) -> Result<Option<Blast>> {
        let pushes = ctx
            .commands
            .iter()
            .any(|c| c.program == "git" && c.args.iter().any(|a| a == "push"));
        let remotes = if pushes {
            read_remotes(worktree).await
        } else {
            std::collections::HashMap::new()
        };
        let facts = Facts::new(self.store.crew_guard_targets()?, remotes);
        Ok(blast::blast(ctx, &facts))
    }

    fn settle_review(
        self: &Arc<Self>,
        task: &CrewTask,
        settled: &Settled<'_>,
        summary: &Summary,
        mode: Mode,
        outcome: Outcome,
        needles: &[String],
    ) -> Result<Review> {
        let action = settled.action;
        let answer = |a: &super::Answer| json!({ "approve": a.approve, "reason": a.reason });
        let base = |decided_by: &str| {
            let mut body = json!({ "action": action, "decided_by": decided_by, "tier": summary.tier, "reasons": summary.reasons, "mode": mode.name() });
            if let Some(guard) = settled.guard {
                body["guard"] = guard.clone();
            }
            body
        };
        match outcome {
            Outcome::Allow {
                decided_by,
                lead,
                second,
            } => {
                let mut body = base(decided_by);
                body["lead"] = lead.as_ref().map_or(Value::Null, answer);
                body["second"] = second.as_ref().map_or(
                    Value::Null,
                    |(engine, a)| json!({ "engine": engine, "answer": answer(a) }),
                );
                let row = self.autopilot_record(task, "allowed", &body, needles)?;
                if settled.guard.is_some() {
                    self.exit_watch(
                        task,
                        settled.thread,
                        settled.ask,
                        None,
                        Some(row),
                        settled.guard,
                        unix_now(),
                    );
                }
                Ok(Review::Approved)
            }
            Outcome::Person { why } => {
                let mut body = base("person");
                body["why"] = json!(why);
                self.autopilot_record(task, "person", &body, needles)?;
                Ok(Review::Person)
            }
            Outcome::Deny {
                decided_by,
                reason,
                lead,
                second,
                disagreement,
                needs_second_engine,
            } => {
                let mut body = base(decided_by);
                body["lead"] = lead.as_ref().map_or(Value::Null, answer);
                body["second"] = second.as_ref().map_or(
                    Value::Null,
                    |(engine, a)| json!({ "engine": engine, "answer": answer(a) }),
                );
                body["needs_second_engine"] = json!(needs_second_engine);
                body["reason"] = json!(reason);
                if disagreement {
                    self.autopilot_record(task, "disagreement", &body, needles)?;
                }
                self.autopilot_denied(
                    task,
                    &body,
                    &format!("Denied: {}", ledger::shown(&reason, needles)),
                    needles,
                )
            }
        }
    }

    /// Records a denial, trips the wire if the counts say so, and returns what the requester reads.
    fn autopilot_denied(
        self: &Arc<Self>,
        task: &CrewTask,
        body: &Value,
        words: &str,
        needles: &[String],
    ) -> Result<Review> {
        self.autopilot_record(task, "denied", body, needles)?;
        let (in_a_row, in_a_run) = self.store.crew_autopilot_denials(&task.id)?;
        if tripped(in_a_row, in_a_run) {
            let wire = json!({ "wire": "denials", "in_a_row": in_a_row, "in_a_run": in_a_run });
            self.autopilot_record(task, "tripwire", &wire, needles)?;
            self.autopilot_stop(
                task,
                StopReason::TooManyDenials,
                "too_many_denials",
                "The task stopped: too many denials.",
            );
            return Ok(Review::Deny(
                "The task stopped: too many denials.".to_owned(),
            ));
        }
        Ok(Review::Deny(words.to_owned()))
    }

    /// Stops a task through the lifecycle, so its leases end, its worker's run is cancelled and the lead is told.
    pub(crate) fn autopilot_stop(
        self: &Arc<Self>,
        task: &CrewTask,
        reason: StopReason,
        name: &str,
        why: &str,
    ) {
        match self.store.move_crew_task(&task.id, "stopped", Some(name)) {
            Ok(moved) => self.end_crew_task(&moved, ResultState::Stopped, Some(reason), why, None),
            Err(error) => tracing::debug!(%error, "autopilot found the task already moved"),
        }
    }
}

/// What a settled review needs besides the outcome.
struct Settled<'a> {
    ask: &'a ActionAsk,
    thread: &'a str,
    action: &'a Value,
    guard: Option<&'a Value>,
}

/// The ledger's account of why the guard held a command: its category, the target (redacted when the row is stored), what matched
/// and the list that forced it, if one did.
fn guard_body(found: &Blast) -> Value {
    json!({
        "category": wire_name(&found.category),
        "target": found.target,
        "matched_by": found.matched_by,
        "list": found.list,
        "resolved": found.resolved,
    })
}

struct ReadTool {
    paths: Vec<String>,
    patterns: Vec<String>,
    requires_path: bool,
    unsafe_input: bool,
}

impl ReadTool {
    /// All paths and patterns passed into `hard::context` so `N1..N10` see every target.
    fn hard_paths(&self) -> Vec<String> {
        let mut out = self.paths.clone();
        for item in &self.patterns {
            if !out.iter().any(|seen| seen == item) {
                out.push(item.clone());
            }
        }
        out
    }
}

fn push_unique(list: &mut Vec<String>, raw: &str) {
    let trimmed = raw.trim();
    if !trimmed.is_empty() && !list.iter().any(|seen| seen == trimmed) {
        list.push(trimmed.to_owned());
    }
}

fn extract_string_or_array(value: &Value, dest: &mut Vec<String>, unsafe_input: &mut bool) {
    match value {
        Value::Null => {}
        Value::String(s) => push_unique(dest, s),
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(s) => push_unique(dest, s),
                    _ => *unsafe_input = true,
                }
            }
        }
        _ => *unsafe_input = true,
    }
}

fn is_safe_read_only_tool(
    read_tool: Option<&ReadTool>,
    lease_base: &Path,
    worktree: &Path,
) -> bool {
    read_tool.is_some_and(|info| {
        !info.unsafe_input
            && (!info.requires_path || !info.paths.is_empty())
            && info
                .paths
                .iter()
                .all(|path| is_inside_worktree(path, lease_base, worktree))
            && info
                .patterns
                .iter()
                .all(|pat| is_pattern_safe(pat, lease_base, worktree))
    })
}

fn is_sem_read_tool(tool: &str) -> bool {
    matches!(
        tool,
        "sem_find"
            | "sem_diff"
            | "sem_impact"
            | "sem_certify"
            | "mcp__orbyn_engineering__sem_find"
            | "mcp__orbyn_engineering__sem_diff"
            | "mcp__orbyn_engineering__sem_impact"
            | "mcp__orbyn_engineering__sem_certify"
    )
}

fn read_only_tool_paths(ask: &ActionAsk) -> Option<ReadTool> {
    if ask.kind != ActionKind::Tool || ask.target.starts_with("orbyn_") {
        return None;
    }
    let is_acp = ask.detail.get("toolCall").is_some();
    let requires_path = if is_acp {
        // ACP permission_action shape: must be toolCall.kind == "read" with no spoofed detail.tool.
        if ask.detail.pointer("/toolCall/kind").and_then(Value::as_str) != Some("read")
            || ask.detail.get("tool").is_some()
        {
            return None;
        }
        !is_sem_read_tool(ask.target.trim())
    } else if ask.detail.get("input").is_some() || ask.detail.get("tool").is_some() {
        // Native classify_tool shape: { "tool": <name>, "input": { ... } } with target == tool.
        if !ask.detail.get("input").is_some_and(Value::is_object) {
            return None;
        }
        let tool = ask.detail.get("tool").and_then(Value::as_str)?;
        if tool != ask.target {
            return None;
        }
        match tool {
            "Read" | "read" => true,
            "Glob" | "glob" | "Grep" | "grep" | "LS" | "ls" | "list" => false,
            _ if is_sem_read_tool(tool) => false,
            _ => return None,
        }
    } else if is_sem_read_tool(ask.target.trim()) {
        false
    } else {
        return None;
    };

    let mut paths = Vec::new();
    let mut patterns = Vec::new();
    let mut unsafe_input = false;

    for path in &ask.paths {
        push_unique(&mut paths, path);
    }
    for location in ask
        .detail
        .pointer("/toolCall/locations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(path) = location.get("path") {
            match path {
                Value::String(s) => push_unique(&mut paths, s),
                Value::Null => {}
                _ => unsafe_input = true,
            }
        }
    }

    const PATH_KEYS: [&str; 12] = [
        "path",
        "file",
        "file_path",
        "filePath",
        "dir",
        "directory",
        "cwd",
        "root",
        "folder",
        "paths",
        "target",
        "base",
    ];
    const PATTERN_KEYS: [&str; 3] = ["pattern", "glob", "include"];

    for pointer in ["/toolCall/rawInput", "/input"] {
        if let Some(obj) = ask.detail.pointer(pointer).and_then(Value::as_object) {
            for key in PATH_KEYS {
                if let Some(val) = obj.get(key) {
                    extract_string_or_array(val, &mut paths, &mut unsafe_input);
                }
            }
            for key in PATTERN_KEYS {
                if let Some(val) = obj.get(key) {
                    extract_string_or_array(val, &mut patterns, &mut unsafe_input);
                }
            }
        }
    }
    if !is_acp
        && ask.detail.get("input").is_none()
        && let Some(obj) = ask.detail.as_object()
    {
        for key in PATH_KEYS {
            if let Some(val) = obj.get(key) {
                extract_string_or_array(val, &mut paths, &mut unsafe_input);
            }
        }
    }

    let target = ask.target.trim();
    if super::shell::is_path_like(target) || target.contains('/') || target.contains('\\') {
        push_unique(&mut paths, target);
    } else if is_acp
        && !target.is_empty()
        && !matches!(target, "Read" | "read")
        && !is_sem_read_tool(target)
        && !target.contains(char::is_whitespace)
    {
        // Bare relative filename in ACP title cannot smuggle a relative symlink out of worktree or into N2.
        push_unique(&mut paths, target);
    }

    Some(ReadTool {
        paths,
        patterns,
        requires_path,
        unsafe_input,
    })
}

fn is_pattern_safe(pat: &str, lease_base: &Path, worktree: &Path) -> bool {
    let pat = pat.trim();
    if pat.is_empty() {
        return true;
    }
    let has_bad_start = |part: &str| {
        let part = part.trim();
        let bytes = part.as_bytes();
        let windows_drive =
            bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':');
        part.starts_with(['/', '~', '\\', '$', '%']) || windows_drive
    };
    if has_bad_start(pat) || pat.split(['/', '\\', ',', '{', '}']).any(|seg| seg == "..") {
        return false;
    }
    if pat.split([',', '{', '}']).any(has_bad_start) {
        return false;
    }
    if pat.contains(['/', '\\']) {
        let prefix: Vec<&str> = pat
            .split(['/', '\\'])
            .take_while(|seg| !seg.contains(['*', '?', '[', '{']))
            .collect();
        if !prefix.is_empty() {
            let joined = prefix.join("/");
            return is_inside_worktree(&joined, lease_base, worktree);
        }
    }
    true
}

fn is_inside_worktree(word: &str, lease_base: &Path, worktree: &Path) -> bool {
    let word = word.trim();
    if word.is_empty() || matches!(word, "/dev/null" | "NUL" | "nul") {
        return false;
    }
    if super::shell::outside_from(word, Some(lease_base), worktree) {
        return false;
    }
    let Ok(canon_worktree) = crate::util::canonicalize(worktree) else {
        return false;
    };
    super::hard::resolve_real_path(word, lease_base)
        .is_some_and(|resolved| resolved.starts_with(&canon_worktree))
}

pub(super) fn denied_words(id: &str, rule: &str, detail: Option<&str>) -> String {
    match detail {
        Some(detail) if !detail.is_empty() => {
            format!("Denied by Autopilot ({id}): {rule}: {detail}. No approval can change this.")
        }
        _ => format!("Denied by Autopilot ({id}): {rule}. No approval can change this."),
    }
}

fn effect_name(effect: &BriefEffect) -> String {
    wire_name(effect)
}

async fn current_branch(worktree: &Path) -> Option<String> {
    let out = crate::source_control::git::git(worktree, &["symbolic-ref", "--short", "-q", "HEAD"])
        .await
        .ok()?;
    let name = crate::source_control::git::text(&out);
    (!name.is_empty()).then_some(name)
}

/// The repository's default branch as `origin/HEAD` names it, when there is such a remote.
async fn default_branch(worktree: &Path) -> Option<String> {
    let out = crate::source_control::git::git(
        worktree,
        &["symbolic-ref", "--short", "-q", "refs/remotes/origin/HEAD"],
    )
    .await
    .ok()?;
    let name = crate::source_control::git::text(&out);
    name.strip_prefix("origin/").map(str::to_owned)
}

/// Maximum number of distinct files Chief of Staff may directly edit in one Team-mode run
/// before edits must be delegated via `crew_delegate`.
pub(crate) const MAX_COS_DIRECT_EDIT_FILES: usize = 2;

enum CosWriteCheck {
    None,
    UnboundedPatch(&'static str),
    Files(Vec<String>),
}

/// Normalizes a write target path for per-run distinct-file counting.
fn normalize_cos_write_path(raw: &str, scope: &RunScope) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || matches!(trimmed, "/dev/null" | "NUL" | "nul") {
        return None;
    }
    if let Some(write_scope) = &scope.write_scope
        && let (Ok(checkout), Some(resolved)) = (
            crate::util::canonicalize(&write_scope.checkout),
            write_scope.resolved(trimmed),
        )
        && let Ok(rel) = resolved.strip_prefix(&checkout)
    {
        let s = rel.to_string_lossy().replace('\\', "/");
        if !s.is_empty() {
            return Some(s);
        }
    }
    let normalized = trimmed.replace('\\', "/");
    let normalized = normalized.trim_start_matches("./");
    (!normalized.is_empty()).then(|| normalized.to_owned())
}

/// Extracts repository write targets touched by `ask` for Chief-of-Staff coordinator accounting.
fn chief_of_staff_write_targets(scope: &RunScope, ask: &ActionAsk) -> CosWriteCheck {
    match ask.kind {
        ActionKind::FileChange => {
            let raw_targets: Vec<&str> = if ask.paths.is_empty() {
                vec![ask.target.as_str()]
            } else {
                ask.paths.iter().map(String::as_str).collect()
            };
            let mut out = Vec::new();
            for raw in raw_targets {
                if let Some(norm) = normalize_cos_write_path(raw, scope)
                    && !out.contains(&norm)
                {
                    out.push(norm);
                }
            }
            if out.is_empty() {
                CosWriteCheck::None
            } else {
                CosWriteCheck::Files(out)
            }
        }
        ActionKind::Command => {
            let commands = super::shell::simple_commands(&ask.target);
            if commands.is_empty() {
                return CosWriteCheck::None;
            }
            for cmd in &commands {
                if cmd.program == "patch" {
                    return CosWriteCheck::UnboundedPatch("patch");
                }
                if cmd.program == "git" && cmd.args.iter().any(|a| a == "apply" || a == "am") {
                    return CosWriteCheck::UnboundedPatch("git apply");
                }
            }
            let Some(worktree) = scope.write_scope.as_ref().map(|w| w.checkout.as_path()) else {
                return CosWriteCheck::None;
            };
            let mut cwd = Some(
                scope
                    .write_scope
                    .as_ref()
                    .map_or_else(|| worktree.to_path_buf(), |w| w.engine_cwd.clone()),
            );
            let mut out = Vec::new();
            for cmd in &commands {
                if matches!(cmd.program.as_str(), "cd" | "pushd" | "chdir" | "popd") {
                    let word = cmd
                        .args
                        .iter()
                        .find(|a| !a.starts_with('-'))
                        .map(String::as_str);
                    cwd = super::shell::change_dir(cwd.as_deref(), word);
                    continue;
                }
                // Coordinator git workflows (`git status`, `git checkout`, `git merge`,
                // `git worktree`, etc.) are not counted as direct source-file edits.
                if cmd.program == "git" {
                    continue;
                }
                for word in super::hard::writes(cmd) {
                    if let Some(rel) = super::shell::relative_from(&word, cwd.as_deref(), worktree)
                        && !rel.is_empty()
                        && !out.contains(&rel)
                    {
                        out.push(rel);
                    }
                }
            }
            if out.is_empty() {
                CosWriteCheck::None
            } else {
                CosWriteCheck::Files(out)
            }
        }
        _ => CosWriteCheck::None,
    }
}

/// One validated `owned_paths` entry for a channel bot delegation.
pub(crate) enum ValidatedChannelOwnedPath {
    WholeWorktree,
    Pattern(orbyn_contracts::CrewPathPattern),
}

impl ValidatedChannelOwnedPath {
    /// Git reports repository-relative paths, including deletions that no longer
    /// exist on disk. Match those names with the same patterns as file approvals.
    pub(in crate::crew) fn covers_git_path(&self, path: &str) -> bool {
        match self {
            Self::WholeWorktree => true,
            Self::Pattern(pattern) => crate::crew::checks::covers(pattern, path),
        }
    }
}

/// Validates a single `owned_paths` entry using the exact rules `parse_channel_write_lease`
/// enforces at the approval gate, so `crew_delegate` rejects malformed globs upfront.
pub(crate) fn validate_channel_owned_path(
    raw: &str,
) -> std::result::Result<ValidatedChannelOwnedPath, String> {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() {
        return Err("owned_paths: every entry must be a non-empty string".to_owned());
    }
    if normalized == "**" || normalized == "." || normalized == "./" {
        return Ok(ValidatedChannelOwnedPath::WholeWorktree);
    }
    let trimmed = normalized.trim_start_matches("./");
    if trimmed.is_empty() {
        return Err(format!("owned_paths entry '{raw}' is empty"));
    }
    if trimmed == "**" || trimmed == "." {
        return Ok(ValidatedChannelOwnedPath::WholeWorktree);
    }
    let candidate = if trimmed.ends_with('/') {
        format!("{trimmed}**")
    } else {
        trimmed.to_owned()
    };
    orbyn_contracts::CrewPathPattern::new(candidate)
        .map(ValidatedChannelOwnedPath::Pattern)
        .map_err(|why| {
            format!(
                "owned_paths entry '{raw}' is invalid ({why}); use exact relative paths, \
                 directory prefixes ending in `/` or `/**`, or `**` for the whole worktree \
                 (single-`*` globs such as `src/*.rs` are not supported)"
            )
        })
}

/// Parsed write lease for an active `crew_delegate` channel bot.
enum ChannelWriteLease {
    /// No `owned_paths` were supplied; writes stay subject to policy / person.
    Unscoped,
    /// Whole-worktree grant (`"**"` or `"."`), e.g. a nested repo delegation for `repo/<slug>`.
    WholeWorktree,
    /// One or more validated path patterns inside the worktree.
    Patterns(Vec<orbyn_contracts::CrewPathPattern>),
    /// Non-empty `owned_paths` contained an unparseable pattern; fail closed on writes.
    Invalid,
}

/// Describe file targets only; command summaries and tool input can contain secrets.
fn channel_write_denial(prefix: &str, ask: &ActionAsk, grants: &[String]) -> String {
    let targets = if ask.paths.is_empty() {
        std::slice::from_ref(&ask.target)
    } else {
        ask.paths.as_slice()
    };
    let display = |values: &[String]| {
        let mut text = String::new();
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                text.push_str(", ");
            }
            for c in value.chars() {
                if c.is_control() {
                    text.extend(c.escape_default());
                } else {
                    text.push(c);
                }
            }
        }
        text
    };
    format!(
        "{prefix} Write targets: {}; lease: {}.",
        display(targets),
        display(grants)
    )
}

/// Parses `owned_paths` strings from a channel bot delegation into a [`ChannelWriteLease`].
fn parse_channel_write_lease(owned_paths: &[String]) -> ChannelWriteLease {
    if owned_paths.is_empty() {
        return ChannelWriteLease::Unscoped;
    }
    let mut patterns = Vec::new();
    let mut whole_worktree = false;
    for raw in owned_paths {
        match validate_channel_owned_path(raw) {
            Ok(ValidatedChannelOwnedPath::WholeWorktree) => whole_worktree = true,
            Ok(ValidatedChannelOwnedPath::Pattern(pattern)) => patterns.push(pattern),
            Err(_) => return ChannelWriteLease::Invalid,
        }
    }
    if whole_worktree {
        ChannelWriteLease::WholeWorktree
    } else if patterns.is_empty() {
        ChannelWriteLease::Invalid
    } else {
        ChannelWriteLease::Patterns(patterns)
    }
}

/// True for `.env` / `.env.*` filenames that a channel bot must never auto-approve without human review.
fn is_env_file_path(path: &str) -> bool {
    let normalized = path.trim().replace('\\', "/");
    let name = normalized
        .rsplit('/')
        .next()
        .unwrap_or(&normalized)
        .to_ascii_lowercase();
    name == ".env" || name.starts_with(".env.")
}

/// Manifests, lockfiles, scripts, and check-runner configuration files that a `WholeWorktree`
/// grant must route through `tier()` rather than auto-approving via its whole-worktree shortcut.
fn is_sensitive_whole_worktree_path(path: &str, check_commands: &[String]) -> bool {
    const MANIFESTS_AND_LOCKFILES: [&str; 31] = [
        "cargo.toml",
        "cargo.lock",
        "package.json",
        "package-lock.json",
        "pnpm-lock.yaml",
        "pnpm-workspace.yaml",
        "yarn.lock",
        "bun.lock",
        "bun.lockb",
        "go.mod",
        "go.sum",
        "go.work",
        "pyproject.toml",
        "poetry.lock",
        "uv.lock",
        "pipfile",
        "pipfile.lock",
        "setup.py",
        "setup.cfg",
        "gemfile",
        "gemfile.lock",
        "composer.json",
        "composer.lock",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "settings.gradle",
        "settings.gradle.kts",
        "package.swift",
        "build.rs",
        "rust-toolchain.toml",
    ];
    const SCRIPT_NAMES: [&str; 8] = [
        "makefile",
        "gnumakefile",
        "justfile",
        ".justfile",
        "dockerfile",
        ".npmrc",
        ".yarnrc.yml",
        ".pypirc",
    ];
    const SCRIPT_EXTENSIONS: [&str; 7] = [".sh", ".bash", ".zsh", ".ps1", ".bat", ".cmd", ".mk"];

    let normalized = path.trim().replace('\\', "/");
    let rel = normalized.trim_start_matches("./");
    let lower = rel.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    if MANIFESTS_AND_LOCKFILES.contains(&base)
        || SCRIPT_NAMES.contains(&base)
        || SCRIPT_EXTENSIONS.iter().any(|ext| base.ends_with(ext))
        || (base.starts_with("requirements") && base.ends_with(".txt"))
        || lower.ends_with("/.cargo/config.toml")
        || lower == ".cargo/config.toml"
        || lower.ends_with("/.cargo/config")
        || lower == ".cargo/config"
    {
        return true;
    }
    if super::merge::check_words(check_commands)
        .iter()
        .any(|word| rel == word || rel.ends_with(&format!("/{word}")))
    {
        return true;
    }
    false
}

/// Returns true only when every write target in `ask` resolves inside `worktree`.
fn channel_write_in_worktree(ask: &ActionAsk, worktree: &Path, lease_base: &Path) -> bool {
    let targets: Vec<&str> = if ask.paths.is_empty() {
        vec![ask.target.as_str()]
    } else {
        ask.paths.iter().map(String::as_str).collect()
    };
    if targets.is_empty() {
        return false;
    }
    let root = crate::util::canonicalize(worktree).unwrap_or_else(|_| worktree.to_path_buf());
    for raw in targets {
        let candidate = if Path::new(raw).is_absolute() {
            PathBuf::from(raw)
        } else {
            lease_base.join(raw)
        };
        let Some(resolved) = crate::governance::approvals::resolve_existing(&candidate) else {
            return false;
        };
        if !resolved.starts_with(&root) {
            return false;
        }
    }
    true
}

/// Returns true only when every write target in `ask` resolves inside `worktree` and is covered
/// by at least one pattern in `grants`.
fn channel_write_in_lease(
    ask: &ActionAsk,
    worktree: &Path,
    lease_base: &Path,
    grants: &[orbyn_contracts::CrewPathPattern],
) -> bool {
    let targets: Vec<&str> = if ask.paths.is_empty() {
        vec![ask.target.as_str()]
    } else {
        ask.paths.iter().map(String::as_str).collect()
    };
    if targets.is_empty() {
        return false;
    }
    let root = crate::util::canonicalize(worktree).unwrap_or_else(|_| worktree.to_path_buf());
    for raw in targets {
        let candidate = if Path::new(raw).is_absolute() {
            PathBuf::from(raw)
        } else {
            lease_base.join(raw)
        };
        let Some(resolved) = crate::governance::approvals::resolve_existing(&candidate) else {
            return false;
        };
        let Ok(rel) = resolved.strip_prefix(&root) else {
            return false;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if !grants
            .iter()
            .any(|pattern| crate::crew::checks::covers(pattern, &rel_str))
        {
            return false;
        }
    }
    true
}

fn is_exempt_mcp_or_crew_tool(tool: &str) -> bool {
    let lower = tool.trim().to_ascii_lowercase();
    lower.starts_with("mcp__")
        || lower.starts_with("orbyn_")
        || lower.starts_with("crew_")
        || is_sem_read_tool(&lower)
        || lower.contains("crew_delegate")
}

/// Inspects an `ActionAsk` (both MCP/Claude `detail["tool"]` and ACP `detail["toolCall"]` /
/// `rawInput` / `_meta` shapes) and returns the matched internal subagent tool label when
/// the ask invokes an engine's built-in subagent primitive rather than an Orbyn MCP / Crew tool.
fn detect_internal_subagent_tool(ask: &ActionAsk) -> Option<String> {
    let explicit_names = [
        ask.detail.get("tool").and_then(Value::as_str),
        ask.detail.pointer("/toolCall/name").and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/toolName")
            .and_then(Value::as_str),
        ask.detail.pointer("/toolCall/tool").and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/title")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/rawInput/variant")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/rawInput/tool")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/rawInput/tool_name")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/rawInput/toolName")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/_meta/tool")
            .and_then(Value::as_str),
        ask.detail
            .pointer("/toolCall/_meta/toolName")
            .and_then(Value::as_str),
        Some(ask.target.as_str()),
    ];
    if explicit_names
        .iter()
        .flatten()
        .any(|name| is_exempt_mcp_or_crew_tool(name))
    {
        return None;
    }
    for candidate in explicit_names.into_iter().flatten() {
        if is_internal_subagent_tool(candidate) {
            return Some(candidate.trim().to_owned());
        }
    }
    if let Some(id) = ask
        .detail
        .pointer("/toolCall/toolCallId")
        .and_then(Value::as_str)
    {
        let lower = id.trim().to_ascii_lowercase();
        if lower.starts_with("invoke_subagent")
            || lower.starts_with("subagent_")
            || lower.starts_with("spawn_agent_")
            || lower.starts_with("define_subagent_")
        {
            let label = ask
                .detail
                .pointer("/toolCall/title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("subagent");
            return Some(label.to_owned());
        }
    }
    let meta_kind = ask
        .detail
        .pointer("/toolCall/_meta/kiro/kind")
        .or_else(|| ask.detail.pointer("/toolCall/_meta/kind"))
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    if matches!(
        meta_kind.as_deref(),
        Some("agent-subtask" | "subagent" | "task")
    ) {
        let label = ask
            .detail
            .pointer("/toolCall/title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("subagent");
        return Some(label.to_owned());
    }
    if let Some(input) = ask
        .detail
        .pointer("/toolCall/rawInput")
        .or_else(|| ask.detail.get("input"))
        .and_then(Value::as_object)
    {
        for key in ["subagent_type", "subagentType", "agent_type", "agentType"] {
            if let Some(kind) = input
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(format!("subagent ({kind})"));
            }
        }
        if let Some(subagent) = input.get("subagent")
            && (subagent.as_bool() == Some(true)
                || subagent
                    .as_str()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty()))
        {
            let label = subagent
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("subagent");
            return Some(label.to_owned());
        }
        if let Some(agent) = input
            .get("agent")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let has_task_payload = ["prompt", "description", "task", "instructions"]
                .iter()
                .any(|k| {
                    input
                        .get(*k)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty())
                });
            let lower = agent.to_ascii_lowercase();
            if has_task_payload
                || lower == "explore"
                || lower == "general"
                || lower.starts_with("orbyn-")
                || is_internal_subagent_tool(agent)
            {
                return Some(format!("subagent ({agent})"));
            }
        }
    }
    None
}

/// Returns true when `tool` names an engine's built-in internal subagent primitive rather than
/// an Orbyn MCP / Crew delegation tool. Also handles descriptive ACP `toolCall.title` strings
/// such as `"Task: audit skills"` or `"subagent (explore)"` by inspecting the leading token.
fn is_internal_subagent_tool(tool: &str) -> bool {
    let trimmed = tool.trim();
    if trimmed.is_empty() || is_exempt_mcp_or_crew_tool(trimmed) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let head = lower
        .split(|c: char| c.is_whitespace() || matches!(c, ':' | '(' | '[' | '/'))
        .next()
        .unwrap_or("");
    matches!(
        head,
        "subagent"
            | "sub-agent"
            | "agent"
            | "task"
            | "explore"
            | "define_subagent"
            | "definesubagent"
            | "spawn_agent"
            | "spawnagent"
            | "delegate_task"
            | "delegatetask"
            | "runsubagent"
            | "run_subagent"
            | "invoke_subagent"
            | "invokesubagent"
            | "dispatch_agent"
            | "dispatchagent"
            | "create_subagent"
            | "createsubagent"
    )
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use orbyn_contracts::{ActionKind, PermissionMode};
    use serde_json::json;

    use super::*;
    use crate::CoreConfig;
    use crate::governance::approvals::{ActionAsk, Review, RunScope, WriteScope};
    use crate::store::NewProject;
    use crate::testing::TempDir;
    use crate::tools::mcp::classify_tool;

    fn test_core(dir: &TempDir) -> Arc<Core> {
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        Arc::new(Core::open(config).unwrap())
    }

    fn scope(thread_id: &str, project_id: &str, mode: PermissionMode, worktree: &Path) -> RunScope {
        RunScope {
            run_id: "run-1".into(),
            thread_id: thread_id.to_owned(),
            project_id: project_id.to_owned(),
            engine: "codex".into(),
            family: "codex".into(),
            write_scope: Some(WriteScope {
                checkout: worktree.to_path_buf(),
                engine_cwd: worktree.to_path_buf(),
                excluded: Vec::new(),
                data_dir: None,
            }),
            mode,
        }
    }

    fn command_ask(cmd: &str) -> ActionAsk {
        ActionAsk {
            kind: ActionKind::Command,
            target: cmd.to_owned(),
            summary: format!("Run {cmd}"),
            detail: json!({ "command": cmd }),
            paths: Vec::new(),
        }
    }

    #[test]
    fn channel_write_denial_reports_targets_and_grants_without_command_text() {
        let mut ask = ActionAsk {
            kind: ActionKind::FileChange,
            target: "edit with private arguments".into(),
            summary: "private summary".into(),
            detail: json!({ "command": "private command" }),
            paths: vec!["src/ok.rs".into(), "../outside.rs".into()],
        };
        let denial = channel_write_denial("denied", &ask, &["**".into()]);
        assert!(denial.contains("../outside.rs"));
        assert!(denial.contains("src/ok.rs"));
        assert!(denial.contains("**"));
        assert!(!denial.contains("private"));
        ask.paths.clear();
        ask.target = "C:\\work\\my file\n.txt".into();
        let denial = channel_write_denial("denied", &ask, &["src/**".into()]);
        assert!(denial.contains("C:\\work\\my file\\n.txt"));
    }

    #[tokio::test]
    async fn channel_bot_auto_approves_safe_read_only_commands_and_passes_unsafe() {
        let dir = TempDir::new();
        let core = test_core(&dir);
        let worktree = dir.path().join("repo");
        std::fs::create_dir_all(&worktree).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: worktree.to_string_lossy().as_ref(),
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.persistent_child.insert(
                ("parent-1".to_owned(), "builder".to_owned()),
                "bot-child-1".to_owned(),
            );
        }

        let bot_supervised = scope(
            "bot-child-1",
            &project.id,
            PermissionMode::Supervised,
            &worktree,
        );
        let safe_cmd = "pwd && ls -la && git status --short --branch | head -50";
        assert_eq!(
            core.crew_review_action(&bot_supervised, &command_ask(safe_cmd))
                .await,
            Review::Approved
        );
        let opencode_safe = classify_tool("shell", &json!({ "resources": [safe_cmd] }));
        assert_eq!(
            core.crew_review_action(&bot_supervised, &opencode_safe)
                .await,
            Review::Approved
        );

        let unsafe_cmds = [
            "pwd && rm -rf tmp",
            "git status > out.txt",
            "cat /etc/passwd",
            "cat ../outside",
            "curl https://example.com",
            "echo $(rm -rf .)",
        ];
        for cmd in unsafe_cmds {
            assert_eq!(
                core.crew_review_action(&bot_supervised, &command_ask(cmd))
                    .await,
                Review::Pass,
                "expected Pass for unsafe command: {cmd}"
            );
        }

        let multi_resource = classify_tool("shell", &json!({ "resources": ["ls", "rm -rf ."] }));
        assert_eq!(
            core.crew_review_action(&bot_supervised, &multi_resource)
                .await,
            Review::Pass
        );

        let file_change = ActionAsk {
            kind: ActionKind::FileChange,
            target: "README.md".into(),
            summary: "Edit README.md".into(),
            detail: json!({}),
            paths: vec!["README.md".into()],
        };
        assert_eq!(
            core.crew_review_action(&bot_supervised, &file_change).await,
            Review::Pass
        );

        let regular_thread = scope(
            "regular-1",
            &project.id,
            PermissionMode::Supervised,
            &worktree,
        );
        assert_eq!(
            core.crew_review_action(&regular_thread, &command_ask("pwd && ls -la"))
                .await,
            Review::Pass
        );

        let bot_full_access = scope(
            "bot-child-1",
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        assert_eq!(
            core.crew_review_action(&bot_full_access, &command_ask("pwd && ls -la"))
                .await,
            Review::Pass
        );

        core.set_crew_autopilot_mode(&ModeScope::Repo(project.id.clone()), Mode::Off)
            .unwrap();
        assert_eq!(
            core.crew_review_action(&bot_supervised, &command_ask(safe_cmd))
                .await,
            Review::Pass
        );
        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn team_mode_chief_of_staff_denies_internal_subagent_tools_even_in_full_access() {
        use crate::store::{NewProject, NewThread};
        use orbyn_contracts::{
            BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
            ProjectCrewProfile, ProjectCrewProfileState,
        };

        let dir = TempDir::new();
        let worktree = dir.path().join("repo");
        std::fs::create_dir_all(&worktree).unwrap();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        let core = Arc::new(Core::open(config).unwrap());
        let project = core
            .store
            .add_project(NewProject {
                path: worktree.to_string_lossy().as_ref(),
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "opencode".into(),
                cwd: worktree.to_string_lossy().into_owned(),
                worktree: None,
                model: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let parent_full = scope(
            &parent.id,
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        let subagent_ask = classify_tool("subagent", &json!({ "agent": "orbyn-scout" }));

        // 1. Unconfigured profile: internal subagent tool passes.
        assert_eq!(
            core.crew_review_action(&parent_full, &subagent_ask).await,
            Review::Pass
        );

        // 2. Ready Team profile with enabled Crew bots: internal subagents across engines are denied.
        let mut profile = ProjectCrewProfile {
            project_id: project.id.clone(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: Some(CrewThreadMode::Team),
            work_mode: CrewWorkMode::Isolated,
            max_parallel_bots: 2,
            turn_budget: 20,
            cleanup_worktrees: true,
            max_depth: 1,
            checks: Vec::new(),
            detected_stack: Vec::new(),
            roster: vec![
                CrewBotConfig {
                    id: "chief".into(),
                    name: "Chief of Staff".into(),
                    role: CrewBotRole::Architect,
                    face_shape: BotFaceShape::Diamond,
                    face_color: "#F59E0B".into(),
                    provider: "opencode".into(),
                    model: "default".into(),
                    effort: BotEffort::High,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
                CrewBotConfig {
                    id: "build".into(),
                    name: "Builder".into(),
                    role: CrewBotRole::Builder,
                    face_shape: BotFaceShape::Squircle,
                    face_color: "#4F8EF7".into(),
                    provider: "opencode".into(),
                    model: "default".into(),
                    effort: BotEffort::Medium,
                    worktree_isolated: true,
                    enabled: true,
                    skill_profile: None,
                },
                CrewBotConfig {
                    id: "review".into(),
                    name: "Reviewer".into(),
                    role: CrewBotRole::Reviewer,
                    face_shape: BotFaceShape::Squircle,
                    face_color: "#22C55E".into(),
                    provider: "codex".into(),
                    model: "default".into(),
                    effort: BotEffort::High,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
            ],
            updated_at: None,
        };
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();

        for tool in [
            "subagent",
            "Sub-agent: general-task-execution",
            "Agent",
            "Task",
            "explore",
            "Explore: find auth routes",
            "define_subagent",
            "defineSubagent",
            "spawn_agent",
            "spawnAgent",
            "delegate_task",
            "runSubagent",
            "invoke_subagent",
            "Task: audit skills",
            "subagent (explore)",
        ] {
            let ask = classify_tool(tool, &json!({ "prompt": "audit" }));
            let review = core.crew_review_action(&parent_full, &ask).await;
            match review {
                Review::Deny(reason) => {
                    assert!(
                        reason.contains("crew_delegate")
                            && reason.contains("build")
                            && reason.contains("review")
                            && !reason.contains("chief"),
                        "denial for {tool} must point to crew_delegate and list specialist bots without chief: {reason}"
                    );
                }
                other => panic!("expected Deny for {tool} in Team mode, got {other:?}"),
            }
        }

        // ACP permission_action shapes: Tool and Network (`kind: "search"`), plus descriptive titles
        // whose `toolCall` / `rawInput` / `_meta` identify an internal subagent.
        for acp_ask in [
            ActionAsk {
                kind: ActionKind::Tool,
                target: "Task: inspect repository".into(),
                summary: "Use Task: inspect repository".into(),
                detail: json!({ "toolCall": { "title": "Task: inspect repository" } }),
                paths: Vec::new(),
            },
            ActionAsk {
                kind: ActionKind::Network,
                target: "Explore: map sidebar modules".into(),
                summary: "Explore: map sidebar modules".into(),
                detail: json!({
                    "toolCall": {
                        "kind": "search",
                        "title": "Explore: map sidebar modules",
                        "rawInput": { "prompt": "map sidebar modules" }
                    }
                }),
                paths: Vec::new(),
            },
            ActionAsk {
                kind: ActionKind::Network,
                target: "Inspect sidebar state".into(),
                summary: "Inspect sidebar state".into(),
                detail: json!({
                    "toolCall": {
                        "kind": "search",
                        "title": "Inspect sidebar state",
                        "rawInput": { "subagent_type": "explore", "prompt": "check sidebar" }
                    }
                }),
                paths: Vec::new(),
            },
            ActionAsk {
                kind: ActionKind::Tool,
                target: "Audit auth redirects".into(),
                summary: "Audit auth redirects".into(),
                detail: json!({
                    "toolCall": {
                        "title": "Audit auth redirects",
                        "rawInput": { "agent": "orbyn-scout", "prompt": "audit auth redirects" }
                    }
                }),
                paths: Vec::new(),
            },
            ActionAsk {
                kind: ActionKind::Tool,
                target: "Run helper".into(),
                summary: "Run helper".into(),
                detail: json!({
                    "toolCall": {
                        "toolCallId": "invoke_subagent_tooluse_123",
                        "title": "Run helper",
                        "_meta": { "kiro": { "kind": "agent-subtask" } }
                    }
                }),
                paths: Vec::new(),
            },
        ] {
            assert!(
                matches!(
                    core.crew_review_action(&parent_full, &acp_ask).await,
                    Review::Deny(ref msg) if msg.contains("crew_delegate")
                ),
                "expected Deny for ACP subagent ask: {:?}",
                acp_ask.target
            );
        }

        // Normal ACP Network search/fetch tools are never mistaken for subagents.
        for allowed_network in [
            ActionAsk {
                kind: ActionKind::Network,
                target: "Search web for rust async".into(),
                summary: "Search web for rust async".into(),
                detail: json!({
                    "toolCall": {
                        "kind": "search",
                        "title": "Search web for rust async",
                        "rawInput": { "query": "rust async" }
                    }
                }),
                paths: Vec::new(),
            },
            ActionAsk {
                kind: ActionKind::Network,
                target: "Fetch https://example.com".into(),
                summary: "Fetch https://example.com".into(),
                detail: json!({
                    "toolCall": {
                        "kind": "fetch",
                        "title": "Fetch https://example.com",
                        "rawInput": { "url": "https://example.com" }
                    }
                }),
                paths: Vec::new(),
            },
        ] {
            assert_eq!(
                core.crew_review_action(&parent_full, &allowed_network)
                    .await,
                Review::Pass,
                "must not block normal network tool {}",
                allowed_network.target
            );
        }

        // 3. Normal tools, todo tools, and Orbyn/Crew MCP tools are never blocked.
        for allowed in [
            classify_tool(
                "crew_delegate",
                &json!({ "bot": "build", "prompt": "work" }),
            ),
            classify_tool(
                "mcp__orbyn_engineering__crew_delegate",
                &json!({ "bot": "build", "prompt": "work" }),
            ),
            classify_tool("TaskCreate", &json!({ "subject": "note" })),
            classify_tool("TaskUpdate", &json!({ "id": "1" })),
            classify_tool("Read", &json!({ "file_path": "README.md" })),
            classify_tool("Bash", &json!({ "command": "git status" })),
        ] {
            assert_eq!(
                core.crew_review_action(&parent_full, &allowed).await,
                Review::Pass,
                "must not block {}",
                allowed.target
            );
        }

        // 4. Child subagent thread is exempted from the Chief of Staff parent guardrail.
        let child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "child".into(),
                engine: "opencode".into(),
                cwd: worktree.to_string_lossy().into_owned(),
                worktree: None,
                model: None,
                skill_profile: None,
                parent_thread_id: Some(parent.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
        let child_scope = scope(
            &child.id,
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        assert_eq!(
            core.crew_review_action(&child_scope, &subagent_ask).await,
            Review::Pass
        );

        // 5. Non-Ready profile passes internal subagent tools.
        let mut stale = profile.clone();
        stale.state = ProjectCrewProfileState::Stale;
        core.store
            .save_project_crew_profile(&stale, "test")
            .unwrap();
        assert_eq!(
            core.crew_review_action(&parent_full, &subagent_ask).await,
            Review::Pass
        );

        // 6. Solo mode passes internal subagent tools.
        profile.default_thread_mode = Some(CrewThreadMode::Solo);
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();
        assert_eq!(
            core.crew_review_action(&parent_full, &subagent_ask).await,
            Review::Pass
        );

        // 7. Team mode with only `chief` enabled (no specialist bots) passes internal subagent tools.
        profile.default_thread_mode = Some(CrewThreadMode::Team);
        profile.roster.retain(|b| b.id == "chief");
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();
        assert_eq!(
            core.crew_review_action(&parent_full, &subagent_ask).await,
            Review::Pass
        );

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn channel_bot_autopilot_approves_in_lease_writes_and_checks_and_denies_out_of_lease_or_protected()
     {
        use crate::crew::channel_runner::ActiveChannelBotRun;
        use crate::store::NewProject;
        use orbyn_contracts::{
            BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
            DelegationOrigin, ProjectCrewProfile, ProjectCrewProfileState,
        };

        let dir = TempDir::new();
        let worktree = dir.path().join("repo");
        std::fs::create_dir_all(worktree.join("src")).unwrap();
        std::fs::create_dir_all(worktree.join("docs")).unwrap();
        std::fs::write(worktree.join("src/lib.rs"), "pub fn a() {}\n").unwrap();
        std::fs::write(worktree.join("docs/guide.md"), "# Guide\n").unwrap();
        std::fs::write(worktree.join(".env"), "SECRET=1\n").unwrap();

        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        let core = Arc::new(Core::open(config).unwrap());
        let project = core
            .store
            .add_project(NewProject {
                path: worktree.to_string_lossy().as_ref(),
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();

        let profile = ProjectCrewProfile {
            project_id: project.id.clone(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: Some(CrewThreadMode::Team),
            work_mode: CrewWorkMode::Isolated,
            max_parallel_bots: 2,
            turn_budget: 20,
            cleanup_worktrees: true,
            max_depth: 1,
            checks: vec!["cargo test -p orbyn-core".into()],
            detected_stack: Vec::new(),
            roster: vec![CrewBotConfig {
                id: "build".into(),
                name: "Builder".into(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_color: "#4F8EF7".into(),
                provider: "opencode".into(),
                model: "default".into(),
                effort: BotEffort::Medium,
                worktree_isolated: true,
                enabled: true,
                skill_profile: None,
            }],
            updated_at: None,
        };
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();

        {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child.insert(
                "bot-child-lease".to_owned(),
                ActiveChannelBotRun {
                    parent_thread_id: "parent-1".to_owned(),
                    project_id: project.id.clone(),
                    bot_id: "build".to_owned(),
                    bot_name: "Builder".to_owned(),
                    role: CrewBotRole::Builder,
                    worktree_isolated: true,
                    task_id: "task-lease-1".to_owned(),
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-1".to_owned()),
                    caller_thread_id: None,
                    worktree: Some(worktree.to_string_lossy().into_owned()),
                    owned_paths: vec!["src/**".to_owned()],
                    engine: "codex".to_owned(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 20,
                    turns_used: 1,
                    step_count: 0,
                    turn_budget_hit: false,
                },
            );
        }

        let bot_supervised = scope(
            "bot-child-lease",
            &project.id,
            PermissionMode::Supervised,
            &worktree,
        );
        let in_lease_write = ActionAsk {
            kind: ActionKind::FileChange,
            target: "src/lib.rs".into(),
            summary: "Edit src/lib.rs".into(),
            detail: json!({}),
            paths: vec!["src/lib.rs".into()],
        };
        let out_of_lease_write = ActionAsk {
            kind: ActionKind::FileChange,
            target: "docs/guide.md".into(),
            summary: "Edit docs/guide.md".into(),
            detail: json!({}),
            paths: vec!["docs/guide.md".into()],
        };
        let protected_write = ActionAsk {
            kind: ActionKind::FileChange,
            target: ".env".into(),
            summary: "Edit .env".into(),
            detail: json!({}),
            paths: vec![".env".into()],
        };

        // 1. In-lease write is auto-approved under Supervised when Autopilot is on.
        assert_eq!(
            core.crew_review_action(&bot_supervised, &in_lease_write)
                .await,
            Review::Approved
        );
        // 2. Configured project check command is auto-approved.
        assert_eq!(
            core.crew_review_action(&bot_supervised, &command_ask("cargo test -p orbyn-core"))
                .await,
            Review::Approved
        );
        // 3. Out-of-lease write is denied fail-closed.
        assert!(matches!(
            core.crew_review_action(&bot_supervised, &out_of_lease_write)
                .await,
            Review::Deny(ref msg) if msg.contains("docs/guide.md") && msg.contains("src/**") && msg.contains("write")
        ));
        // 4. Protected secret file write is denied by hard rule.
        assert!(matches!(
            core.crew_review_action(&bot_supervised, &protected_write)
                .await,
            Review::Deny(_)
        ));
        // 5. Autopilot Mode::Off falls back to Pass for in-lease writes and checks.
        core.set_crew_autopilot_mode(&ModeScope::Repo(project.id.clone()), Mode::Off)
            .unwrap();
        assert_eq!(
            core.crew_review_action(&bot_supervised, &in_lease_write)
                .await,
            Review::Pass
        );
        assert_eq!(
            core.crew_review_action(&bot_supervised, &command_ask("cargo test -p orbyn-core"))
                .await,
            Review::Pass
        );
        // Out-of-lease write stays denied even with Autopilot Off.
        assert!(matches!(
            core.crew_review_action(&bot_supervised, &out_of_lease_write)
                .await,
            Review::Deny(_)
        ));

        // 6. Whole-worktree grant ("**") auto-approves in-worktree writes when Autopilot is on,
        //    while still denying protected files.
        core.set_crew_autopilot_mode(&ModeScope::Repo(project.id.clone()), Mode::Full)
            .unwrap();
        {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child
                .get_mut("bot-child-lease")
                .unwrap()
                .owned_paths = vec!["**".to_owned()];
        }
        let crew_config_write = ActionAsk {
            kind: ActionKind::FileChange,
            target: ".orbyn/crew.json".into(),
            summary: "Edit .orbyn/crew.json".into(),
            detail: json!({}),
            paths: vec![".orbyn/crew.json".into()],
        };
        assert_eq!(
            core.crew_review_action(&bot_supervised, &out_of_lease_write)
                .await,
            Review::Approved
        );
        // A relative target can resolve outside the checkout when engine_cwd differs.
        let mut other_cwd = scope(
            "bot-child-lease",
            &project.id,
            PermissionMode::Supervised,
            &worktree,
        );
        other_cwd.write_scope.as_mut().unwrap().engine_cwd = dir.path().to_path_buf();
        let outside_write = ActionAsk {
            kind: ActionKind::FileChange,
            target: "outside file.txt".into(),
            summary: "Edit file".into(),
            detail: json!({}),
            paths: vec!["outside file.txt".into()],
        };
        assert!(matches!(
            core.crew_review_action(&other_cwd, &outside_write).await,
            Review::Deny(ref msg) if msg.contains("leased worktree")
                && msg.contains("outside file.txt") && msg.contains("**")
        ));
        // `.env` and CI workflow files always require explicit human review (`Review::Person`,
        // never silent `Review::Pass`) even under `AutoEdits` / `FullAccess`, and `.orbyn/crew.json`
        // is denied fail-closed by hard rule N7.
        assert_eq!(
            core.crew_review_action(&bot_supervised, &protected_write)
                .await,
            Review::Person
        );
        assert!(matches!(
            core.crew_review_action(&bot_supervised, &crew_config_write)
                .await,
            Review::Deny(ref msg) if msg.contains("N7")
        ));

        // 7. Unparseable owned_paths fail closed on FileChange even in FullAccess.
        {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child
                .get_mut("bot-child-lease")
                .unwrap()
                .owned_paths = vec!["src/*.rs".to_owned()];
        }
        let bot_full = scope(
            "bot-child-lease",
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        assert!(matches!(
            core.crew_review_action(&bot_full, &in_lease_write).await,
            Review::Deny(_)
        ));

        // 8. Hard-rule command (e.g., force-push main) is denied even in FullAccess.
        assert!(matches!(
            core.crew_review_action(&bot_full, &command_ask("git push --force origin main"))
                .await,
            Review::Deny(_)
        ));

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn channel_bot_autopilot_enforces_sensitive_whole_worktree_readonly_roles_and_depth_subagents()
     {
        use crate::crew::channel_runner::ActiveChannelBotRun;
        use crate::store::NewProject;
        use orbyn_contracts::{
            BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
            DelegationOrigin, ProjectCrewProfile, ProjectCrewProfileState,
        };

        let dir = TempDir::new();
        let worktree = dir.path().join("repo");
        std::fs::create_dir_all(worktree.join(".github/workflows")).unwrap();
        std::fs::create_dir_all(worktree.join("src")).unwrap();
        std::fs::create_dir_all(worktree.join("scripts")).unwrap();
        std::fs::write(worktree.join(".env"), "SECRET=1\n").unwrap();
        std::fs::write(worktree.join(".github/workflows/ci.yml"), "name: CI\n").unwrap();
        std::fs::write(worktree.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        std::fs::write(worktree.join("scripts/deploy.sh"), "#!/bin/sh\n").unwrap();
        std::fs::write(worktree.join("src/lib.rs"), "pub fn x() {}\n").unwrap();

        let core = test_core(&dir);
        let project = core
            .store
            .add_project(NewProject {
                path: worktree.to_string_lossy().as_ref(),
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let profile = ProjectCrewProfile {
            project_id: project.id.clone(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: Some(CrewThreadMode::Team),
            work_mode: CrewWorkMode::Isolated,
            max_parallel_bots: 4,
            turn_budget: 20,
            cleanup_worktrees: true,
            max_depth: 1,
            checks: vec!["cargo test".into()],
            detected_stack: Vec::new(),
            roster: vec![
                CrewBotConfig {
                    id: "build".into(),
                    name: "Builder".into(),
                    role: CrewBotRole::Builder,
                    face_shape: BotFaceShape::Squircle,
                    face_color: "#4F8EF7".into(),
                    provider: "codex".into(),
                    model: "default".into(),
                    effort: BotEffort::High,
                    worktree_isolated: true,
                    enabled: true,
                    skill_profile: None,
                },
                CrewBotConfig {
                    id: "review".into(),
                    name: "Reviewer".into(),
                    role: CrewBotRole::Reviewer,
                    face_shape: BotFaceShape::Hex,
                    face_color: "#22C55E".into(),
                    provider: "claude".into(),
                    model: "default".into(),
                    effort: BotEffort::High,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
                CrewBotConfig {
                    id: "research".into(),
                    name: "Researcher".into(),
                    role: CrewBotRole::Researcher,
                    face_shape: BotFaceShape::Circle,
                    face_color: "#A855F7".into(),
                    provider: "claude".into(),
                    model: "default".into(),
                    effort: BotEffort::Medium,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
            ],
            updated_at: None,
        };
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();

        {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child.insert(
                "bot-builder".to_owned(),
                ActiveChannelBotRun {
                    parent_thread_id: "parent-1".to_owned(),
                    project_id: project.id.clone(),
                    bot_id: "build".to_owned(),
                    bot_name: "Builder".to_owned(),
                    role: CrewBotRole::Builder,
                    worktree_isolated: false,
                    task_id: "task-b".to_owned(),
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-1".to_owned()),
                    caller_thread_id: None,
                    worktree: Some(worktree.to_string_lossy().into_owned()),
                    owned_paths: vec!["**".to_owned()],
                    engine: "codex".to_owned(),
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
                "bot-reviewer".to_owned(),
                ActiveChannelBotRun {
                    parent_thread_id: "parent-1".to_owned(),
                    project_id: project.id.clone(),
                    bot_id: "review".to_owned(),
                    bot_name: "Reviewer".to_owned(),
                    role: CrewBotRole::Reviewer,
                    worktree_isolated: false,
                    task_id: "task-r".to_owned(),
                    depth: 1,
                    origin: DelegationOrigin::Bot {
                        bot_id: "build".to_owned(),
                    },
                    batch_run_id: Some("run-b".to_owned()),
                    caller_thread_id: Some("bot-builder".to_owned()),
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
            // Persistent-only Researcher (not currently in active_by_child) still resolves its role.
            reg.persistent_child.insert(
                ("parent-1".to_owned(), "research".to_owned()),
                "bot-researcher-persistent".to_owned(),
            );
        }

        let env_write = ActionAsk {
            kind: ActionKind::FileChange,
            target: worktree.join(".env").to_string_lossy().into_owned(),
            summary: "Edit .env".into(),
            detail: json!({}),
            paths: vec![worktree.join(".env").to_string_lossy().into_owned()],
        };
        let ci_write = ActionAsk {
            kind: ActionKind::FileChange,
            target: worktree
                .join(".github/workflows/ci.yml")
                .to_string_lossy()
                .into_owned(),
            summary: "Edit CI workflow".into(),
            detail: json!({}),
            paths: vec![
                worktree
                    .join(".github/workflows/ci.yml")
                    .to_string_lossy()
                    .into_owned(),
            ],
        };
        let manifest_write = ActionAsk {
            kind: ActionKind::FileChange,
            target: "Cargo.toml".into(),
            summary: "Edit Cargo.toml".into(),
            detail: json!({}),
            paths: vec!["Cargo.toml".into()],
        };
        let script_write = ActionAsk {
            kind: ActionKind::FileChange,
            target: "scripts/deploy.sh".into(),
            summary: "Edit scripts/deploy.sh".into(),
            detail: json!({}),
            paths: vec!["scripts/deploy.sh".into()],
        };
        let src_write = ActionAsk {
            kind: ActionKind::FileChange,
            target: "src/lib.rs".into(),
            summary: "Edit src/lib.rs".into(),
            detail: json!({}),
            paths: vec!["src/lib.rs".into()],
        };

        // 1. WholeWorktree (**) returns Review::Person (never Review::Pass) on .env & CI across
        //    Supervised, AutoEdits, and FullAccess.
        for mode in [
            PermissionMode::Supervised,
            PermissionMode::AutoEdits,
            PermissionMode::FullAccess,
        ] {
            let s = scope("bot-builder", &project.id, mode, &worktree);
            assert_eq!(
                core.crew_review_action(&s, &env_write).await,
                Review::Person,
                "expected Review::Person for .env in {mode:?}"
            );
            assert_eq!(
                core.crew_review_action(&s, &ci_write).await,
                Review::Person,
                "expected Review::Person for CI workflow in {mode:?}"
            );
        }

        // 2. WholeWorktree routes sensitive manifests/scripts through tier() instead of silent
        //    Review::Approved under Supervised, while ordinary source edits still auto-approve.
        let builder_sup = scope(
            "bot-builder",
            &project.id,
            PermissionMode::Supervised,
            &worktree,
        );
        assert_eq!(
            core.crew_review_action(&builder_sup, &manifest_write).await,
            Review::Pass
        );
        assert_eq!(
            core.crew_review_action(&builder_sup, &script_write).await,
            Review::Pass
        );
        assert_eq!(
            core.crew_review_action(&builder_sup, &src_write).await,
            Review::Approved
        );

        // 3. Read-only roles (Reviewer active & Researcher persistent) deny FileChange even in
        //    AutoEdits and FullAccess.
        for bot_thread in ["bot-reviewer", "bot-researcher-persistent"] {
            for mode in [
                PermissionMode::Supervised,
                PermissionMode::AutoEdits,
                PermissionMode::FullAccess,
            ] {
                let s = scope(bot_thread, &project.id, mode, &worktree);
                assert!(
                    matches!(
                        core.crew_review_action(&s, &src_write).await,
                        Review::Deny(ref msg) if msg.contains("Read-only")
                    ),
                    "expected read-only FileChange denial for {bot_thread} in {mode:?}"
                );
            }
        }

        // 4. StrictDepthOne: built-in engine subagent tools are denied on depth=0, depth=1, and
        //    persistent channel bots even under FullAccess and Mode::Off.
        core.set_crew_autopilot_mode(&ModeScope::Repo(project.id.clone()), Mode::Off)
            .unwrap();
        for bot_thread in ["bot-builder", "bot-reviewer", "bot-researcher-persistent"] {
            let s = scope(
                bot_thread,
                &project.id,
                PermissionMode::FullAccess,
                &worktree,
            );
            for tool in ["subagent", "Agent", "Task", "spawn_agent", "runSubagent"] {
                let ask = classify_tool(tool, &json!({ "prompt": "recurse" }));
                assert!(
                    matches!(
                        core.crew_review_action(&s, &ask).await,
                        Review::Deny(ref msg) if msg.contains("StrictDepthOne")
                    ),
                    "expected StrictDepthOne denial for {tool} on {bot_thread}"
                );
            }
        }

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn team_mode_chief_of_staff_enforces_small_edit_cap_with_solo_and_no_builder_fallbacks() {
        use crate::store::{NewProject, NewThread};
        use orbyn_contracts::{
            BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
            ProjectCrewProfile, ProjectCrewProfileState,
        };

        let dir = TempDir::new();
        let worktree = dir.path().join("repo");
        std::fs::create_dir_all(worktree.join("src")).unwrap();
        for f in ["a.rs", "b.rs", "c.rs", "d.rs"] {
            std::fs::write(worktree.join("src").join(f), "// file\n").unwrap();
        }
        let core = test_core(&dir);
        let project = core
            .store
            .add_project(NewProject {
                path: worktree.to_string_lossy().as_ref(),
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "codex".into(),
                cwd: worktree.to_string_lossy().into_owned(),
                worktree: None,
                model: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let builder = CrewBotConfig {
            id: "build".into(),
            name: "Builder".into(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_color: "#4F8EF7".into(),
            provider: "codex".into(),
            model: "default".into(),
            effort: BotEffort::High,
            worktree_isolated: true,
            enabled: true,
            skill_profile: None,
        };
        let reviewer = CrewBotConfig {
            id: "review".into(),
            name: "Reviewer".into(),
            role: CrewBotRole::Reviewer,
            face_shape: BotFaceShape::Hex,
            face_color: "#22C55E".into(),
            provider: "claude".into(),
            model: "default".into(),
            effort: BotEffort::High,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        };
        let mut profile = ProjectCrewProfile {
            project_id: project.id.clone(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: Some(CrewThreadMode::Team),
            work_mode: CrewWorkMode::Isolated,
            max_parallel_bots: 2,
            turn_budget: 20,
            cleanup_worktrees: true,
            max_depth: 1,
            checks: Vec::new(),
            detected_stack: Vec::new(),
            roster: vec![builder.clone(), reviewer.clone()],
            updated_at: None,
        };
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();

        let file_ask = |rel: &str| ActionAsk {
            kind: ActionKind::FileChange,
            target: rel.to_owned(),
            summary: format!("Edit {rel}"),
            detail: json!({}),
            paths: vec![rel.to_owned()],
        };

        // 1. Ready Team mode + enabled Builder: up to 2 distinct files pass, 3rd file is denied.
        let mut run1 = scope(
            &parent.id,
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        run1.run_id = "run-cos-1".into();
        assert_eq!(
            core.crew_review_action(&run1, &file_ask("src/a.rs")).await,
            Review::Pass
        );
        // Re-editing file 1 stays within 2 distinct files.
        assert_eq!(
            core.crew_review_action(&run1, &file_ask("src/a.rs")).await,
            Review::Pass
        );
        assert_eq!(
            core.crew_review_action(&run1, &file_ask("src/b.rs")).await,
            Review::Pass
        );
        // 3rd distinct file is denied with structured guidance naming crew_delegate & Builder.
        assert!(matches!(
            core.crew_review_action(&run1, &file_ask("src/c.rs")).await,
            Review::Deny(ref msg)
                if msg.contains("crew_delegate") && msg.contains("build") && msg.contains("Solo")
        ));
        // Shell redirect write to 3rd file is also denied, while coordinator git commands pass.
        assert!(matches!(
            core.crew_review_action(&run1, &command_ask("echo hi > src/c.rs"))
                .await,
            Review::Deny(ref msg) if msg.contains("crew_delegate")
        ));
        assert_eq!(
            core.crew_review_action(&run1, &command_ask("git status --short"))
                .await,
            Review::Pass
        );
        assert!(matches!(
            core.crew_review_action(&run1, &command_ask("git apply fix.patch"))
                .await,
            Review::Deny(ref msg) if msg.contains("crew_delegate")
        ));

        // 2. Releasing a denied provisional reservation frees its slot for a subsequent edit.
        let mut run2 = scope(
            &parent.id,
            &project.id,
            PermissionMode::Supervised,
            &worktree,
        );
        run2.run_id = "run-cos-2".into();
        assert_eq!(
            core.crew_review_action(&run2, &file_ask("src/a.rs")).await,
            Review::Pass
        );
        core.release_chief_of_staff_write_reservation(&run2, &file_ask("src/a.rs"));
        assert_eq!(
            core.crew_review_action(&run2, &file_ask("src/b.rs")).await,
            Review::Pass
        );
        assert_eq!(
            core.crew_review_action(&run2, &file_ask("src/c.rs")).await,
            Review::Pass
        );
        assert!(matches!(
            core.crew_review_action(&run2, &file_ask("src/d.rs")).await,
            Review::Deny(_)
        ));

        // 3. Single multi-file FileChange touching 3 files at once is denied immediately.
        let mut run3 = scope(
            &parent.id,
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        run3.run_id = "run-cos-3".into();
        let batch_ask = ActionAsk {
            kind: ActionKind::FileChange,
            target: "src/a.rs".into(),
            summary: "Edit 3 files".into(),
            detail: json!({}),
            paths: vec!["src/a.rs".into(), "src/b.rs".into(), "src/c.rs".into()],
        };
        assert!(matches!(
            core.crew_review_action(&run3, &batch_ask).await,
            Review::Deny(ref msg) if msg.contains("crew_delegate")
        ));

        // 4. No-Builder fallback: when only read-only bots (Reviewer) are enabled, CoS is NOT blocked.
        let mut no_builder = profile.clone();
        no_builder.roster = vec![reviewer];
        core.store
            .save_project_crew_profile(&no_builder, "test")
            .unwrap();
        assert_eq!(
            core.crew_review_action(&run3, &batch_ask).await,
            Review::Pass
        );

        // 5. Solo-mode passthrough: even with Builder enabled, Solo mode allows direct multi-file edits.
        profile.default_thread_mode = Some(CrewThreadMode::Solo);
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();
        assert_eq!(
            core.crew_review_action(&run3, &batch_ask).await,
            Review::Pass
        );

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn approval_gate_holds_env_and_ci_under_full_access_and_releases_denied_cos_reservations()
    {
        use crate::crew::channel_runner::ActiveChannelBotRun;
        use crate::store::{NewProject, NewThread};
        use orbyn_contracts::{
            BotEffort, BotFaceShape, CreatePolicyRule, CrewBotConfig, CrewBotRole, CrewThreadMode,
            CrewWorkMode, DelegationOrigin, PolicyEffect, ProjectCrewProfile,
            ProjectCrewProfileState,
        };
        use std::time::Duration;

        let dir = TempDir::new();
        let worktree = dir.path().join("repo");
        std::fs::create_dir_all(worktree.join(".github/workflows")).unwrap();
        std::fs::create_dir_all(worktree.join("src")).unwrap();
        std::fs::write(worktree.join(".env"), "SECRET=1\n").unwrap();
        std::fs::write(worktree.join(".github/workflows/ci.yml"), "name: CI\n").unwrap();
        for f in ["a.rs", "b.rs", "c.rs"] {
            std::fs::write(worktree.join("src").join(f), "// ok\n").unwrap();
        }

        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.approval_timeout = Duration::from_millis(80);
        let core = Arc::new(Core::open(config).unwrap());
        core.gate
            .bind_review(Arc::new(crate::crew::GateReview(Arc::downgrade(&core))));
        core.gate
            .bind_lease(Arc::new(crate::crew::LeaseGuard(Arc::downgrade(&core))));
        let project = core
            .store
            .add_project(NewProject {
                path: worktree.to_string_lossy().as_ref(),
                name: "repo",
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
                engine: "codex".into(),
                cwd: worktree.to_string_lossy().into_owned(),
                worktree: None,
                model: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let bot_child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @build".into(),
                engine: "codex".into(),
                cwd: worktree.to_string_lossy().into_owned(),
                worktree: None,
                model: None,
                skill_profile: None,
                parent_thread_id: Some(parent.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();

        let profile = ProjectCrewProfile {
            project_id: project.id.clone(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: Some(CrewThreadMode::Team),
            work_mode: CrewWorkMode::Isolated,
            max_parallel_bots: 2,
            turn_budget: 20,
            cleanup_worktrees: true,
            max_depth: 1,
            checks: Vec::new(),
            detected_stack: Vec::new(),
            roster: vec![CrewBotConfig {
                id: "build".into(),
                name: "Builder".into(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_color: "#4F8EF7".into(),
                provider: "codex".into(),
                model: "default".into(),
                effort: BotEffort::High,
                worktree_isolated: true,
                enabled: true,
                skill_profile: None,
            }],
            updated_at: None,
        };
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();

        let bot_run = core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &bot_child.id,
                prompt: "run",
                actor: "test",
            })
            .unwrap();
        {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child.insert(
                bot_child.id.clone(),
                ActiveChannelBotRun {
                    parent_thread_id: parent.id.clone(),
                    project_id: project.id.clone(),
                    bot_id: "build".into(),
                    bot_name: "Builder".into(),
                    role: CrewBotRole::Builder,
                    worktree_isolated: false,
                    task_id: "task-gate-1".into(),
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-parent".into()),
                    caller_thread_id: None,
                    worktree: Some(worktree.to_string_lossy().into_owned()),
                    owned_paths: vec!["**".to_owned()],
                    engine: "codex".into(),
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

        // 1. Under FullAccess, WholeWorktree edits to .env and .github/workflows/ci.yml must NOT
        //    auto-approve; ApprovalGate holds them for human decision (expiring on timeout here).
        let mut bot_full = scope(
            &bot_child.id,
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        bot_full.run_id = bot_run.id.clone();
        for target in [".env", ".github/workflows/ci.yml"] {
            let ask = ActionAsk {
                kind: ActionKind::FileChange,
                target: target.into(),
                summary: format!("Edit {target}"),
                detail: json!({}),
                paths: vec![target.into()],
            };
            let verdict = core.gate.request(&bot_full, ask).await;
            assert!(
                !verdict.is_allowed(),
                "WholeWorktree edit to {target} must not auto-allow under FullAccess"
            );
        }

        // 2. Policy-denied Chief of Staff edit releases its provisional reservation via note_denied
        //    so two subsequent allowed edits still succeed within the 2-file threshold.
        let cos_run = core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &parent.id,
                prompt: "edit",
                actor: "test",
            })
            .unwrap();
        let blocked_abs = worktree.join("src/a.rs").to_string_lossy().into_owned();
        core.store
            .add_rule(
                &CreatePolicyRule {
                    note: Some("block a.rs".into()),
                    kind: ActionKind::FileChange,
                    pattern: blocked_abs,
                    engine: None,
                    effect: PolicyEffect::Deny,
                },
                "test",
            )
            .unwrap();
        let mut cos_full = scope(
            &parent.id,
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );
        cos_full.run_id = cos_run.id.clone();

        let make_ask = |rel: &str| ActionAsk {
            kind: ActionKind::FileChange,
            target: rel.to_owned(),
            summary: format!("Edit {rel}"),
            detail: json!({}),
            paths: vec![rel.to_owned()],
        };
        assert!(
            !core
                .gate
                .request(&cos_full, make_ask("src/a.rs"))
                .await
                .is_allowed()
        );
        assert!(
            core.gate
                .request(&cos_full, make_ask("src/b.rs"))
                .await
                .is_allowed()
        );
        assert!(
            core.gate
                .request(&cos_full, make_ask("src/c.rs"))
                .await
                .is_allowed()
        );

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn autopilot_approves_sem_read_tools_inside_worktree_and_rejects_escaped_file() {
        use crate::crew::channel_runner::ActiveChannelBotRun;
        use orbyn_contracts::{CrewBotRole, DelegationOrigin};

        let dir = TempDir::new();
        let core = test_core(&dir);
        let worktree = dir.path().join("repo");
        std::fs::create_dir_all(worktree.join("src")).unwrap();
        std::fs::write(worktree.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: worktree.to_string_lossy().as_ref(),
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        {
            let mut reg = core
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child.insert(
                "bot-sem-1".to_owned(),
                ActiveChannelBotRun {
                    parent_thread_id: "parent-1".to_owned(),
                    project_id: project.id.clone(),
                    bot_id: "research".to_owned(),
                    bot_name: "Researcher".to_owned(),
                    role: CrewBotRole::Researcher,
                    worktree_isolated: false,
                    task_id: "task-sem-1".to_owned(),
                    depth: 0,
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: Some("run-sem".to_owned()),
                    caller_thread_id: None,
                    worktree: Some(worktree.to_string_lossy().into_owned()),
                    owned_paths: Vec::new(),
                    engine: "claude".to_owned(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 20,
                    turns_used: 1,
                    step_count: 0,
                    turn_budget_hit: false,
                },
            );
        }

        let bot_sup = scope(
            "bot-sem-1",
            &project.id,
            PermissionMode::Supervised,
            &worktree,
        );
        let bot_full = scope(
            "bot-sem-1",
            &project.id,
            PermissionMode::FullAccess,
            &worktree,
        );

        let safe_asks = [
            classify_tool(
                "sem_find",
                &json!({ "query": "alpha", "file": "src/lib.rs" }),
            ),
            classify_tool(
                "sem_impact",
                &json!({ "target": "alpha", "file": "src/lib.rs" }),
            ),
            classify_tool("mcp__orbyn_engineering__sem_certify", &json!({})),
            ActionAsk {
                kind: ActionKind::Tool,
                target: "sem_find".into(),
                summary: "Use sem_find".into(),
                detail: json!({ "file": "src/lib.rs" }),
                paths: Vec::new(),
            },
            ActionAsk {
                kind: ActionKind::Tool,
                target: "mcp__orbyn_engineering__sem_certify".into(),
                summary: "Use sem_certify".into(),
                detail: json!({}),
                paths: Vec::new(),
            },
        ];

        for ask in &safe_asks {
            assert_eq!(
                core.crew_review_action(&bot_sup, ask).await,
                Review::Approved,
                "expected Supervised auto-approval for {}",
                ask.target
            );
            assert_eq!(
                core.crew_review_action(&bot_full, ask).await,
                Review::Pass,
                "expected FullAccess pass (no subagent denial) for {}",
                ask.target
            );
            assert!(
                core.gate.request(&bot_full, ask.clone()).await.is_allowed(),
                "expected FullAccess gate allow for {}",
                ask.target
            );
            assert!(is_exempt_mcp_or_crew_tool(&ask.target));
        }

        let escaped_asks = [
            classify_tool(
                "sem_find",
                &json!({ "query": "alpha", "file": "../outside.rs" }),
            ),
            classify_tool(
                "sem_impact",
                &json!({ "target": "alpha", "file": "../outside.rs" }),
            ),
            ActionAsk {
                kind: ActionKind::Tool,
                target: "sem_find".into(),
                summary: "Use sem_find".into(),
                detail: json!({ "file": "../outside.rs" }),
                paths: Vec::new(),
            },
            ActionAsk {
                kind: ActionKind::Tool,
                target: "mcp__orbyn_engineering__sem_certify".into(),
                summary: "Use sem_certify".into(),
                detail: json!({
                    "toolCall": {
                        "kind": "read",
                        "rawInput": { "file": "../outside.rs" }
                    }
                }),
                paths: Vec::new(),
            },
        ];

        for ask in &escaped_asks {
            let parsed = read_only_tool_paths(ask);
            assert!(
                !is_safe_read_only_tool(parsed.as_ref(), &worktree, &worktree),
                "escaped file must fail safe read-only check for {}",
                ask.target
            );
            assert_ne!(
                core.crew_review_action(&bot_sup, ask).await,
                Review::Approved,
                "escaped file must NOT auto-approve for {}",
                ask.target
            );
        }

        core.runs.shutdown().await;
    }
}
