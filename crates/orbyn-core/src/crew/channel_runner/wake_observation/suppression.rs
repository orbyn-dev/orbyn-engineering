//! Order 4 Slice F1: the one gated suppression decision for automatic Chief wakes.
//!
//! Only `WakeEdge::CiRecheck` reaches this module, and only when the opt-in flag is on. The gate
//! runs before the existing reservation: it re-reads the goal/pending CI tuple, lead readiness and
//! queue, strict useful work, formal lease expiry and the fresh ten-field observation probe. Any
//! changed, unreadable, protected, terminal, budget-at-cap or unknown state refuses suppression;
//! the caller then runs today's wake/pause path. No other edge calls this module.

use orbyn_contracts::{CrewGoal, Lease, LeaseState};

use super::*;
use crate::app::Core;
use crate::crew::channel_runner::ChannelRunRegistry;
use crate::crew::channel_runner::goals::delivery_wait::pending;
use crate::crew::channel_wake::step_readiness;

/// Outcome of the pre-lock gate. `Suppress` is only a candidate: the caller still re-validates
/// the recheck count, pending tuple, budget room and useful work inside the existing
/// `channel_runs` lock before skipping.
pub(in crate::crew) enum CiGateOutcome {
    /// Observation disabled or target unattributable: use the exact existing enqueue path.
    Disabled,
    /// Every gate check passed; the caller may skip if the serialized recheck still holds.
    Suppress,
    /// Wake on today's path; the reason is recorded on the observation decision.
    Wake(WakeSuppressionReason),
}

pub(in crate::crew) struct CiGate {
    pub pending: PendingWakeObservation,
    pub outcome: CiGateOutcome,
}

impl Core {
    /// Runs the F1 live gate immediately before the terminal CI reservation. It never mutates
    /// wake state, budgets, batches, counters or baselines; only the caller commits.
    pub(in crate::crew) fn probe_ci_suppression(
        &self,
        thread_id: &str,
        goal: &CrewGoal,
        task: &str,
        prior: &str,
        count: usize,
    ) -> CiGate {
        // Terminal liveness: count 3 (120 s) always wakes; count 4 is the existing pause path.
        if count != 1 && count != 2 {
            let pending = self.observe_wake_before(thread_id, WakeEdge::CiRecheck);
            return CiGate {
                pending,
                outcome: CiGateOutcome::Wake(WakeSuppressionReason::TerminalRecheck),
            };
        }
        // Live goal/lead/queue recheck. Any read failure or disagreement wakes.
        let wake_reason = self.live_ci_guard_reason(thread_id, goal, task, prior);
        if let Some(reason) = wake_reason {
            let pending = self.observe_wake_before(thread_id, WakeEdge::CiRecheck);
            return CiGate {
                pending,
                outcome: CiGateOutcome::Wake(reason),
            };
        }
        // Strict useful work: the pending-CI Chief attempt alone never counts.
        if !self.ci_useful_work(thread_id, goal, task) {
            let pending = self.observe_wake_before(thread_id, WakeEdge::CiRecheck);
            return CiGate {
                pending,
                outcome: CiGateOutcome::Wake(WakeSuppressionReason::NoUsefulWork),
            };
        }
        // Lazy lease states are not enough: read granted/expired formal leases against the clock.
        match self.ci_live_leases_ok(goal) {
            Ok(true) => {}
            Ok(false) => {
                let pending = self.observe_wake_before(thread_id, WakeEdge::CiRecheck);
                return CiGate {
                    pending,
                    outcome: CiGateOutcome::Wake(WakeSuppressionReason::LeaseExpiredOrUnknown),
                };
            }
            Err(()) => {
                let pending = self.observe_wake_before(thread_id, WakeEdge::CiRecheck);
                return CiGate {
                    pending,
                    outcome: CiGateOutcome::Wake(WakeSuppressionReason::StateUnreadable),
                };
            }
        }
        // Fresh observation probe: redundant only when all ten fingerprints equal the last actual
        // wake. A changed permission/approval/lease/guidance field maps to its closed reason.
        let pending = self.observe_wake_before(thread_id, WakeEdge::CiRecheck);
        let Some(inner) = pending.inner.as_ref() else {
            return CiGate {
                pending,
                outcome: CiGateOutcome::Disabled,
            };
        };
        let outcome = match inner.class {
            WakeObservationClass::RedundantCandidate => CiGateOutcome::Suppress,
            WakeObservationClass::Changed => CiGateOutcome::Wake(changed_reason(&inner.changed)),
            WakeObservationClass::UnchangedIdle => {
                CiGateOutcome::Wake(WakeSuppressionReason::NoUsefulWork)
            }
            WakeObservationClass::BaselineUnknown => {
                CiGateOutcome::Wake(WakeSuppressionReason::BaselineMissing)
            }
            WakeObservationClass::Protected => {
                CiGateOutcome::Wake(WakeSuppressionReason::ProtectedEdge)
            }
            WakeObservationClass::Unavailable => match inner.condition {
                Some(WakeCondition::TriggerMissing) => {
                    CiGateOutcome::Wake(WakeSuppressionReason::TriggerMissing)
                }
                Some(WakeCondition::WorkIdle) => {
                    CiGateOutcome::Wake(WakeSuppressionReason::NoUsefulWork)
                }
                Some(WakeCondition::EdgeProtected) => {
                    CiGateOutcome::Wake(WakeSuppressionReason::ProtectedEdge)
                }
                Some(WakeCondition::BaselineMissing) => {
                    CiGateOutcome::Wake(WakeSuppressionReason::BaselineMissing)
                }
                _ => CiGateOutcome::Wake(WakeSuppressionReason::StateUnreadable),
            },
        };
        CiGate { pending, outcome }
    }

    /// Live goal/lead/authority/queue guard at gate time. `None` means every check passed.
    fn live_ci_guard_reason(
        &self,
        thread_id: &str,
        goal: &CrewGoal,
        task: &str,
        prior: &str,
    ) -> Option<WakeSuppressionReason> {
        let Ok(Some(live_goal)) = self.store.crew_goal(thread_id) else {
            return Some(WakeSuppressionReason::StateUnreadable);
        };
        if live_goal.id != goal.id || pending(&live_goal) != Some((task, prior)) {
            return Some(WakeSuppressionReason::Changed);
        }
        let Ok(lead) = self.store.thread(thread_id) else {
            return Some(WakeSuppressionReason::StateUnreadable);
        };
        let Ok(project) = self.store.project(&lead.project_id) else {
            return Some(WakeSuppressionReason::StateUnreadable);
        };
        if !self.goal_lead_allowed(&lead) || !project.trusted {
            return Some(WakeSuppressionReason::PermissionChanged);
        }
        if live_goal.state != "active" || lead.active_run.is_some() {
            return Some(WakeSuppressionReason::QueueFailure);
        }
        if self.validate_goal_checks(&lead, &live_goal).is_err() {
            return Some(WakeSuppressionReason::AuthorityChanged);
        }
        match self.store.list_queue(thread_id) {
            Ok(queue) if queue.is_empty() => {}
            Ok(_) => return Some(WakeSuppressionReason::QueueFailure),
            Err(_) => return Some(WakeSuppressionReason::StateUnreadable),
        }
        None
    }

    /// Strict useful work (F1 §1.3): at least one of an active channel worker entry whose task
    /// is not the pending-CI lead attempt, a queued/running goal attempt other than that attempt,
    /// ready goal work, or pending batch outcomes. A lone `Waiting for CI` attempt is not enough.
    pub(in crate::crew) fn ci_useful_work(
        &self,
        thread_id: &str,
        goal: &CrewGoal,
        ci_task: &str,
    ) -> bool {
        let registry_useful = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            ci_useful_work_locked(&reg, thread_id, ci_task)
        };
        registry_useful || ci_goal_work(goal, ci_task)
    }

    /// Live formal lease check: read every active attempt's leases and compare `expires_at` to
    /// current UTC seconds. A lazily-`Granted` lease past expiry, an already-`Expired` lease on an
    /// active attempt, or a read error refuses suppression.
    fn ci_live_leases_ok(&self, goal: &CrewGoal) -> Result<bool, ()> {
        let now = crate::util::format_unix(crate::util::unix_now());
        for attempt in &goal.attempts {
            if attempt.superseded_at.is_some()
                || !matches!(attempt.state.as_str(), "queued" | "running")
            {
                continue;
            }
            let leases = self.store.crew_leases(&attempt.task_id).map_err(|_| ())?;
            for lease in leases {
                if lease_blocks_suppression(&lease, &now) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// Useful work visible in the channel registry under the existing lock: an active channel entry
/// for another task, or pending batch outcomes. Combined with [`ci_goal_work`] for goal reads.
pub(in crate::crew) fn ci_useful_work_locked(
    reg: &ChannelRunRegistry,
    thread_id: &str,
    ci_task: &str,
) -> bool {
    reg.active_by_child
        .values()
        .any(|run| run.parent_thread_id == thread_id && run.task_id != ci_task)
        || reg.wake.has_pending_batches(thread_id)
}

/// Useful work from the goal: another queued/running attempt, or any ready plan step.
pub(in crate::crew) fn ci_goal_work(goal: &CrewGoal, ci_task: &str) -> bool {
    goal.attempts.iter().any(|attempt| {
        attempt.superseded_at.is_none()
            && matches!(attempt.state.as_str(), "queued" | "running")
            && attempt.task_id != ci_task
    }) || step_readiness(goal).iter().any(|step| step.ready)
}

fn changed_reason(changed: &[WakeObservedField]) -> WakeSuppressionReason {
    if changed.contains(&WakeObservedField::Guidance) {
        WakeSuppressionReason::GuidanceChanged
    } else if changed.contains(&WakeObservedField::PermissionMode) {
        WakeSuppressionReason::PermissionChanged
    } else if changed.contains(&WakeObservedField::Approvals) {
        WakeSuppressionReason::ApprovalChanged
    } else if changed.contains(&WakeObservedField::Leases) {
        WakeSuppressionReason::LeaseExpiredOrUnknown
    } else {
        WakeSuppressionReason::Changed
    }
}

/// A formal lease blocks suppression when it is recorded `Expired` on an active attempt, or a
/// lazily-`Granted` lease is at/past its `expires_at` against the supplied UTC second. Read on
/// use; the clock-free ten-field fingerprint intentionally omits expiry.
pub(super) fn lease_blocks_suppression(lease: &Lease, now_utc: &str) -> bool {
    lease.state == LeaseState::Expired
        || (lease.state == LeaseState::Granted && lease.expires_at.as_str() <= now_utc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::CrewObject;

    fn granted_lease() -> Lease {
        let CrewObject::Lease(lease) = CrewObject::parse(
            &serde_json::from_str(include_str!(
                "../../../../../../docs/crew/protocol/schemas/examples/lease.valid.granted.json"
            ))
            .unwrap(),
        )
        .unwrap() else {
            unreachable!()
        };
        lease
    }

    #[test]
    fn granted_lease_is_live_until_expiry_and_expired_or_lazy_past_expiry_blocks() {
        let mut lease = granted_lease();
        let expires = lease.expires_at.as_str().to_owned();
        assert!(!lease_blocks_suppression(&lease, "0000-01-01T00:00:00Z"));
        assert!(
            lease_blocks_suppression(&lease, &expires),
            "a lease is expired at its expires_at second"
        );
        let after = "9999-01-01T00:00:00Z";
        assert!(lease_blocks_suppression(&lease, after));
        // Lazy state still says Granted past expiry -> blocks. Recorded Expired on an active
        // attempt blocks regardless of the clock; Released/Denied are not active grants.
        lease.state = LeaseState::Expired;
        assert!(lease_blocks_suppression(&lease, "0000-01-01T00:00:00Z"));
        lease.state = LeaseState::Released;
        assert!(!lease_blocks_suppression(&lease, after));
    }

    fn goal(attempts: serde_json::Value) -> CrewGoal {
        serde_json::from_value(serde_json::json!({
            "id": "g", "state": "active", "created_at": "t", "updated_at": "t",
            "plan": {"objective": "o", "acceptance": "a", "delivery": "merge", "steps": [
                {"id": "work-1", "title": "Work", "kind": "work", "depends_on": []},
                {"id": "deliver", "title": "Deliver", "kind": "delivery", "depends_on": ["work-1"]}
            ]},
            "attempts": attempts
        }))
        .unwrap()
    }

    #[test]
    fn useful_work_requires_more_than_the_pending_ci_attempt() {
        let ci = serde_json::json!({"task_id":"deliver-1","step_id":"deliver","bot_id":"chief","bot_name":"Lead","reason":"delivery","state":"running","queued_at":"t","evidence":"Waiting for CI digest run1\nPending"});
        let done = serde_json::json!({"task_id":"work-1","step_id":"work-1","bot_id":"builder","bot_name":"Builder","reason":"work","state":"succeeded","queued_at":"t","ended_at":"t"});
        let running = serde_json::json!({"task_id":"work-2","step_id":"work-1","bot_id":"builder","bot_name":"Builder","reason":"work","state":"running","queued_at":"t"});
        assert!(!ci_goal_work(
            &goal(serde_json::json!([done.clone(), ci.clone()])),
            "deliver-1"
        ));
        assert!(ci_goal_work(
            &goal(serde_json::json!([ci.clone()])),
            "deliver-1"
        ));
        assert!(ci_goal_work(
            &goal(serde_json::json!([running, ci])),
            "deliver-1"
        ));
    }

    #[test]
    fn changed_field_maps_to_closed_reason() {
        assert_eq!(
            changed_reason(&[WakeObservedField::Guidance]),
            WakeSuppressionReason::GuidanceChanged
        );
        assert_eq!(
            changed_reason(&[WakeObservedField::PermissionMode]),
            WakeSuppressionReason::PermissionChanged
        );
        assert_eq!(
            changed_reason(&[WakeObservedField::Approvals]),
            WakeSuppressionReason::ApprovalChanged
        );
        assert_eq!(
            changed_reason(&[WakeObservedField::Leases]),
            WakeSuppressionReason::LeaseExpiredOrUnknown
        );
        assert_eq!(
            changed_reason(&[WakeObservedField::GoalRevision]),
            WakeSuppressionReason::Changed
        );
    }
}
