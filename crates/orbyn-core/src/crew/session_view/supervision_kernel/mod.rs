//! Compiled Kernel supervision proposer (`crew.supervision.propose.v1`) and Core fencing guard.
//! Pure proposal boundary: immutable snapshots only, zero `&Core`/`&Store` handles, zero writes.

use std::collections::BTreeSet;

use orbyn_contracts::{CrewBotConfig, CrewGoalAttempt, CrewGoalPlan};

use super::redistribute::{Redistribution, eligible_work};
use super::writes::{WriteConflict, WriteScope, overlapping_writes};
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{IntegrationDescriptor, IntegrationRegistry};

pub(crate) const SUPERVISION_INTEGRATION_KEY: &str = "crew.supervision.propose.v1";
pub(crate) const INTEGRATION: IntegrationDescriptor = IntegrationDescriptor {
    id: "orbyn.crew.supervision-proposer",
    key: SUPERVISION_INTEGRATION_KEY,
    domain: "crew",
};

pub(crate) struct RedistributionSnapshot<'a> {
    pub(crate) plan: &'a CrewGoalPlan,
    pub(crate) attempts: &'a [CrewGoalAttempt],
    pub(crate) goal_state: &'a str,
    pub(crate) roster: &'a [CrewBotConfig],
    pub(crate) live_bots: &'a BTreeSet<String>,
    pub(crate) channel_busy: &'a BTreeSet<String>,
    pub(crate) max_parallel: u32,
}

pub(crate) struct SupervisionSnapshot<'a> {
    pub(crate) scopes: &'a [WriteScope<'a>],
    pub(crate) redistribution: Option<RedistributionSnapshot<'a>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SupervisionProposal {
    pub(crate) write_conflicts: Vec<WriteConflict>,
    pub(crate) redistributions: Vec<Redistribution>,
}

/// Pure supervision proposer over immutable snapshots (zero DB writes, launches, or messages).
pub(crate) fn propose_supervision(snapshot: &SupervisionSnapshot<'_>) -> SupervisionProposal {
    let redistributions = snapshot.redistribution.as_ref().map_or_else(Vec::new, |r| {
        eligible_work(
            r.plan,
            r.attempts,
            r.goal_state,
            r.roster,
            r.live_bots,
            r.channel_busy,
            r.max_parallel,
        )
    });
    SupervisionProposal {
        write_conflicts: overlapping_writes(snapshot.scopes),
        redistributions,
    }
}

/// Dispatches write-overlap detection through `crew.supervision.propose.v1` when active.
pub(crate) fn overlapping_writes_via_registry(
    integrations: &IntegrationRegistry,
    scopes: &[WriteScope<'_>],
) -> Vec<WriteConflict> {
    if integrations.is_active(SUPERVISION_INTEGRATION_KEY) {
        let snap = SupervisionSnapshot {
            scopes,
            redistribution: None,
        };
        return propose_supervision(&snap).write_conflicts;
    }
    overlapping_writes(scopes)
}

/// Pure fencing precondition enforced by Core BEFORE acting on a reassignment/reroute proposal.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn require_worker_fenced(
    active_run_is_none: bool,
    queued_count: usize,
    prior_attempt_terminal_or_superseded: bool,
) -> Result<()> {
    match (
        active_run_is_none,
        queued_count,
        prior_attempt_terminal_or_superseded,
    ) {
        (false, _, _) => Err(CoreError::CrewTaskBusy("worker has active run".into())),
        (_, 1.., _) => Err(CoreError::CrewTaskBusy("worker has queued turns".into())),
        (_, 0, false) => Err(CoreError::CrewTaskBusy("prior attempt not fenced".into())),
        (true, 0, true) => Ok(()),
    }
}

#[cfg(test)]
mod tests;
