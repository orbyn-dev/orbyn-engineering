use orbyn_contracts::BotSessionState;

use crate::app::Core;

/// Read-only prior assignment state derived from actual records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PriorAssignment {
    pub task_id: String,
    pub thread_id: String,
    pub state: String,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PriorLookup {
    Found(PriorAssignment),
    Missing,
    Unreadable,
}

fn scheduler_task_state(
    core: &Core,
    thread_id: &str,
    task_id: &str,
) -> Option<(String, Option<String>)> {
    for snap in core.crew.bot_drain.thread_snapshots(thread_id) {
        if snap.active_task_id.as_deref() == Some(task_id) {
            let state = match snap.state {
                BotSessionState::Paused => "paused",
                BotSessionState::Acquiring => "starting",
                BotSessionState::Executing => "running",
                BotSessionState::Compacting => "compacting",
                BotSessionState::Queued => "queued",
                BotSessionState::Retired => "retired",
                BotSessionState::Dormant => continue,
            };
            return Some((state.to_owned(), None));
        }
        if snap.queued_task_ids.iter().any(|id| id == task_id) {
            return Some(("queued".to_owned(), None));
        }
    }
    None
}

fn goal_attempt_state(
    core: &Core,
    thread_id: &str,
    goal_id: Option<&str>,
    task_id: &str,
) -> Result<Option<(String, Option<String>)>, ()> {
    let Some(goal_id) = goal_id else {
        return Ok(None);
    };
    let goal = core.store.crew_goal(thread_id).map_err(|_| ())?;
    let Some(goal) = goal else {
        return Ok(None);
    };
    if goal.id != goal_id {
        return Ok(None);
    }
    let Some(attempt) = goal.attempts.iter().find(|a| a.task_id == task_id) else {
        return Ok(None);
    };
    let state = match attempt.state.as_str() {
        "queued" => "queued",
        "running" => "running",
        "succeeded" => "completed",
        "failed" => "failed",
        "cancelled" => "cancelled",
        "interrupted" => "interrupted",
        _ => "unknown",
    };
    let reason = attempt
        .wait_reason
        .clone()
        .or_else(|| attempt.evidence.clone());
    Ok(Some((state.to_owned(), reason)))
}

/// Looks up the real state of a prior task without mutating any record.
pub(crate) fn prior_assignment(
    core: &Core,
    thread_id: &str,
    goal_id: Option<&str>,
    task_id: &str,
) -> PriorLookup {
    let goal_state = match goal_attempt_state(core, thread_id, goal_id, task_id) {
        Ok(state) => state,
        Err(()) => return PriorLookup::Unreadable,
    };
    let tracked = core.crew.channels.tracked_task_state(thread_id, task_id);
    if let Some((state, reason)) = tracked.as_ref() {
        match state.as_str() {
            "paused" => {
                return PriorLookup::Found(PriorAssignment {
                    task_id: task_id.to_owned(),
                    thread_id: thread_id.to_owned(),
                    state: "paused".to_owned(),
                    reason: reason
                        .clone()
                        .or_else(|| goal_state.as_ref().and_then(|(_, r)| r.clone())),
                });
            }
            "failed" => {
                return PriorLookup::Found(PriorAssignment {
                    task_id: task_id.to_owned(),
                    thread_id: thread_id.to_owned(),
                    state: "failed".to_owned(),
                    reason: reason
                        .clone()
                        .or_else(|| goal_state.as_ref().and_then(|(_, r)| r.clone())),
                });
            }
            "completed" => {
                return PriorLookup::Found(PriorAssignment {
                    task_id: task_id.to_owned(),
                    thread_id: thread_id.to_owned(),
                    state: "completed".to_owned(),
                    reason: reason
                        .clone()
                        .or_else(|| goal_state.as_ref().and_then(|(_, r)| r.clone())),
                });
            }
            _ => {}
        }
    }
    if let Some((state, reason)) = scheduler_task_state(core, thread_id, task_id) {
        return PriorLookup::Found(PriorAssignment {
            task_id: task_id.to_owned(),
            thread_id: thread_id.to_owned(),
            state,
            reason: reason.or_else(|| goal_state.as_ref().and_then(|(_, r)| r.clone())),
        });
    }
    if let Some((state, reason)) = goal_state {
        return PriorLookup::Found(PriorAssignment {
            task_id: task_id.to_owned(),
            thread_id: thread_id.to_owned(),
            state,
            reason,
        });
    }
    match core.store.list_crew_bot_queue_items() {
        Ok(items) if items.iter().any(|item| item.task_id == task_id) => {
            PriorLookup::Found(PriorAssignment {
                task_id: task_id.to_owned(),
                thread_id: thread_id.to_owned(),
                state: "queued".to_owned(),
                reason: None,
            })
        }
        Ok(_) => {
            if tracked.is_some() {
                PriorLookup::Found(PriorAssignment {
                    task_id: task_id.to_owned(),
                    thread_id: thread_id.to_owned(),
                    state: "unknown".to_owned(),
                    reason: Some(
                        "task is tracked but has no live scheduler or queue record".to_owned(),
                    ),
                })
            } else {
                PriorLookup::Missing
            }
        }
        Err(_) => PriorLookup::Unreadable,
    }
}
