//! Pure policy evaluator for Crew goal steps: risk-tiered independent review,
//! bounded repair budgets, role-specific tool permissions, permitted model allowlists,
//! and hard-protection precedence (`autopilot::hard/*` always wins).

use std::collections::BTreeSet;

use orbyn_contracts::{ActionKind, CrewBotConfig, CrewBotRole, CrewGoal};
use serde::{Deserialize, Serialize};

use crate::autopilot::hard::{self, Refusal, Scene};

use super::{
    MAX_REPAIR_ATTEMPTS, needs_repair, passed, plan, repair_attempts, upstream_work_authors,
};

/// Risk tier for a goal step, controlling independent review quorum and escalation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepRiskTier {
    Low,
    #[default]
    Standard,
    High,
}

/// Independent review requirement derived from a step's risk tier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewRequirement {
    pub risk_tier: StepRiskTier,
    /// Minimum number of distinct independent reviewers required.
    pub min_reviewers: usize,
    /// Reviewer `bot_id` must never match any upstream `"work"` author's `bot_id`.
    pub exclude_work_authors: bool,
    /// High-risk reviews require a distinct `(provider, model)` from upstream work authors
    /// whenever an eligible distinct reviewer exists in the roster.
    pub prefer_distinct_model: bool,
    /// Never downgrade review requirements when no eligible reviewer exists; escalate instead.
    pub escalate_when_unavailable: bool,
}

/// Per-role tool and model permissions for a goal step.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoleToolPolicy {
    /// When true (e.g., Tester / Reviewer), write/edit/delivery tools are always denied.
    pub read_only: bool,
    /// Explicit shell commands allowed for `step.kind == "check"`.
    pub allowed_check_commands: Vec<String>,
    /// Optional explicit allowlist of non-shell tool names (lowercased). Empty means default role rules.
    pub allowed_tools: Vec<String>,
    /// Optional permitted model allowlist (`model` or `provider:model`). Empty means unrestricted.
    pub permitted_models: Vec<String>,
    /// Maximum repair reopens allowed per work step (`None` defaults to [`MAX_REPAIR_ATTEMPTS`];
    /// `Some(0)` forbids all repairs).
    pub max_repair_attempts: Option<usize>,
}

impl RoleToolPolicy {
    /// Read-only Tester policy: only the configured project check commands may execute.
    pub fn read_only_tester(allowed_check_commands: Vec<String>) -> Self {
        Self {
            read_only: true,
            allowed_check_commands,
            allowed_tools: Vec::new(),
            permitted_models: Vec::new(),
            max_repair_attempts: None,
        }
    }

    /// Read-only Reviewer policy: no file edits, writes, or delivery tools.
    pub fn read_only_reviewer() -> Self {
        Self {
            read_only: true,
            allowed_check_commands: Vec::new(),
            allowed_tools: Vec::new(),
            permitted_models: Vec::new(),
            max_repair_attempts: None,
        }
    }

    pub fn effective_max_repairs(&self) -> usize {
        self.max_repair_attempts.unwrap_or(MAX_REPAIR_ATTEMPTS)
    }
}

/// Inputs to [`evaluate_step_policy`].
pub struct StepPolicyContext<'a> {
    pub goal: &'a CrewGoal,
    pub step_id: &'a str,
    pub risk_tier: StepRiskTier,
    pub bot: &'a CrewBotConfig,
    /// Roster of project crew bots used to verify independent reviewer availability.
    pub available_bots: &'a [CrewBotConfig],
    pub role_policy: &'a RoleToolPolicy,
}

/// Pure policy evaluation outcome for claiming a goal step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepPolicyDecision {
    Allow {
        review: Option<ReviewRequirement>,
    },
    Deny {
        code: &'static str,
        reason: String,
    },
    /// Fail-closed escalation when no eligible independent reviewer exists.
    Escalate {
        code: &'static str,
        reason: String,
    },
}

/// Pure policy evaluation outcome for executing a tool or shell command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolPolicyDecision {
    Allow,
    /// Refused by an always-denied hard protection (`autopilot::hard/*`). Always takes precedence.
    DenyHard(Refusal),
    /// Refused by role-specific tool or check-command policy.
    DenyRole {
        code: &'static str,
        reason: String,
    },
}

/// Derive the review requirement for a given risk tier.
pub fn review_requirement(tier: StepRiskTier) -> ReviewRequirement {
    match tier {
        StepRiskTier::Low => ReviewRequirement {
            risk_tier: tier,
            min_reviewers: 1,
            exclude_work_authors: true,
            prefer_distinct_model: false,
            escalate_when_unavailable: true,
        },
        StepRiskTier::Standard => ReviewRequirement {
            risk_tier: tier,
            min_reviewers: 1,
            exclude_work_authors: true,
            prefer_distinct_model: false,
            escalate_when_unavailable: true,
        },
        StepRiskTier::High => ReviewRequirement {
            risk_tier: tier,
            min_reviewers: 1,
            exclude_work_authors: true,
            prefer_distinct_model: true,
            escalate_when_unavailable: true,
        },
    }
}

/// Collect `(provider, model)` signatures from upstream `"work"` attempts for a review step.
pub fn upstream_work_models(goal: &CrewGoal, step_id: &str) -> BTreeSet<(String, String)> {
    let upstream = plan::upstream(&goal.plan, step_id);
    let work_steps: BTreeSet<&str> = goal
        .plan
        .steps
        .iter()
        .filter(|s| s.kind == "work" && upstream.contains(s.id.as_str()))
        .map(|s| s.id.as_str())
        .collect();
    goal.attempts
        .iter()
        .filter(|a| a.state == "succeeded" && work_steps.contains(a.step_id.as_str()))
        .filter_map(|a| {
            let provider = a.provider.as_deref()?.trim().to_ascii_lowercase();
            let model = a.model.as_deref()?.trim().to_ascii_lowercase();
            (!provider.is_empty() || !model.is_empty()).then_some((provider, model))
        })
        .collect()
}

/// Verify that `reviewer_bot_id` did not author any upstream `"work"` step.
pub fn verify_independent_review(
    goal: &CrewGoal,
    step_id: &str,
    reviewer_bot_id: &str,
) -> std::result::Result<(), &'static str> {
    if upstream_work_authors(goal, step_id).contains(reviewer_bot_id) {
        return Err("Self-reviewed work is not allowed: reviewer matches an upstream work author.");
    }
    Ok(())
}

/// Check whether a bot's `(provider, model)` satisfies a configured model allowlist.
pub fn model_permitted(bot: &CrewBotConfig, permitted_models: &[String]) -> bool {
    if permitted_models.is_empty() {
        return true;
    }
    let model = bot.model.trim().to_ascii_lowercase();
    let qualified = format!("{}:{model}", bot.provider.trim().to_ascii_lowercase());
    permitted_models.iter().any(|allowed| {
        let entry = allowed.trim().to_ascii_lowercase();
        !entry.is_empty() && (entry == model || entry == qualified)
    })
}

/// Evaluate whether `ctx.bot` is permitted to claim `ctx.step_id` under risk, independence,
/// bounded repair, and model allowlist policies.
pub fn evaluate_step_policy(ctx: &StepPolicyContext<'_>) -> StepPolicyDecision {
    let Some(step) = ctx.goal.plan.steps.iter().find(|s| s.id == ctx.step_id) else {
        return StepPolicyDecision::Deny {
            code: "unknown_step",
            reason: format!("Unknown goal step {}.", ctx.step_id),
        };
    };

    if !model_permitted(ctx.bot, &ctx.role_policy.permitted_models) {
        return StepPolicyDecision::Deny {
            code: "model_not_permitted",
            reason: format!(
                "Model '{}' ({}) is not in the permitted allowlist for step {}.",
                ctx.bot.model, ctx.bot.provider, step.id
            ),
        };
    }

    if step.kind == "work" && passed(ctx.goal, &step.id) && needs_repair(ctx.goal, &step.id) {
        let limit = ctx.role_policy.effective_max_repairs();
        if repair_attempts(ctx.goal, &step.id) >= limit {
            return StepPolicyDecision::Deny {
                code: "repair_budget_exhausted",
                reason: format!(
                    "Step {} exhausted its limit of {limit} repair attempts.",
                    step.id
                ),
            };
        }
    }

    if step.kind != "review" {
        return StepPolicyDecision::Allow { review: None };
    }

    let req = review_requirement(ctx.risk_tier);
    let authors = upstream_work_authors(ctx.goal, &step.id);

    // Fail closed: require at least one eligible independent reviewer in the roster.
    // An empty roster or one containing only upstream work authors escalates instead of
    // downgrading review protection.
    let has_independent_reviewer = ctx.available_bots.iter().any(|candidate| {
        candidate.enabled
            && candidate.role == CrewBotRole::Reviewer
            && !authors.contains(candidate.id.as_str())
            && model_permitted(candidate, &ctx.role_policy.permitted_models)
    });
    if !has_independent_reviewer {
        return StepPolicyDecision::Escalate {
            code: "no_independent_reviewer",
            reason: "No eligible independent reviewer is available. Escalating instead of downgrading review protection.".into(),
        };
    }

    if req.exclude_work_authors && authors.contains(ctx.bot.id.as_str()) {
        return StepPolicyDecision::Deny {
            code: "author_cannot_review",
            reason: format!(
                "Bot '{}' authored upstream work and cannot independently review step {}.",
                ctx.bot.id, step.id
            ),
        };
    }

    if req.prefer_distinct_model {
        let work_models = upstream_work_models(ctx.goal, &step.id);
        let bot_sig = (
            ctx.bot.provider.trim().to_ascii_lowercase(),
            ctx.bot.model.trim().to_ascii_lowercase(),
        );
        if work_models.contains(&bot_sig) {
            let distinct_available = ctx.available_bots.iter().any(|candidate| {
                candidate.enabled
                    && candidate.role == CrewBotRole::Reviewer
                    && !authors.contains(candidate.id.as_str())
                    && model_permitted(candidate, &ctx.role_policy.permitted_models)
                    && !work_models.contains(&(
                        candidate.provider.trim().to_ascii_lowercase(),
                        candidate.model.trim().to_ascii_lowercase(),
                    ))
            });
            if distinct_available {
                return StepPolicyDecision::Deny {
                    code: "distinct_model_reviewer_available",
                    reason: format!(
                        "High-risk review step {} requires an independent reviewer on a distinct model/engine when available.",
                        step.id
                    ),
                };
            }
        }
    }

    StepPolicyDecision::Allow { review: Some(req) }
}

/// Returns true if a tool name represents a shell command runner across supported engines.
pub fn is_shell_tool_name(tool_name: &str) -> bool {
    let lower = tool_name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "bash"
            | "command"
            | "shell"
            | "exec_command"
            | "execute"
            | "terminal"
            | "run_command"
            | "shell_command"
    )
}

/// Explicit fail-closed allowlist of non-shell read-only inspection tools permitted for
/// `Tester` and `Reviewer` roles. Any unlisted tool (including engine-variant editors such as
/// `MultiEdit`, `str_replace_editor`, `notebook_edit`, `file_change`, etc.) is denied.
pub fn is_allowed_read_only_tool(tool_name: &str) -> bool {
    let lower = tool_name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "read"
            | "read_file"
            | "get_file"
            | "view_file"
            | "view_file_outline"
            | "view_code_item"
            | "glob"
            | "grep"
            | "grep_search"
            | "find_by_name"
            | "search"
            | "ripgrep"
            | "list_dir"
            | "ls"
            | "cat"
            | "head"
            | "tail"
            | "stat"
            | "sem_find"
            | "sem_diff"
            | "sem_impact"
            | "sem_certify"
            | "mcp__orbyn_engineering__sem_find"
            | "mcp__orbyn_engineering__sem_diff"
            | "mcp__orbyn_engineering__sem_impact"
            | "mcp__orbyn_engineering__sem_certify"
    )
}

/// Returns true if a non-shell tool is disallowed for a read-only `Tester` or `Reviewer`.
/// Shell tools are validated separately via command allowlist / write inspection.
pub fn is_disallowed_read_only_tool(tool_name: &str) -> bool {
    !is_allowed_read_only_tool(tool_name) && !is_shell_tool_name(tool_name)
}

/// Strict check command matcher: exact match or single shell wrapper (`sh -c '<check>'`, etc.).
pub fn matches_allowed_check_command(command: &str, allowed_checks: &[String]) -> bool {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return false;
    }
    allowed_checks.iter().any(|raw| {
        let check = raw.trim();
        if check.is_empty() {
            return false;
        }
        if trimmed == check {
            return true;
        }
        let Some((shell, args)) = trimmed.split_once(' ') else {
            return false;
        };
        let name = shell.rsplit(['/', '\\']).next().unwrap_or_default();
        if !matches!(
            name,
            "sh" | "bash" | "zsh" | "pwsh" | "powershell" | "powershell.exe" | "pwsh.exe"
        ) {
            return false;
        }
        let Some((flag, inner)) = args.split_once(' ') else {
            return false;
        };
        matches!(flag, "-lc" | "-c" | "-Command")
            && (inner == format!("'{check}'") || inner == format!("\"{check}\""))
    })
}

/// Evaluate only the role-specific tool/command policy (after hard protections have already
/// been checked). Callers that have not yet run hard protections should use
/// [`evaluate_role_tool_action`].
pub fn evaluate_role_policy_only(
    step_kind: &str,
    role_policy: &RoleToolPolicy,
    kind: ActionKind,
    target: &str,
    paths: &[String],
    scene: &Scene<'_>,
) -> ToolPolicyDecision {
    let read_only = role_policy.read_only || matches!(step_kind, "check" | "review");
    if !read_only {
        return ToolPolicyDecision::Allow;
    }

    match kind {
        ActionKind::FileChange
        | ActionKind::Computer
        | ActionKind::Browser
        | ActionKind::Network
        | ActionKind::Device => ToolPolicyDecision::DenyRole {
            code: "read_only_role_action_denied",
            reason: format!(
                "Read-only {step_kind} role cannot perform {:?} actions.",
                kind
            ),
        },
        ActionKind::Tool => {
            if !is_allowed_read_only_tool(target) {
                return ToolPolicyDecision::DenyRole {
                    code: "read_only_tool_denied",
                    reason: format!("Read-only {step_kind} role cannot invoke tool '{target}'."),
                };
            }
            if !role_policy.allowed_tools.is_empty()
                && !role_policy
                    .allowed_tools
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(target.trim()))
            {
                return ToolPolicyDecision::DenyRole {
                    code: "tool_not_in_allowlist",
                    reason: format!("Tool '{target}' is not in the allowlist for {step_kind}."),
                };
            }
            ToolPolicyDecision::Allow
        }
        ActionKind::Command => {
            if step_kind == "check" {
                if !matches_allowed_check_command(target, &role_policy.allowed_check_commands) {
                    return ToolPolicyDecision::DenyRole {
                        code: "check_command_not_allowed",
                        reason: format!(
                            "Read-only Tester may execute only configured check commands; rejected '{target}'."
                        ),
                    };
                }
                return ToolPolicyDecision::Allow;
            }
            let ctx = hard::context(kind, target, paths, scene);
            if ctx.commands.iter().any(|cmd| !hard::writes(cmd).is_empty()) {
                return ToolPolicyDecision::DenyRole {
                    code: "read_only_command_writes",
                    reason: format!(
                        "Read-only {step_kind} role cannot run write command '{target}'."
                    ),
                };
            }
            ToolPolicyDecision::Allow
        }
    }
}

/// Evaluate a tool or shell command execution under both hard protections and role policy.
///
/// Hard protections (`autopilot::hard/*`) are ALWAYS evaluated first and can never be
/// weakened or bypassed by any role or workflow policy.
pub fn evaluate_role_tool_action(
    step_kind: &str,
    role_policy: &RoleToolPolicy,
    kind: ActionKind,
    target: &str,
    paths: &[String],
    scene: &Scene<'_>,
    account_refused: fn(ActionKind, &str, &[String]) -> bool,
) -> ToolPolicyDecision {
    if let Some(refusal) = hard::refuse_with(kind, target, paths, scene, account_refused) {
        return ToolPolicyDecision::DenyHard(refusal);
    }
    evaluate_role_policy_only(step_kind, role_policy, kind, target, paths, scene)
}
