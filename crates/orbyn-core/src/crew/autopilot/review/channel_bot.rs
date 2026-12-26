use orbyn_contracts::{ActionKind, CrewBotRole};
use orbyn_crew::goal::policy::{
    RoleToolPolicy, ToolPolicyDecision, evaluate_role_policy_only, is_allowed_read_only_tool,
    matches_allowed_check_command,
};
use serde_json::Value;

use super::channel_lease::{
    ChannelWriteLease, channel_write_denial, channel_write_in_lease, channel_write_in_worktree,
    is_env_file_path, is_sensitive_whole_worktree_path, parse_channel_write_lease,
};
use super::chief_of_staff::is_internal_subagent_tool;
use super::ground::{Ground, denied_words};
use super::read_tool::{is_safe_read_only_tool, read_only_tool_paths};
use crate::app::Core;
use crate::crew::autopilot::Mode;
use crate::crew::autopilot::hard::{self, context, refuse_in};
use crate::crew::autopilot::tier::{self, Grants, Need, tier};
use crate::crew::autopilot::tripwire::{injection_in, injection_in_value};
use crate::governance::approvals::{ActionAsk, Review, RunScope};

/// Fail-closed extraction of a tool name for read-only role enforcement:
/// if `ask.detail["tool"]` is present, it must match `ask.target` (preventing spoofed names).
fn verified_tool_name(ask: &ActionAsk) -> Option<&str> {
    let target = ask.target.trim();
    if let Some(detail_tool) = ask.detail.get("tool") {
        let name = detail_tool.as_str()?.trim();
        (name == target && !name.is_empty()).then_some(name)
    } else {
        (!target.is_empty()).then_some(target)
    }
}

impl Core {
    pub(super) async fn review_channel_bot(&self, scope: &RunScope, ask: &ActionAsk) -> Review {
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
                        .crew
                        .channel_runs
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
        let (bot_role, active_owned_paths, persistent_bot_id, active_goal_step_kind) = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(active) = reg.active_by_child.get(&scope.thread_id) {
                let goal_step_kind = reg
                    .goal_proofs
                    .get(&active.task_id)
                    .map(|p| p.kind().to_owned());
                (
                    Some(active.role),
                    active.owned_paths.clone(),
                    None,
                    goal_step_kind,
                )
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
                (None, owned, bot_id, None)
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
        // Only enforce strict read-only Tester mode on active goal `"check"` steps so non-goal
        // Tester delegations can still write/run tests. Reviewers and Researchers are always read-only.
        let read_only_step_kind = match active_goal_step_kind.as_deref() {
            Some("check") => Some("check"),
            Some("review") => Some("review"),
            _ => match resolved_role {
                Some(CrewBotRole::Reviewer | CrewBotRole::Researcher) => Some("review"),
                _ => None,
            },
        };
        let check_commands: Vec<String> = profile.map(|p| p.checks).unwrap_or_default();
        // Read-only bot roles (`Reviewer`, `Researcher`, and `Tester` on goal `"check"` steps)
        // must never modify files or invoke non-allowlisted tools/actions, even without a
        // `write_scope` or under `AutoEdits`/`FullAccess` or Autopilot `Off`.
        if let Some(step_kind) = read_only_step_kind {
            match ask.kind {
                ActionKind::FileChange
                | ActionKind::Computer
                | ActionKind::Browser
                | ActionKind::Network
                | ActionKind::Device => {
                    return Review::Deny(format!(
                        "Read-only {step_kind} role cannot perform {:?} actions.",
                        ask.kind
                    ));
                }
                ActionKind::Tool => {
                    let Some(tool_name) = verified_tool_name(ask) else {
                        return Review::Deny(
                            "Read-only Crew bot tool name could not be verified.".into(),
                        );
                    };
                    // A path-titled OpenCode read is still scoped, even in FullAccess.
                    if scope.engine == "opencode"
                        && tool_name.eq_ignore_ascii_case("read")
                        && ask.detail.get("toolCall").is_some()
                        && !scope.write_scope.as_ref().is_some_and(|write| {
                            is_safe_read_only_tool(
                                read_only_tool_paths(ask).as_ref(),
                                &write.engine_cwd,
                                &write.checkout,
                            )
                        })
                    {
                        return Review::Deny(
                            "Cannot verify the Crew read inside its checkout.".into(),
                        );
                    }
                    if !is_allowed_read_only_tool(tool_name) {
                        return Review::Deny(format!(
                            "Read-only Crew bot cannot invoke tool '{tool_name}'."
                        ));
                    }
                }
                ActionKind::Command if scope.write_scope.is_none() => {
                    if step_kind == "check" {
                        if !matches_allowed_check_command(&ask.target, &check_commands) {
                            return Review::Deny(format!(
                                "Read-only Tester may execute only configured check commands; rejected '{}'.",
                                ask.target
                            ));
                        }
                    } else if orbyn_crew::autopilot::shell::simple_commands(&ask.target)
                        .iter()
                        .any(|cmd| !hard::writes(cmd).is_empty())
                    {
                        return Review::Deny(format!(
                            "Read-only {step_kind} role cannot run write command '{}'.",
                            ask.target
                        ));
                    }
                }
                ActionKind::Command => {}
            }
        } else if ask.kind == ActionKind::FileChange
            && resolved_role.is_some_and(crate::crew::channel_runner::is_read_only_bot_role)
        {
            return Review::Deny(format!(
                "Read-only Crew bot ({:?}) cannot modify files.",
                resolved_role
            ));
        }

        let Some(write_scope) = scope.write_scope.as_ref() else {
            return Review::Pass;
        };
        let worktree = write_scope.checkout.clone();
        let lease_base = write_scope.engine_cwd.clone();
        let write_lease = parse_channel_write_lease(&active_owned_paths);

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
        // (un-allowlisted network hosts) must NOT bypass read-only role policy below; only
        // return `Review::Pass` for N3 if role policy allows the action.
        let mut n3_refusal = false;
        if let Some(refusal) = refuse_in(&ctx) {
            if refusal.id == "N3" {
                n3_refusal = true;
            } else {
                return Review::Deny(denied_words(
                    refusal.id,
                    refusal.rule,
                    refusal.detail.as_deref(),
                ));
            }
        }

        // Runtime enforcement of read-only Tester (goal `"check"` step: configured checks only)
        // and Reviewer policies BEFORE tool/command execution. Hard protections above always win.
        if let Some(step_kind) = read_only_step_kind {
            let role_policy = if step_kind == "check" {
                RoleToolPolicy::read_only_tester(check_commands.clone())
            } else {
                RoleToolPolicy::read_only_reviewer()
            };
            let policy_target = if ask.kind == ActionKind::Tool {
                let Some(name) = verified_tool_name(ask) else {
                    return Review::Deny(
                        "Read-only Crew bot tool name could not be verified.".into(),
                    );
                };
                name
            } else {
                &ask.target
            };
            if let ToolPolicyDecision::DenyRole { reason, .. } = evaluate_role_policy_only(
                step_kind,
                &role_policy,
                ask.kind,
                policy_target,
                &merged_paths,
                &scene,
            ) {
                return Review::Deny(reason);
            }
        }

        if n3_refusal {
            return Review::Pass;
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
            let written_paths = hard::written(&ctx);
            let touches_env_or_ci = written_paths
                .iter()
                .chain(ctx.paths.iter())
                .any(|p| tier::is_ci(p) || is_env_file_path(p))
                || tier::is_ci(&ask.target)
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
            let written_paths = hard::written(&ctx);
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
}
