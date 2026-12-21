//! Core-side enforcement of Crew goal step policy: role checks, independent reviewer
//! author exclusion (at dispatch and completion proof), and read-only Tester tool guards.

use std::path::Path;

use orbyn_contracts::{CrewBotConfig, CrewBotRole, CrewGoal, CrewGoalStep, ProjectCrewProfile};
use orbyn_crew::goal::policy::{
    RoleToolPolicy, StepPolicyContext, StepPolicyDecision, StepRiskTier, evaluate_step_policy,
    is_disallowed_read_only_tool, matches_allowed_check_command, verify_independent_review,
};
use serde_json::Value;

use crate::crew::tool::invalid;

pub(super) fn ensure_role(kind: &str, role: CrewBotRole) -> super::Result<()> {
    match (kind, role) {
        ("review", CrewBotRole::Reviewer) | ("check", CrewBotRole::Tester) => Ok(()),
        ("review", _) => Err(invalid("Assign this step to an independent Reviewer.")),
        ("check", _) => Err(invalid("Assign this step to a Tester.")),
        ("work", CrewBotRole::Reviewer | CrewBotRole::Tester) => Err(invalid(
            "Keep the Reviewer and Tester independent from the work.",
        )),
        ("work", _) => Ok(()),
        _ => Err(invalid(
            "Only the lead can record delivery with action=deliver.",
        )),
    }
}

pub(super) fn enforce_dispatch_policy(
    goal: &CrewGoal,
    step: &CrewGoalStep,
    bot: &CrewBotConfig,
    profile: Option<&ProjectCrewProfile>,
) -> super::Result<()> {
    let role_policy = match step.kind.as_str() {
        "check" => {
            RoleToolPolicy::read_only_tester(profile.map(|p| p.checks.clone()).unwrap_or_default())
        }
        "review" => RoleToolPolicy::read_only_reviewer(),
        _ => RoleToolPolicy::default(),
    };
    let available = profile.map(|p| p.roster.as_slice()).unwrap_or(&[]);
    match evaluate_step_policy(&StepPolicyContext {
        goal,
        step_id: &step.id,
        risk_tier: StepRiskTier::Standard,
        bot,
        available_bots: available,
        role_policy: &role_policy,
    }) {
        StepPolicyDecision::Allow { .. } => Ok(()),
        StepPolicyDecision::Deny { reason, .. } | StepPolicyDecision::Escalate { reason, .. } => {
            Err(invalid(reason))
        }
    }
}

pub(super) fn verify_review_independence(
    goal: &CrewGoal,
    step_id: &str,
    reviewer_bot_id: &str,
) -> std::result::Result<(), &'static str> {
    verify_independent_review(goal, step_id, reviewer_bot_id)
}

pub(super) fn is_disallowed_tester_tool(tool_name: &str) -> bool {
    is_disallowed_read_only_tool(tool_name)
}

pub(super) fn verify_review_task_independence(
    goal: &CrewGoal,
    task_id: &str,
    reviewer_bot_id: &str,
) -> std::result::Result<(), &'static str> {
    let Some(attempt) = goal.attempts.iter().find(|a| a.task_id == task_id) else {
        return Ok(());
    };
    verify_independent_review(goal, &attempt.step_id, reviewer_bot_id)
}

pub(super) fn matches_check(args: &str, check: &str, cwd: &str) -> bool {
    let Ok(data) = serde_json::from_str::<Value>(args) else {
        return false;
    };
    let mut matched = false;
    for key in ["cwd", "workdir", "working_directory"] {
        if let Some(value) = data.get(key) {
            if value.as_str().map(Path::new) != Some(Path::new(cwd)) {
                return false;
            }
            matched = true;
        }
    }
    if !matched {
        return false;
    }
    let Some(command) = data
        .get("command")
        .or_else(|| data.get("cmd"))
        .and_then(Value::as_str)
    else {
        return false;
    };
    matches_allowed_check_command(command, &[check.to_owned()])
}
