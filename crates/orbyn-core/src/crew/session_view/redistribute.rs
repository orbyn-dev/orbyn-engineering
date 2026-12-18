//! F4 redistribution: find unclaimed, dependency-ready shared work whose step has a capable
//! authorized worker available while downstream steps wait.
//!
//! Moving active work is different: an active step is never listed here. The claim path keeps
//! its own rules, so a late result from a superseded attempt cannot count as a current pass.

use std::collections::BTreeSet;

use orbyn_contracts::{CrewBotConfig, CrewBotRole, CrewGoalAttempt, CrewGoalPlan};

use crate::plugins::kernel::IntegrationRegistry;

/// One unclaimed step that can move to an idle capable bot while downstream work waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Redistribution {
    pub step_id: String,
    pub title: String,
    pub bot_id: String,
    pub bot_name: String,
    pub role: CrewBotRole,
    /// Not-yet-passed downstream steps that would start sooner.
    pub waiting: Vec<String>,
}

pub(crate) fn role_label(role: CrewBotRole) -> &'static str {
    match role {
        CrewBotRole::Builder => "Builder",
        CrewBotRole::Reviewer => "Reviewer",
        CrewBotRole::Designer => "Designer",
        CrewBotRole::Tester => "Tester",
        CrewBotRole::Researcher => "Researcher",
        CrewBotRole::Architect => "Architect",
        CrewBotRole::Custom => "Custom",
    }
}

fn capable(role: CrewBotRole, kind: &str) -> bool {
    match kind {
        "check" => role == CrewBotRole::Tester,
        "review" => role == CrewBotRole::Reviewer,
        // A work step is not a review or a check: reviewers and testers do not take it.
        "work" => !matches!(role, CrewBotRole::Reviewer | CrewBotRole::Tester),
        _ => false,
    }
}

/// Eligible work for idle capable bots within an active approved plan. A step is eligible only
/// when: the goal is active; the step is unpassed and unclaimed; every prerequisite passed; no
/// live attempt is on the step or any step it affects; at least one downstream step is waiting;
/// project capacity remains; and an enabled, capable, non-Codex-required bot is idle. Check and
/// review steps require a Codex verifier, matching the goal dispatch rule. Plan scope is chosen
/// when the Chief dispatches the step, so scope availability is enforced on that claim.
pub(crate) fn eligible_work(
    plan: &CrewGoalPlan,
    attempts: &[CrewGoalAttempt],
    goal_state: &str,
    roster: &[CrewBotConfig],
    live_bots: &BTreeSet<String>,
    channel_busy: &BTreeSet<String>,
    max_parallel: u32,
) -> Vec<Redistribution> {
    if goal_state != "active" {
        return Vec::new();
    }
    let passed: BTreeSet<&str> = attempts
        .iter()
        .filter(|a| a.state == "succeeded" && a.superseded_at.is_none())
        .map(|a| a.step_id.as_str())
        .collect();
    let live: Vec<&CrewGoalAttempt> = attempts
        .iter()
        .filter(|a| a.superseded_at.is_none() && matches!(a.state.as_str(), "queued" | "running"))
        .collect();
    if (live.len() as u32) >= max_parallel {
        return Vec::new();
    }
    let live_steps: BTreeSet<&str> = live.iter().map(|a| a.step_id.as_str()).collect();
    let busy: BTreeSet<String> = live_bots
        .iter()
        .chain(channel_busy.iter())
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let mut out = Vec::new();
    for step in &plan.steps {
        if passed.contains(step.id.as_str()) || live_steps.contains(step.id.as_str()) {
            continue;
        }
        if matches!(step.kind.as_str(), "delivery") {
            continue;
        }
        if step
            .depends_on
            .iter()
            .any(|dep| !passed.contains(dep.as_str()))
        {
            continue;
        }
        let affected = crate::crew::goal::plan::affected(plan, &step.id);
        if live_steps.iter().any(|live| affected.contains(*live)) {
            continue;
        }
        let waiting: Vec<String> = plan
            .steps
            .iter()
            .filter(|other| {
                other.id != step.id
                    && affected.contains(other.id.as_str())
                    && !passed.contains(other.id.as_str())
            })
            .map(|other| other.id.clone())
            .collect();
        if waiting.is_empty() {
            continue;
        }
        let codex_required = matches!(step.kind.as_str(), "check" | "review");
        let Some(bot) = roster
            .iter()
            .filter(|bot| bot.enabled)
            .filter(|bot| capable(bot.role, &step.kind))
            .filter(|bot| !codex_required || bot.provider == "codex")
            .filter(|bot| !busy.contains(&bot.id.to_ascii_lowercase()))
            .min_by(|a, b| a.id.cmp(&b.id))
        else {
            continue;
        };
        out.push(Redistribution {
            step_id: step.id.clone(),
            title: step.title.clone(),
            bot_id: bot.id.clone(),
            bot_name: bot.name.clone(),
            role: bot.role,
            waiting,
        });
    }
    out
}

/// Dispatches redistribution eligibility through `crew.supervision.propose.v1` when active.
#[allow(clippy::too_many_arguments)]
pub(crate) fn eligible_work_via_registry(
    integrations: &IntegrationRegistry,
    plan: &CrewGoalPlan,
    attempts: &[CrewGoalAttempt],
    goal_state: &str,
    roster: &[CrewBotConfig],
    live_bots: &BTreeSet<String>,
    channel_busy: &BTreeSet<String>,
    max_parallel: u32,
) -> Vec<Redistribution> {
    if integrations.is_active(super::supervision_kernel::SUPERVISION_INTEGRATION_KEY) {
        return super::supervision_kernel::propose_supervision(
            &super::supervision_kernel::SupervisionSnapshot {
                scopes: &[],
                redistribution: Some(super::supervision_kernel::RedistributionSnapshot {
                    plan,
                    attempts,
                    goal_state,
                    roster,
                    live_bots,
                    channel_busy,
                    max_parallel,
                }),
            },
        )
        .redistributions;
    }
    eligible_work(
        plan,
        attempts,
        goal_state,
        roster,
        live_bots,
        channel_busy,
        max_parallel,
    )
}
