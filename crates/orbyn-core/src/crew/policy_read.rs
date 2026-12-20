//! Order 5 P0 read-only projection: policy, task turns and closed stop/pause codes.
//!
//! Pure derivations from records the session/channel reads already load. Nothing here writes,
//! starts a run, changes a policy/default or fabricates a cause: unknown facts stay `None` and
//! free-text summaries remain authoritative detail.

use orbyn_contracts::{
    CrewExecutionPolicy, CrewGoal, CrewGoalAttempt, CrewGoalStatusRead, CrewPolicyRead,
    CrewStopCode, ProjectCrewProfile,
};

use crate::app::Core;

/// Exact evidence sentence written when a person stops a goal (`orbyn-crew::goal::control`).
pub(crate) const HUMAN_STOP_EVIDENCE: &str = "Stopped by the person running this goal.";

/// The project policy read (saved/effective/fallback/turn window/ceiling) from the profile.
pub(crate) fn project_policy(profile: &ProjectCrewProfile) -> CrewPolicyRead {
    profile.policy_read()
}

/// Launch facts a worker read may expose: the live launch while it runs, or a bounded
/// last-launch snapshot retained when the run ended / an admission turn-budget pause occurred.
/// The snapshot is persisted (bounded to 256 tasks) and restored across daemon restarts.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LaunchRead {
    pub execution_policy: CrewExecutionPolicy,
    pub turn_budget: u32,
    pub turns_used: u32,
    pub turn_budget_hit: bool,
}

/// Worker policy is the current project read only when the launch snapshot's effective policy
/// and turn budget equal the current profile, so those fields are also launch facts. Goal
/// attempts and mid-run edits return `None`; a persisted snapshot survives restart.
pub(crate) fn worker_policy(
    profile: Option<&ProjectCrewProfile>,
    launch: Option<&LaunchRead>,
) -> Option<CrewPolicyRead> {
    let profile = profile?;
    let launch = launch?;
    (launch.execution_policy == profile.effective_execution_policy()
        && launch.turn_budget == profile.turn_budget)
        .then(|| profile.policy_read())
}

/// Effective turns toward the task window: live `turns_used + step_count - 1`, or the retained
/// launch snapshot. Never the channel task's window/launch counter (a different quantity that
/// resets on Continue); absent when no snapshot exists (e.g. goal attempts or after restart).
pub(crate) fn worker_turns_used(launch: Option<&LaunchRead>) -> Option<u32> {
    launch.map(|launch| launch.turns_used)
}

/// Closed stop/pause cause for a worker, only from facts that actually distinguish it.
/// Priority: in-memory stall pause cause, live turn-budget hit, exact closed status label, then
/// the human-stop evidence on a goal attempt. Unknown labels and interrupted-only attempts stay
/// `None`; `paused_for_owner`/`retry_exhausted` are not derivable from this read today.
pub(crate) fn worker_stop_code(
    status_label: &str,
    attempt: Option<&CrewGoalAttempt>,
    stall_cause: Option<&str>,
    turn_budget_hit: bool,
) -> Option<CrewStopCode> {
    if let Some(cause) = stall_cause {
        return Some(stall_code(cause));
    }
    if turn_budget_hit {
        return Some(CrewStopCode::TurnBudget);
    }
    match status_label {
        "Stopped · turn budget" => return Some(CrewStopCode::TurnBudget),
        "Stopped · repeated failure" => return Some(CrewStopCode::RepeatedFailure),
        "Stopped · unacknowledged stall" => return Some(CrewStopCode::UnacknowledgedStall),
        "Stopped · write outcome unknown" => return Some(CrewStopCode::WriteOutcomeUnknown),
        "Stopped · stalled" => return Some(CrewStopCode::Stalled),
        "Needs person · automatic resume paused" => return Some(CrewStopCode::RestartInterrupted),
        "Failed" => return Some(CrewStopCode::Failed),
        "Stopped" => {
            return Some(if attempt.is_some_and(is_human_stopped_attempt) {
                CrewStopCode::StoppedByYou
            } else {
                CrewStopCode::Stopped
            });
        }
        _ => {}
    }
    None
}

fn is_human_stopped_attempt(attempt: &CrewGoalAttempt) -> bool {
    attempt
        .evidence
        .as_deref()
        .is_some_and(|evidence| evidence.contains(HUMAN_STOP_EVIDENCE))
}

fn stall_code(cause: &str) -> CrewStopCode {
    match cause {
        "repeated_failure" => CrewStopCode::RepeatedFailure,
        "unacknowledged_stall" => CrewStopCode::UnacknowledgedStall,
        "write_outcome_unknown" => CrewStopCode::WriteOutcomeUnknown,
        _ => CrewStopCode::Stalled,
    }
}

/// Reads an in-memory stall cause for a task, when one is recorded (never persisted; after
/// restart the exact closed status label still maps).
pub(crate) fn worker_stall_cause(core: &Core, task: Option<&str>) -> Option<&'static str> {
    let task = task?;
    let reg = core
        .crew
        .channel_runs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reg.stall_episodes
        .get(task)
        .and_then(|state| state.pause.as_ref())
        .map(|pause| pause.cause)
}

/// Reads the live launch entry (keyed by worker child thread first, then task id) or the
/// bounded retained last-launch snapshot for a task. `None` when neither exists.
pub(crate) fn launch_read(
    core: &Core,
    worker: Option<&str>,
    task: Option<&str>,
) -> Option<LaunchRead> {
    let reg = core
        .crew
        .channel_runs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let active = worker
        .and_then(|worker| reg.active_by_child.get(worker))
        .or_else(|| {
            task.and_then(|task| reg.active_by_child.values().find(|run| run.task_id == task))
        });
    if let Some(active) = active {
        return Some(LaunchRead {
            execution_policy: active.execution_policy.clone(),
            turn_budget: active.turn_budget,
            turns_used: active
                .turns_used
                .saturating_add(active.step_count.saturating_sub(1)),
            turn_budget_hit: active.turn_budget_hit,
        });
    }
    let task = task?;
    reg.last_launch_turns(task).map(|last| LaunchRead {
        execution_policy: last.execution_policy,
        turn_budget: last.turn_budget,
        turns_used: last.turns_used,
        turn_budget_hit: last.turn_budget_hit,
    })
}

/// Minimal honest goal pause/stop read. Only closed summary prefixes and stored human-stop
/// evidence are classified; anything else leaves the code `None` while the stored state and
/// free-text summary stay visible.
pub(crate) fn goal_status_read(goal: &CrewGoal) -> CrewGoalStatusRead {
    let state = goal.state.clone();
    let (pause_code, stop_code) = match goal.state.as_str() {
        "paused" => (goal_pause_code(goal.summary.as_deref()), None),
        "stopped" => (
            None,
            Some(if goal.attempts.iter().any(is_human_stopped_attempt) {
                CrewStopCode::StoppedByYou
            } else {
                CrewStopCode::Stopped
            }),
        ),
        "exhausted" => (None, Some(CrewStopCode::AttemptBudgetExhausted)),
        _ => (None, None),
    };
    CrewGoalStatusRead {
        state,
        pause_code,
        stop_code,
    }
}

fn goal_pause_code(summary: Option<&str>) -> Option<CrewStopCode> {
    let summary = summary?.trim();
    if summary.is_empty() {
        return None;
    }
    if summary.starts_with("wake_ceiling_reached") {
        return Some(CrewStopCode::WakeCeilingReached);
    }
    if summary.contains("no_progress_after_corrective_turn") {
        return Some(CrewStopCode::NoProgressAfterCorrectiveTurn);
    }
    if summary.contains("advance=invalid_plan") {
        return Some(CrewStopCode::InvalidPlan);
    }
    if summary.contains("advance=exhausted") {
        return Some(CrewStopCode::AttemptBudgetExhausted);
    }
    if summary.contains("advance=blocked; reason=stale_wait") {
        return Some(CrewStopCode::StaleWait);
    }
    if summary.contains("missing_wake_condition") {
        return Some(CrewStopCode::MissingWakeCondition);
    }
    if let Some(stall) = summary.strip_prefix("stall pause:") {
        let cause = stall.split(';').next().unwrap_or("").trim();
        return Some(stall_code(cause));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn goal(state: &str, summary: Option<&str>, attempts: serde_json::Value) -> CrewGoal {
        serde_json::from_value(json!({
            "id": "goal-policy",
            "state": state,
            "created_at": "2026-12-18T00:00:00Z",
            "updated_at": "2026-12-18T00:00:01Z",
            "summary": summary,
            "plan": {"objective": "o", "acceptance": "a", "delivery": "patch", "steps": [
                {"id": "dates", "title": "D", "kind": "work", "depends_on": []},
                {"id": "verify", "title": "V", "kind": "check", "depends_on": ["dates"]},
                {"id": "review", "title": "R", "kind": "review", "depends_on": ["dates"]}
            ]},
            "attempts": attempts
        }))
        .unwrap()
    }

    fn attempt(evidence: &str) -> serde_json::Value {
        json!({
            "task_id": "task-1", "step_id": "dates", "bot_id": "builder", "bot_name": "Builder",
            "reason": "work", "state": "cancelled", "queued_at": "2026-12-18T00:00:00Z",
            "evidence": evidence
        })
    }

    #[test]
    fn policy_read_preserves_unknown_and_marks_only_unsupported_fallback() {
        // A new/unconfigured profile pins continuous: saved and effective agree, no fallback.
        let mut profile = ProjectCrewProfile::unconfigured("p-1");
        let read = profile.policy_read();
        assert_eq!(read.saved_policy, Some(CrewExecutionPolicy::continuous()));
        assert_eq!(read.effective_policy, CrewExecutionPolicy::continuous());
        assert!(!read.fallback);
        assert_eq!(read.turn_budget, 20);
        assert_eq!(read.chief_wake_ceiling, 20);

        let legacy: ProjectCrewProfile =
            serde_json::from_str(r#"{"project_id":"p-1","turn_budget":40}"#).unwrap();
        let read = legacy.policy_read();
        assert!(read.saved_policy.is_none());
        assert!(!read.fallback);
        assert_eq!(read.turn_budget, 40);
        assert_eq!(read.chief_wake_ceiling, 40);

        let unknown: ProjectCrewProfile = serde_json::from_str(
            r#"{"project_id":"p-1","turn_budget":40,"chief_wake_ceiling":30,"execution_policy":{"version":2,"mode":"adaptive"}}"#,
        )
        .unwrap();
        let read = unknown.policy_read();
        let saved = read.saved_policy.clone().expect("saved policy preserved");
        assert_eq!(saved.version, 2);
        assert_eq!(saved.mode.label(), "adaptive");
        assert_eq!(read.effective_policy, CrewExecutionPolicy::default());
        assert!(
            read.fallback,
            "unsupported saved policy falls back to finite"
        );
        assert_eq!(read.turn_budget, 40);
        assert_eq!(read.chief_wake_ceiling, 30);

        // A legacy omission stays finite (saved absent, effective finite, not a fallback).
        profile.execution_policy = None;
        let read = profile.policy_read();
        assert!(read.saved_policy.is_none());
        assert_eq!(read.effective_policy, CrewExecutionPolicy::default());
        assert!(!read.fallback);
    }

    #[test]
    fn worker_turns_come_from_the_live_or_retained_launch_snapshot_never_a_window_counter() {
        assert_eq!(worker_turns_used(None), None);
        let launch = LaunchRead {
            execution_policy: CrewExecutionPolicy::default(),
            turn_budget: 20,
            turns_used: 20,
            turn_budget_hit: true,
        };
        assert_eq!(worker_turns_used(Some(&launch)), Some(20));
        let mut profile = ProjectCrewProfile::unconfigured("p-1");
        profile.execution_policy = Some(CrewExecutionPolicy::default());
        assert!(worker_policy(Some(&profile), Some(&launch)).is_some());
        profile.turn_budget = 30;
        assert!(
            worker_policy(Some(&profile), Some(&launch)).is_none(),
            "mid-run edit hides worker policy"
        );
        profile.turn_budget = 20;
        profile.execution_policy = None;
        assert!(
            worker_policy(Some(&profile), Some(&launch)).is_some(),
            "legacy effective finite matches the launch"
        );
        profile.execution_policy = Some(CrewExecutionPolicy::continuous());
        assert!(
            worker_policy(Some(&profile), Some(&launch)).is_none(),
            "new-profile continuous default does not match a finite launch"
        );
        let mismatch = LaunchRead {
            execution_policy: CrewExecutionPolicy::default(),
            turn_budget: 20,
            turns_used: 3,
            turn_budget_hit: false,
        };
        let mut continuous = ProjectCrewProfile::unconfigured("p-1");
        continuous.execution_policy = Some(CrewExecutionPolicy {
            version: 1,
            mode: orbyn_contracts::CrewExecutionMode::Continuous,
        });
        assert!(worker_policy(Some(&continuous), Some(&mismatch)).is_none());
    }

    #[test]
    fn worker_stop_codes_map_only_closed_labels_causes_and_human_evidence() {
        assert_eq!(
            worker_stop_code("Stopped · turn budget", None, None, false),
            Some(CrewStopCode::TurnBudget)
        );
        assert_eq!(
            worker_stop_code("Working", None, None, true),
            Some(CrewStopCode::TurnBudget)
        );
        assert_eq!(
            worker_stop_code("Stopped · repeated failure", None, None, false),
            Some(CrewStopCode::RepeatedFailure)
        );
        assert_eq!(
            worker_stop_code("Stopped · unacknowledged stall", None, None, false),
            Some(CrewStopCode::UnacknowledgedStall)
        );
        assert_eq!(
            worker_stop_code("Stopped · write outcome unknown", None, None, false),
            Some(CrewStopCode::WriteOutcomeUnknown)
        );
        assert_eq!(
            worker_stop_code("Stopped · stalled", None, None, false),
            Some(CrewStopCode::Stalled)
        );
        assert_eq!(
            worker_stop_code("Stopped", None, None, false),
            Some(CrewStopCode::Stopped)
        );
        assert_eq!(
            worker_stop_code("Failed", None, None, false),
            Some(CrewStopCode::Failed)
        );
        assert_eq!(
            worker_stop_code("Needs person · automatic resume paused", None, None, false),
            Some(CrewStopCode::RestartInterrupted)
        );
        assert_eq!(worker_stop_code("Working · Bash", None, None, false), None);
        assert_eq!(
            worker_stop_code("Interrupted", None, None, false),
            None,
            "interrupted-only is not a restart code here"
        );
        assert_eq!(worker_stop_code("Needs person", None, None, false), None);
        let human = goal("stopped", None, json!([attempt(HUMAN_STOP_EVIDENCE)]));
        let attempt = &human.attempts[0];
        assert_eq!(
            worker_stop_code("Stopped", Some(attempt), None, false),
            Some(CrewStopCode::StoppedByYou)
        );
        assert_eq!(
            worker_stop_code("Stopped", Some(attempt), Some("repeated_failure"), false),
            Some(CrewStopCode::RepeatedFailure),
            "stall cause wins"
        );
        assert_eq!(
            worker_stop_code("Stopped", None, Some("unacknowledged_stall"), false),
            Some(CrewStopCode::UnacknowledgedStall)
        );
        assert_eq!(
            worker_stop_code("Stopped", None, Some("write_outcome_unknown"), false),
            Some(CrewStopCode::WriteOutcomeUnknown)
        );
        assert_eq!(
            worker_stop_code("Stopped", None, Some("other"), false),
            Some(CrewStopCode::Stalled)
        );
    }

    #[test]
    fn goal_status_maps_only_closed_pause_prefixes_and_human_stop_evidence() {
        let paused = |summary: &str| goal("paused", Some(summary), json!([]));
        assert_eq!(
            goal_status_read(&paused("wake_ceiling_reached: ...")).pause_code,
            Some(CrewStopCode::WakeCeilingReached)
        );
        assert_eq!(goal_status_read(&paused("The lead did not advance the goal after one corrective planning turn (no_progress_after_corrective_turn).")).pause_code, Some(CrewStopCode::NoProgressAfterCorrectiveTurn));
        assert_eq!(goal_status_read(&paused("The stored Crew goal plan is invalid. advance=invalid_plan; code=unknown_dependency")).pause_code, Some(CrewStopCode::InvalidPlan));
        assert_eq!(
            goal_status_read(&paused(
                "The Crew goal has no usable next step. advance=exhausted; failed=[dates]"
            ))
            .pause_code,
            Some(CrewStopCode::AttemptBudgetExhausted)
        );
        assert_eq!(
            goal_status_read(&paused(
                "The Crew goal has a stale wait. advance=blocked; reason=stale_wait; steps=[verify]"
            ))
            .pause_code,
            Some(CrewStopCode::StaleWait)
        );
        assert_eq!(goal_status_read(&paused("The Crew goal is waiting for CI without a scheduled recheck (missing_wake_condition).")).pause_code, Some(CrewStopCode::MissingWakeCondition));
        assert_eq!(
            goal_status_read(&paused(
                "stall pause: repeated_failure; kind=repeated_failure; tool=Bash; count=3"
            ))
            .pause_code,
            Some(CrewStopCode::RepeatedFailure)
        );
        assert_eq!(
            goal_status_read(&paused(
                "stall pause: unacknowledged_stall; kind=stall; tool=Bash; count=3"
            ))
            .pause_code,
            Some(CrewStopCode::UnacknowledgedStall)
        );
        assert_eq!(
            goal_status_read(&paused(
                "stall pause: write_outcome_unknown; kind=repeated_failure; tool=Bash; count=3"
            ))
            .pause_code,
            Some(CrewStopCode::WriteOutcomeUnknown)
        );
        assert_eq!(
            goal_status_read(&paused("A worker was stopped. Resume after reviewing it."))
                .pause_code,
            None,
            "worker-stopped copy stays free text"
        );
        assert_eq!(
            goal_status_read(&paused("Something novel happened")).pause_code,
            None
        );

        let human = goal("stopped", None, json!([attempt(HUMAN_STOP_EVIDENCE)]));
        assert_eq!(
            goal_status_read(&human).stop_code,
            Some(CrewStopCode::StoppedByYou)
        );
        assert_eq!(goal_status_read(&human).pause_code, None);
        let other = goal("stopped", None, json!([attempt("cancelled by service")]));
        assert_eq!(
            goal_status_read(&other).stop_code,
            Some(CrewStopCode::Stopped)
        );
        let exhausted = goal("exhausted", None, json!([attempt("failed")]));
        assert_eq!(
            goal_status_read(&exhausted).stop_code,
            Some(CrewStopCode::AttemptBudgetExhausted)
        );
        let active = goal("active", None, json!([]));
        let read = goal_status_read(&active);
        assert_eq!(read.state, "active");
        assert_eq!(read.pause_code, None);
        assert_eq!(read.stop_code, None);
        assert_eq!(
            goal_status_read(&goal("completed", None, json!([]))).stop_code,
            None
        );
        assert_eq!(
            goal_status_read(&goal("planning", None, json!([]))).state,
            "planning"
        );
    }
}
