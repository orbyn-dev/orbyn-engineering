//! Shared task verification readings and step helpers for the session view.

use orbyn_contracts::{CrewGoalAttempt, CrewGoalPlan};

use super::workers::non_empty;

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
