//! Existing-reservation responses and crash-row recovery for keyed `crew_delegate` dispatch.

use orbyn_contracts::CrewError;
use orbyn_store::{DISPATCH_ORPHAN_GRACE_SECS, DispatchReservation};
use serde_json::{Value, json};

use super::dispatch_store_unavailable;
use super::overlap::{CandidateWork, dispatch_overlap_warnings};
use super::prior::{PriorAssignment, PriorLookup, prior_assignment};
use crate::app::Core;

fn existing_response(prior: PriorAssignment, overlap: Vec<&'static str>) -> Value {
    json!({
        "dispatched": false,
        "existing": true,
        "task_id": &prior.task_id,
        "prior_assignment": {
            "task_id": &prior.task_id,
            "thread_id": &prior.thread_id,
            "state": &prior.state,
            "reason": &prior.reason,
        },
        "overlap": overlap,
    })
}

/// Handles an existing reservation: returns `Ok(Some(response))` when the prior assignment is
/// returned, `Ok(None)` when a stale orphan was recovered for the current `task_id`, and fails
/// closed with `dispatch_store_unavailable` if recovery cannot be written. No state is settled,
/// claimed or enqueued on the existing-assignment path.
#[allow(clippy::too_many_arguments)]
pub(crate) fn existing_or_recover_dispatch(
    core: &Core,
    key: &str,
    task_id: &str,
    project_id: &str,
    thread_id: &str,
    goal_id: Option<&str>,
    step_id: Option<&str>,
    bot_id: &str,
    now: i64,
    reservation: DispatchReservation,
    candidate: &CandidateWork,
) -> Result<Option<Value>, CrewError> {
    let DispatchReservation::Existing {
        task_id: prior_task_id,
        created_at,
    } = reservation
    else {
        return Ok(None);
    };
    match prior_assignment(core, thread_id, goal_id, &prior_task_id) {
        PriorLookup::Found(prior) => {
            let overlap =
                dispatch_overlap_warnings(core, project_id, candidate, Some(&prior.task_id));
            Ok(Some(existing_response(prior, overlap)))
        }
        PriorLookup::Missing if now.saturating_sub(created_at) < DISPATCH_ORPHAN_GRACE_SECS => {
            let overlap =
                dispatch_overlap_warnings(core, project_id, candidate, Some(&prior_task_id));
            Ok(Some(existing_response(
                PriorAssignment {
                    task_id: prior_task_id,
                    thread_id: thread_id.to_owned(),
                    state: "dispatching".to_owned(),
                    reason: Some(
                        "reservation is recent; no task record yet; retry shortly".to_owned(),
                    ),
                },
                overlap,
            )))
        }
        PriorLookup::Missing => {
            // Crash recovery: a stale reservation whose task never came into existence is
            // atomically re-pointed at this fresh task. If another process already recovered it,
            // return that process's task instead of creating a duplicate.
            let recovered = core
                .store
                .recover_crew_dispatch(
                    key,
                    &prior_task_id,
                    project_id,
                    thread_id,
                    task_id,
                    goal_id,
                    step_id,
                    bot_id,
                    now,
                )
                .map_err(|error| {
                    tracing::warn!(%error, "could not recover Crew dispatch intent");
                    dispatch_store_unavailable()
                })?;
            let DispatchReservation::Existing {
                task_id: other_task_id,
                created_at,
            } = recovered
            else {
                return Ok(None);
            };
            let prior = match prior_assignment(core, thread_id, goal_id, &other_task_id) {
                PriorLookup::Found(prior) => prior,
                PriorLookup::Missing => PriorAssignment {
                    task_id: other_task_id.clone(),
                    thread_id: thread_id.to_owned(),
                    state: if now.saturating_sub(created_at) < DISPATCH_ORPHAN_GRACE_SECS {
                        "dispatching".to_owned()
                    } else {
                        "unknown".to_owned()
                    },
                    reason: Some(
                        "reservation was recovered by another dispatcher; retry shortly".to_owned(),
                    ),
                },
                PriorLookup::Unreadable => PriorAssignment {
                    task_id: other_task_id.clone(),
                    thread_id: thread_id.to_owned(),
                    state: "unknown".to_owned(),
                    reason: Some("prior assignment state could not be read; retry".to_owned()),
                },
            };
            let overlap =
                dispatch_overlap_warnings(core, project_id, candidate, Some(&other_task_id));
            Ok(Some(existing_response(prior, overlap)))
        }
        PriorLookup::Unreadable => Ok(Some(existing_response(
            PriorAssignment {
                task_id: prior_task_id,
                thread_id: thread_id.to_owned(),
                state: "unknown".to_owned(),
                reason: Some("prior assignment state could not be read; retry".to_owned()),
            },
            Vec::new(),
        ))),
    }
}
