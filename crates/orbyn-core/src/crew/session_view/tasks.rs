//! Shared task verification readings and step helpers for the session view.

use std::collections::BTreeMap;

use orbyn_contracts::{
    CrewGoal, CrewGoalAttempt, CrewGoalPlan, ProjectCrewProfile, SessionAttempt, SessionCheckpoint,
    SessionTask,
};

use super::fields::task_facts;
use super::workers::non_empty;
use crate::app::Core;
use crate::error::Result;

pub(super) fn step_passed(attempts: &[CrewGoalAttempt], step_id: &str) -> bool {
    attempts
        .iter()
        .any(|a| a.step_id == step_id && a.state == "succeeded" && a.superseded_at.is_none())
}

fn step_has_evidence(attempts: &[CrewGoalAttempt], step_id: &str) -> bool {
    attempts.iter().any(|a| {
        a.step_id == step_id
            && a.state == "succeeded"
            && a.superseded_at.is_none()
            && non_empty(a.evidence.as_deref()).is_some()
    })
}

fn latest_attempt<'a>(
    attempts: &'a [CrewGoalAttempt],
    step_id: &str,
) -> Option<&'a CrewGoalAttempt> {
    attempts
        .iter()
        .filter(|a| a.step_id == step_id)
        .max_by_key(|a| (a.queued_at.as_str(), a.task_id.as_str()))
}

/// The verification reading for one shared step. A checklist alone is never `verified`:
/// `verified` needs the required check/review steps passed for the current revision; a completed
/// step whose required checks have not arrived is `pending`; a completed step with no recorded
/// evidence is `unknown`; a superseded pass is `stale`.
pub(crate) fn task_verification(
    plan: &CrewGoalPlan,
    attempts: &[CrewGoalAttempt],
    step_id: &str,
) -> &'static str {
    let Some(step) = plan.steps.iter().find(|s| s.id == step_id) else {
        return "not_required";
    };
    let affected = crate::crew::goal::plan::affected(plan, step_id);
    let required: Vec<&str> = plan
        .steps
        .iter()
        .filter(|s| {
            s.id != step_id
                && matches!(s.kind.as_str(), "check" | "review")
                && affected.contains(s.id.as_str())
        })
        .map(|s| s.id.as_str())
        .collect();
    let failed = |id: &str| {
        latest_attempt(attempts, id)
            .is_some_and(|a| a.superseded_at.is_none() && a.state == "failed")
    };
    let stale = |id: &str| {
        attempts
            .iter()
            .any(|a| a.step_id == id && a.state == "succeeded" && a.superseded_at.is_some())
    };
    let superseded_attempt =
        |id: &str| latest_attempt(attempts, id).is_some_and(|a| a.superseded_at.is_some());
    if matches!(step.kind.as_str(), "check" | "review") {
        if step_passed(attempts, step_id) {
            return "verified";
        }
        if stale(step_id) {
            return "stale";
        }
        if failed(step_id) {
            return "failed";
        }
        return "pending";
    }
    if required.is_empty() {
        if !step_passed(attempts, step_id) {
            return "not_required";
        }
        return if step_has_evidence(attempts, step_id) {
            "not_required"
        } else {
            "unknown"
        };
    }
    if required.iter().all(|id| step_passed(attempts, id)) {
        return "verified";
    }
    if step_passed(attempts, step_id) && !step_has_evidence(attempts, step_id) {
        return "unknown";
    }
    if required
        .iter()
        .any(|id| stale(id) || superseded_attempt(id))
    {
        return "stale";
    }
    if required.iter().any(|id| failed(id)) {
        return "failed";
    }
    "pending"
}

/// Shared task rows for the session view and the Chief monitoring route: the goal's durable
/// steps with blocked-by, owner, per-attempt history, verification reading and latest brief/scope
/// facts. Read-only; the same builder serves both reads so notice inputs never diverge.
pub(super) fn session_shared_tasks(
    core: &Core,
    goal: Option<&CrewGoal>,
    profile: Option<&ProjectCrewProfile>,
    task_workers: &BTreeMap<String, String>,
    checkpoints: &BTreeMap<String, SessionCheckpoint>,
) -> Result<Vec<SessionTask>> {
    // 2. Shared tasks: the goal's durable steps. Chief plan and bot-local to-dos are separate.
    let profile_checks: Vec<String> = profile
        .as_ref()
        .map(|profile| profile.checks.clone())
        .unwrap_or_default();
    let shared_tasks: Vec<SessionTask> = match goal {
        None => Vec::new(),
        Some(goal) => goal
            .plan
            .steps
            .iter()
            .map(|step| -> Result<SessionTask> {
                let passed = step_passed(&goal.attempts, &step.id);
                let live = goal.attempts.iter().any(|a| {
                    a.step_id == step.id
                        && a.superseded_at.is_none()
                        && matches!(a.state.as_str(), "queued" | "running")
                });
                let blocked_by: Vec<String> = step
                    .depends_on
                    .iter()
                    .filter(|dep| !step_passed(&goal.attempts, dep))
                    .cloned()
                    .collect();
                // A task held for a person (for example after a crash-loop hold) is exposed as its
                // own state, not flattened into pending/blocked: the UI must suppress queue Resume
                // while its task is held.
                let held = goal
                    .attempts
                    .iter()
                    .rev()
                    .find(|attempt| attempt.step_id == step.id && attempt.superseded_at.is_none())
                    .and_then(|attempt| core.store.crew_task(&attempt.task_id).ok().flatten())
                    .is_some_and(|task| task.state == "needs_person");
                let state = if passed {
                    "completed"
                } else if held {
                    "needs_person"
                } else if live {
                    "in_progress"
                } else if !blocked_by.is_empty() {
                    "blocked"
                } else {
                    "pending"
                };
                let attempts: Vec<SessionAttempt> = goal
                    .attempts
                    .iter()
                    .filter(|a| a.step_id == step.id)
                    .enumerate()
                    .map(|(idx, a)| SessionAttempt {
                        task_id: a.task_id.clone(),
                        bot_id: a.bot_id.clone(),
                        bot_name: a.bot_name.clone(),
                        state: a.state.clone(),
                        attempt_number: a.attempt_number.or(Some(idx as u32 + 1)),
                        queued_at: non_empty(Some(&a.queued_at)).map(str::to_owned),
                        worker_thread_id: task_workers.get(&a.task_id).cloned(),
                        started_at: a.started_at.clone(),
                        ended_at: a.ended_at.clone(),
                        evidence: a.evidence.clone(),
                        superseded: a.superseded_at.is_some(),
                        writer_head: a.writer_head.clone(),
                        checkpoint: checkpoints.get(&a.task_id).cloned(),
                    })
                    .collect();
                let owner = goal
                    .attempts
                    .iter()
                    .rev()
                    .find(|a| a.step_id == step.id && a.superseded_at.is_none());
                // Brief, scope and revision facts come from the latest attempt's own task.
                let facts = task_facts(core, goal, step, &profile_checks)?;
                Ok(SessionTask {
                    id: step.id.clone(),
                    title: step.title.clone(),
                    kind: step.kind.clone(),
                    state: state.to_owned(),
                    depends_on: step.depends_on.clone(),
                    blocked_by,
                    owner_bot_id: owner.map(|a| a.bot_id.clone()),
                    owner_bot_name: owner.map(|a| a.bot_name.clone()),
                    verification: task_verification(&goal.plan, &goal.attempts, &step.id)
                        .to_owned(),
                    brief: facts.brief,
                    write_scope: facts.write_scope,
                    planned_role: facts.planned_role.map(str::to_owned),
                    planned_owner: None,
                    task_revision: Some(goal.updated_at.clone()),
                    candidate_revision: facts.candidate_revision,
                    acceptance_checks: facts.acceptance_checks,
                    attempts,
                    progress: None,
                })
            })
            .collect::<Result<Vec<_>>>()?,
    };
    Ok(shared_tasks)
}
