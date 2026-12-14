//! Goal steps are durable intent. A claim reserves one attempt before the channel queues a bot.
//! Observations are accepted only for that attempt, never for a later retry of the same step.

mod plan;
mod store_ext;

pub use store_ext::CrewGoalStore;

use orbyn_contracts::{CrewBotConfig, CrewGoal, CrewGoalAttempt, CrewGoalPlan, ModelSelection};
use serde::Serialize;

use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

const MAX_UNSUCCESSFUL: usize = 3;
// Rechecking a new revision is not a failed retry. Bound the entire persisted history
// separately, allowing five records per step even for a maximum-size plan.
pub(crate) const MAX_HISTORY: usize = 120;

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
    super::refuse_secret(&serde_json::to_value(value)?)
        .map_err(|_| invalid("Remove secrets from goal fields before continuing."))
}

pub(crate) fn new(plan: CrewGoalPlan, origin: Option<String>) -> Result<CrewGoal> {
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

fn live(attempt: &CrewGoalAttempt) -> bool {
    matches!(attempt.state.as_str(), "queued" | "running")
}

fn passed(goal: &CrewGoal, id: &str) -> bool {
    goal.attempts
        .iter()
        .any(|a| a.step_id == id && a.state == "succeeded" && a.superseded_at.is_none())
}

fn spent_budget(goal: &CrewGoal) -> Option<String> {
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

pub(crate) struct Claim<'a> {
    pub step_id: &'a str,
    pub task_id: &'a str,
    pub bot_id: &'a str,
    pub bot_name: &'a str,
    pub reason: &'a str,
    pub bot: Option<&'a CrewBotConfig>,
}

pub(crate) fn claim(goal: &mut CrewGoal, claim: Claim<'_>) -> Result<()> {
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
    if let Some(dep) = step.depends_on.iter().find(|dep| !passed(goal, dep)) {
        return Err(busy(format!(
            "Finish prerequisite {dep} before starting {}.",
            step.id
        )));
    }
    if let Some(reason) = spent_budget(goal) {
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
        let needs_repair = goal.plan.steps.iter().any(|s| {
            matches!(s.kind.as_str(), "check" | "review")
                && affected.contains(s.id.as_str())
                && goal
                    .attempts
                    .iter()
                    .rev()
                    .find(|a| a.step_id == s.id)
                    .is_some_and(|a| a.state == "failed" && a.superseded_at.is_none())
        });
        if step.kind != "work" || !needs_repair {
            return Err(busy(
                "This step already passed. Continue with the next ready step.",
            ));
        }
        for attempt in &mut goal.attempts {
            if affected.contains(attempt.step_id.as_str()) && attempt.superseded_at.is_none() {
                attempt.superseded_at = Some(stamp.clone());
            }
        }
    }
    goal.attempts.push(CrewGoalAttempt {
        task_id: claim.task_id.into(),
        step_id: step.id.clone(),
        bot_id: claim.bot_id.into(),
        bot_name: claim.bot_name.into(),
        reason: claim.reason.into(),
        wait_reason: None,
        provider: claim.bot.map(|bot| super::redact(&bot.provider)),
        model: claim.bot.map(|bot| super::redact(&bot.model)),
        effort: claim
            .bot
            .and_then(|bot| super::profile::bot_effort_wire(bot.effort).map(str::to_owned)),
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
pub(crate) fn mark(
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
        .map(|s| super::redact(s).chars().take(2000).collect::<String>());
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

pub(crate) fn control(goal: &mut CrewGoal, action: &str, summary: Option<&str>) -> Result<()> {
    let stamp = now();
    let state = match (goal.state.as_str(), action) {
        ("active", "pause") => {
            goal.summary = summary
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|text| super::redact(text).chars().take(2000).collect());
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
pub(crate) fn invalidate_revision(goal: &mut CrewGoal, head: &str) -> Result<bool> {
    if goal.state != "active" {
        return Err(busy("The goal is no longer active."));
    }
    if !crate::source_control::forge::crew::is_commit(head) {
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

/// Bind the immutable history to the engine selection used by the channel at launch.
/// These names are snapshots. Later edits to a roster cannot rewrite them.
pub(crate) fn start_bot(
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
    attempt.provider = Some(super::redact(provider));
    attempt.model = selection.model.as_deref().map(super::redact);
    attempt.effort = selection.effort.as_deref().map(super::redact);
    Ok(())
}

impl crate::app::Core {
    /// Read-only snapshot, with no scheduler or service lock held across a database access.
    pub(crate) fn crew_goal_snapshot(&self, thread_id: &str) -> Result<Option<CrewGoal>> {
        let Some(mut goal) = self.store.crew_goal(thread_id)? else {
            return Ok(None);
        };
        if goal.attempts.iter().any(live) {
            let limit = self
                .store
                .thread(thread_id)
                .ok()
                .and_then(|thread| self.ready_team_profile_for_thread(&thread))
                .map(|profile| profile.max_parallel_bots.max(1));
            self.crew_bot_drain
                .describe_goal_waits(thread_id, &mut goal.attempts, limit);
        }
        Ok(Some(goal))
    }
}
