//! Goal steps are durable intent. A claim reserves one attempt before the channel queues a bot.
//! Observations are accepted only for that attempt, never for a later retry of the same step.

pub mod advance;
pub mod plan;
pub mod policy;
pub mod store_ext;

pub use store_ext::CrewGoalStore;

use std::collections::BTreeSet;

use orbyn_contracts::{CrewBotConfig, CrewGoal, CrewGoalAttempt, CrewGoalPlan, ModelSelection};
use orbyn_util::error::{CoreError, Result};
use orbyn_util::util::{new_id, now, primitives::is_commit};
use serde::Serialize;

const MAX_UNSUCCESSFUL: usize = 3;
/// Default maximum number of repair reopens (fix attempts) allowed per `"work"` step.
pub const MAX_REPAIR_ATTEMPTS: usize = 3;
// Rechecking a new revision is not a failed retry. Bound the entire persisted history
// separately, allowing five records per step even for a maximum-size plan.
pub const MAX_HISTORY: usize = 120;

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::Invalid(message.into())
}

fn busy(message: impl Into<String>) -> CoreError {
    CoreError::CrewTaskBusy(message.into())
}

fn line(value: &str, label: &str, limit: usize) -> Result<()> {
    if value.trim().is_empty() || value.chars().count() > limit || value.contains(['\n', '\r']) {
        return Err(invalid(format!(
            "Use one non-empty line of up to {limit} characters for {label}."
        )));
    }
    Ok(())
}

fn secret_check(value: &impl Serialize) -> Result<()> {
    crate::refuse_secret(&serde_json::to_value(value)?)
        .map_err(|_| invalid("Remove secrets from goal fields before continuing."))
}

pub fn new(plan: CrewGoalPlan, origin: Option<String>) -> Result<CrewGoal> {
    plan::validate(&plan)?;
    match (plan.delivery.as_str(), origin.as_deref()) {
        ("patch", None) => {}
        ("pr" | "merge", Some(pin)) => {
            line(pin, "delivery destination", 1024)?;
            secret_check(&pin)?;
            let (selector, target) = pin
                .split_once('#')
                .ok_or_else(|| invalid("Pin the repository and default branch before delivery."))?;
            let repo = selector.strip_prefix("https://").unwrap_or(selector);
            if repo.contains(['@', ':', '?'])
                || repo.split('/').count() < 3
                || repo.split('/').any(|part| {
                    part.is_empty()
                        || matches!(part, "." | "..")
                        || !part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
                })
                || target.trim().is_empty()
                || target.chars().any(char::is_control)
            {
                return Err(invalid(
                    "Use a sanitized forge destination and default branch.",
                ));
            }
        }
        _ => return Err(invalid("Pin a destination only for a PR or merge.")),
    }
    let stamp = now();
    Ok(CrewGoal {
        id: new_id(),
        plan,
        baseline_head: String::new(),
        baseline_branch: None,
        checks: Vec::new(),
        origin,
        state: "active".into(),
        attempts: Vec::new(),
        created_at: stamp.clone(),
        updated_at: stamp,
        summary: None,
    })
}

pub fn live(attempt: &CrewGoalAttempt) -> bool {
    matches!(attempt.state.as_str(), "queued" | "running")
}

fn passed(goal: &CrewGoal, id: &str) -> bool {
    goal.attempts
        .iter()
        .any(|a| a.step_id == id && a.state == "succeeded" && a.superseded_at.is_none())
}

/// Count how many times a `"work"` step has been reopened for repair (superseded `"succeeded"`
/// attempts on that step).
pub fn repair_attempts(goal: &CrewGoal, step_id: &str) -> usize {
    goal.attempts
        .iter()
        .filter(|a| a.step_id == step_id && a.state == "succeeded" && a.superseded_at.is_some())
        .count()
}

/// True when a downstream `"check"` or `"review"` step currently has a non-superseded `"failed"`
/// latest attempt, justifying reopening an upstream `"work"` step for repair.
pub(crate) fn needs_repair(goal: &CrewGoal, step_id: &str) -> bool {
    let affected = plan::affected(&goal.plan, step_id);
    goal.plan.steps.iter().any(|s| {
        matches!(s.kind.as_str(), "check" | "review")
            && affected.contains(s.id.as_str())
            && goal
                .attempts
                .iter()
                .rev()
                .find(|a| a.step_id == s.id)
                .is_some_and(|a| a.state == "failed" && a.superseded_at.is_none())
    })
}

/// Collect `bot_id`s of every bot that authored a `"succeeded"` attempt on an upstream `"work"` step.
pub fn upstream_work_authors<'a>(goal: &'a CrewGoal, step_id: &str) -> BTreeSet<&'a str> {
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
        .map(|a| a.bot_id.as_str())
        .collect()
}

fn spent_budget(goal: &CrewGoal) -> Option<String> {
    spent_budget_with(goal, MAX_REPAIR_ATTEMPTS)
}

pub fn spent_budget_with(goal: &CrewGoal, max_repair_attempts: usize) -> Option<String> {
    let repair_cap = if max_repair_attempts == 0 {
        MAX_REPAIR_ATTEMPTS
    } else {
        max_repair_attempts
    };
    for step in &goal.plan.steps {
        let unsuccessful = goal
            .attempts
            .iter()
            .filter(|a| {
                a.step_id == step.id
                    && matches!(a.state.as_str(), "failed" | "cancelled" | "interrupted")
            })
            .take(MAX_UNSUCCESSFUL)
            .count();
        if unsuccessful == MAX_UNSUCCESSFUL {
            return Some(format!(
                "Step {} had three unsuccessful attempts. Review the evidence before starting a new goal.",
                step.id
            ));
        }
        if step.kind == "work"
            && passed(goal, &step.id)
            && needs_repair(goal, &step.id)
            && repair_attempts(goal, &step.id) >= repair_cap
        {
            return Some(format!(
                "Step {} exhausted its limit of {repair_cap} repair attempts. Review the evidence before starting a new goal.",
                step.id
            ));
        }
    }
    (goal.attempts.len() >= MAX_HISTORY).then(|| format!(
        "This goal reached the limit of {MAX_HISTORY} attempts. Review the evidence before starting a new goal."
    ))
}

fn settle_budget(goal: &mut CrewGoal) {
    // Existing reservations may still deliver evidence. A successful final attempt
    // at the history limit leaves the lead free to complete a fully verified plan.
    if matches!(goal.state.as_str(), "active" | "paused")
        && !goal.attempts.iter().any(live)
        && let Some(reason) = spent_budget(goal)
        && !goal.plan.steps.iter().all(|s| passed(goal, &s.id))
    {
        goal.state = "exhausted".into();
        goal.summary = Some(reason);
    }
}

pub struct Claim<'a> {
    pub step_id: &'a str,
    pub task_id: &'a str,
    pub bot_id: &'a str,
    pub bot_name: &'a str,
    pub reason: &'a str,
    pub bot: Option<&'a CrewBotConfig>,
}

pub fn claim(goal: &mut CrewGoal, claim: Claim<'_>) -> Result<()> {
    claim_with_repair_limit(goal, claim, MAX_REPAIR_ATTEMPTS)
}

pub fn claim_with_repair_limit(
    goal: &mut CrewGoal,
    claim: Claim<'_>,
    max_repair_attempts: usize,
) -> Result<()> {
    if goal.state != "active" {
        return Err(busy(
            "The goal is no longer active. Read its current state.",
        ));
    }
    let step = goal
        .plan
        .steps
        .iter()
        .find(|s| s.id == claim.step_id)
        .ok_or_else(|| invalid("Choose a step from the current goal."))?;
    line(claim.reason, "decision reason", 500)?;
    line(claim.task_id, "task ID", 200)?;
    line(claim.bot_id, "bot ID", 200)?;
    line(claim.bot_name, "bot name", 200)?;
    secret_check(&(claim.reason, claim.bot_name, claim.bot_id))?;
    if goal.attempts.iter().any(|a| a.task_id == claim.task_id) {
        return Err(busy("This task ID already belongs to an attempt."));
    }
    if step.kind == "review" && upstream_work_authors(goal, &step.id).contains(claim.bot_id) {
        return Err(invalid(
            "The reviewer must be independent from the upstream work author.",
        ));
    }
    if let Some(dep) = step.depends_on.iter().find(|dep| !passed(goal, dep)) {
        return Err(busy(format!(
            "Finish prerequisite {dep} before starting {}.",
            step.id
        )));
    }
    let repair_cap = if max_repair_attempts == 0 {
        MAX_REPAIR_ATTEMPTS
    } else {
        max_repair_attempts
    };
    if let Some(reason) = spent_budget_with(goal, repair_cap) {
        return Err(busy(reason));
    }
    let affected = plan::affected(&goal.plan, &step.id);
    if goal
        .attempts
        .iter()
        .any(|a| live(a) && affected.contains(a.step_id.as_str()))
    {
        return Err(busy(
            "This step or a dependent step already has a worker. Wait for its result.",
        ));
    }
    let stamp = now();
    if passed(goal, &step.id) {
        // Only a currently failed check or review can reopen its own upstream work.
        if step.kind != "work" || !needs_repair(goal, &step.id) {
            return Err(busy(
                "This step already passed. Continue with the next ready step.",
            ));
        }
        if repair_attempts(goal, &step.id) >= repair_cap {
            return Err(busy(format!(
                "Step {} exhausted its limit of {repair_cap} repair attempts. Review the evidence before starting a new goal.",
                step.id
            )));
        }
        for attempt in &mut goal.attempts {
            if affected.contains(attempt.step_id.as_str()) && attempt.superseded_at.is_none() {
                attempt.superseded_at = Some(stamp.clone());
            }
        }
    }
    let attempt_number = goal
        .attempts
        .iter()
        .filter(|a| a.step_id == step.id)
        .count() as u32
        + 1;
    goal.attempts.push(CrewGoalAttempt {
        task_id: claim.task_id.into(),
        step_id: step.id.clone(),
        attempt_number: Some(attempt_number),
        bot_id: claim.bot_id.into(),
        bot_name: claim.bot_name.into(),
        reason: claim.reason.into(),
        wait_reason: None,
        provider: claim.bot.map(|bot| crate::redact(&bot.provider)),
        model: claim.bot.map(|bot| crate::redact(&bot.model)),
        effort: claim
            .bot
            .and_then(|bot| crate::routing::effort::bot_effort_wire(bot.effort).map(str::to_owned)),
        state: "queued".into(),
        queued_at: stamp.clone(),
        started_at: None,
        ended_at: None,
        evidence: None,
        writer_head: None,
        superseded_at: None,
    });
    goal.updated_at = stamp;
    Ok(())
}

/// Only terminal results count as evidence. A late result cannot resurrect a cancelled worker.
pub fn mark(
    goal: &mut CrewGoal,
    task_id: &str,
    state: &str,
    evidence: Option<&str>,
) -> Result<bool> {
    let Some(attempt) = goal.attempts.iter_mut().find(|a| a.task_id == task_id) else {
        return Ok(false);
    };
    if state == "running" && attempt.state != "queued" {
        return Err(busy("This goal attempt is no longer queued."));
    }
    if !live(attempt) || attempt.state == state {
        return Ok(false);
    }
    let stamp = now();
    let excerpt = evidence
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| crate::redact(s).chars().take(2000).collect::<String>());
    match state {
        "running" => {
            attempt.started_at = Some(stamp.clone());
            attempt.evidence = excerpt;
        }
        "succeeded" | "failed" | "cancelled" | "interrupted" => {
            if state == "succeeded" && (attempt.started_at.is_none() || excerpt.is_none()) {
                return Err(invalid(
                    "A successful step requires a recorded start and result evidence.",
                ));
            }
            attempt.ended_at = Some(stamp.clone());
            attempt.evidence = excerpt;
        }
        _ => return Err(invalid("Unknown goal attempt state.")),
    }
    attempt.state = state.into();
    goal.updated_at = stamp;
    settle_budget(goal);
    Ok(true)
}

pub fn control(goal: &mut CrewGoal, action: &str, summary: Option<&str>) -> Result<()> {
    let stamp = now();
    let state = match (goal.state.as_str(), action) {
        ("active", "pause") => {
            goal.summary = summary
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|text| crate::redact(text).chars().take(2000).collect());
            "paused"
        }
        ("paused", "resume") => {
            goal.summary = None;
            "active"
        }
        ("planning" | "active" | "paused", "stop") => {
            goal.summary = None;
            for attempt in goal.attempts.iter_mut().filter(|a| live(a)) {
                attempt.state = "cancelled".into();
                attempt.ended_at = Some(stamp.clone());
                attempt.evidence = Some("Stopped by the person running this goal.".into());
            }
            "stopped"
        }
        ("active", "complete") => {
            if let Some(step) = goal.plan.steps.iter().find(|s| !passed(goal, &s.id)) {
                return Err(busy(format!(
                    "Step {} still needs current passing evidence.",
                    step.id
                )));
            }
            let text = summary
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().count() <= 2000)
                .ok_or_else(|| invalid("Supply a completion summary of up to 2000 characters."))?;
            secret_check(&text)?;
            goal.summary = Some(text.into());
            "completed"
        }
        (_, "pause" | "resume" | "stop" | "complete") => {
            return Err(busy(
                "This action no longer applies. Read the current goal.",
            ));
        }
        _ => return Err(invalid("Unknown goal action.")),
    };
    goal.state = state.into();
    goal.updated_at = stamp;
    Ok(())
}

/// A result belongs to its exact tested revision. Preserve history and invalidate only
/// the affected gates and their dependents. Keep independent work available to the lead.
pub fn invalidate_revision(goal: &mut CrewGoal, head: &str) -> Result<bool> {
    if goal.state != "active" {
        return Err(busy("The goal is no longer active."));
    }
    if !is_commit(head) {
        return Err(invalid("Use the full commit ID for the current checkout."));
    }
    let expected = format!("Verified HEAD {head}");
    let mut affected = std::collections::BTreeSet::new();
    for step in &goal.plan.steps {
        if step.kind != "work"
            && goal.attempts.iter().any(|a| {
                a.step_id == step.id
                    && a.state == "succeeded"
                    && a.superseded_at.is_none()
                    && a.evidence.as_deref().and_then(|text| text.lines().next())
                        != Some(expected.as_str())
            })
        {
            affected.extend(plan::affected(&goal.plan, &step.id));
        }
    }
    let stamp = now();
    let mut changed = false;
    for attempt in &mut goal.attempts {
        if affected.contains(attempt.step_id.as_str()) && attempt.superseded_at.is_none() {
            attempt.superseded_at = Some(stamp.clone());
            changed = true;
        }
        // A CI wait has no worker to send a terminal result. Retire it here, preserving
        // the receipt and invalidating the wait token. A write in flight must still drain.
        if attempt.superseded_at.is_some()
            && attempt.state == "running"
            && attempt.bot_id == "chief"
            && attempt
                .evidence
                .as_deref()
                .is_some_and(|s| s.starts_with("Waiting for CI "))
            && goal
                .plan
                .steps
                .iter()
                .any(|s| s.id == attempt.step_id && s.kind == "delivery")
        {
            attempt.state = "interrupted".into();
            attempt.ended_at = Some(stamp.clone());
            changed = true;
        }
    }
    if !changed {
        return Ok(false);
    }
    goal.updated_at = stamp;
    settle_budget(goal);
    Ok(true)
}

/// When a `"work"` step produces a new candidate revision after a `"review"` (or `"check"`)
/// already passed, supersede downstream review/check/delivery gates that verified an older
/// candidate so the new candidate must be re-reviewed before delivery.
pub fn invalidate_candidate_revision(
    goal: &mut CrewGoal,
    work_step_id: &str,
    candidate_rev: &str,
) -> Result<bool> {
    if goal.state != "active" {
        return Err(busy("The goal is no longer active."));
    }
    if !goal
        .plan
        .steps
        .iter()
        .any(|s| s.id == work_step_id && s.kind == "work")
    {
        return Err(invalid("Choose a work step from the current goal."));
    }
    if !is_commit(candidate_rev) {
        return Err(invalid(
            "Use the full commit ID for the candidate revision.",
        ));
    }
    let expected = format!("Verified HEAD {candidate_rev}");
    let downstream = plan::affected(&goal.plan, work_step_id);
    let mut affected = BTreeSet::new();
    for step in &goal.plan.steps {
        if step.id != work_step_id
            && step.kind != "work"
            && downstream.contains(step.id.as_str())
            && goal.attempts.iter().any(|a| {
                a.step_id == step.id
                    && a.state == "succeeded"
                    && a.superseded_at.is_none()
                    && a.evidence.as_deref().and_then(|text| text.lines().next())
                        != Some(expected.as_str())
            })
        {
            affected.extend(plan::affected(&goal.plan, &step.id));
        }
    }
    let stamp = now();
    let mut changed = false;
    for attempt in &mut goal.attempts {
        if affected.contains(attempt.step_id.as_str()) && attempt.superseded_at.is_none() {
            attempt.superseded_at = Some(stamp.clone());
            changed = true;
        }
        if attempt.superseded_at.is_some()
            && attempt.state == "running"
            && attempt.bot_id == "chief"
            && attempt
                .evidence
                .as_deref()
                .is_some_and(|s| s.starts_with("Waiting for CI "))
            && goal
                .plan
                .steps
                .iter()
                .any(|s| s.id == attempt.step_id && s.kind == "delivery")
        {
            attempt.state = "interrupted".into();
            attempt.ended_at = Some(stamp.clone());
            changed = true;
        }
    }
    if !changed {
        return Ok(false);
    }
    goal.updated_at = stamp;
    settle_budget(goal);
    Ok(true)
}

/// Bind the immutable history to the engine selection used by the channel at launch.
/// These names are snapshots. Later edits to a roster cannot rewrite them.
pub fn start_bot(
    goal: &mut CrewGoal,
    task_id: &str,
    evidence: Option<&str>,
    provider: &str,
    selection: &ModelSelection,
) -> Result<()> {
    if !mark(goal, task_id, "running", evidence)? {
        return Err(busy("This goal attempt is no longer queued."));
    }
    let attempt = goal
        .attempts
        .iter_mut()
        .find(|a| a.task_id == task_id)
        .ok_or_else(|| invalid("Unknown goal attempt."))?;
    if attempt.superseded_at.is_some() {
        return Err(busy(
            "The evidence for this queued step changed. Replan from the current revision.",
        ));
    }
    attempt.provider = Some(crate::redact(provider));
    attempt.model = selection.model.as_deref().map(crate::redact);
    attempt.effort = selection.effort.as_deref().map(crate::redact);
    Ok(())
}

#[cfg(test)]
mod policy_tests;
