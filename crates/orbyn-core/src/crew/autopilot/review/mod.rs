//! Autopilot at the gate: every request of a Crew worker passes the always-denied list, the trip
//! wires and the chain before a rule or a person is asked (see the [README](README.md)). The
//! gate calls this through [`ActionReview`], bound by `McpService::bind_host` only when the Crew
//! Preview flag is on. A saved lead-requested review-comment claim has a narrow
//! Network admission branch; other requests outside a Crew task enforce N1 only.

mod channel_bot;
mod channel_lease;
mod chief_of_staff;
mod ground;
mod read_tool;
mod task;
#[cfg(test)]
mod tests;

pub(crate) use channel_lease::validate_channel_owned_path;
pub(super) use ground::{Ground, denied_words};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use async_trait::async_trait;

use super::Mode;
use super::chain::Approvers;
use super::hard;
use crate::app::Core;
use crate::error::Result;
use crate::governance::approvals::{ActionAsk, ActionReview, Review, RunScope};

/// Where a mode is chosen. A crew's choice beats its repository's, which beats the default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModeScope {
    Default,
    Repo(String),
    Crew(String),
}

/// The store's key for a scope.
pub fn scope_key(scope: &ModeScope) -> String {
    match scope {
        ModeScope::Default => "default".to_owned(),
        ModeScope::Repo(id) => format!("repo:{id}"),
        ModeScope::Crew(id) => format!("crew:{id}"),
    }
}

/// What Core keeps for Autopilot: the approvers, set by whoever wires the lead and a second engine.
#[derive(Default)]
pub struct Autopilot {
    pub(crate) approvers: Mutex<Approvers>,
    pub(super) engine_approvers: AtomicBool,
    /// Commands held for a person, in memory only ([`super::held`]).
    pub(crate) held: Mutex<super::HeldBook>,
    /// Guarded commands let through, waiting for their exit status ([`super::exit`]), in memory only.
    pub(crate) exits: super::exit::ExitWatches,
}

/// The gate's side: a weak hold on the core, so the gate does not keep it alive.
pub(crate) struct GateReview(pub Weak<Core>);

#[async_trait]
impl ActionReview for GateReview {
    async fn review(&self, scope: &RunScope, ask: &ActionAsk) -> Review {
        match self.0.upgrade() {
            Some(core) => core.crew_review_action(scope, ask).await,
            // The core is gone, so no lease, rule or worktree can be read. This path never passes:
            // not knowing is a refusal, as everywhere else on the gate.
            None => Review::Deny("Orbyn could not check this action.".to_owned()),
        }
    }

    fn note_denied(&self, scope: &RunScope, ask: &ActionAsk) {
        if let Some(core) = self.0.upgrade() {
            core.release_chief_of_staff_write_reservation(scope, ask);
        }
    }
}

impl Core {
    /// Sets who approves for the lead and who may be a second key. A second key is the first of
    /// `others` on another vendor than the lead.
    pub fn set_crew_approvers(&self, approvers: Approvers) {
        self.crew
            .autopilot
            .engine_approvers
            .store(false, Ordering::Release);
        *self
            .crew
            .autopilot
            .approvers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = approvers;
    }

    /// Enables request-scoped engine resolution only in Crew Preview. No process
    /// starts here. Unsupported drivers remain unavailable to the chain.
    pub fn set_crew_engine_approvers(&self) {
        self.crew
            .autopilot
            .engine_approvers
            .store(self.config.crew_preview, Ordering::Release);
    }

    /// The person's choice for a scope.
    pub fn set_crew_autopilot_mode(&self, scope: &ModeScope, mode: Mode) -> Result<()> {
        self.store
            .set_crew_autopilot_mode(&scope_key(scope), mode.name())
    }

    /// The mode in force: the crew's, else the repository's, else the default, else `Full`. A background run's crew is always `Off`: no
    /// background merge lands without a person is a rule of the code, so no stored row can change it.
    pub fn crew_autopilot_mode(&self, project_id: &str, crew_id: &str) -> Mode {
        if self.crew_background_lead(crew_id) {
            return Mode::Off;
        }
        self.mode_in(&[
            ModeScope::Crew(crew_id.to_owned()),
            ModeScope::Repo(project_id.to_owned()),
            ModeScope::Default,
        ])
    }

    /// The ceiling of a repository as a whole: its choice, else the default, else `Full`. A crew's own choice is not read.
    pub fn crew_project_mode(&self, project_id: &str) -> Mode {
        self.mode_in(&[ModeScope::Repo(project_id.to_owned()), ModeScope::Default])
    }

    fn mode_in(&self, scopes: &[ModeScope]) -> Mode {
        scopes
            .iter()
            .find_map(|scope| {
                self.store
                    .crew_autopilot_mode_of(&scope_key(scope))
                    .ok()
                    .flatten()
                    .and_then(|text| Mode::parse(&text))
            })
            .unwrap_or_default()
    }

    fn account_only(&self, ask: &ActionAsk) -> Review {
        if hard::account_refused(ask.kind, &ask.target, &ask.paths) {
            Review::Deny(denied_words("N1", hard::RULES[0].1, None))
        } else {
            Review::Pass
        }
    }

    /// The whole check for one action. Any failure to check is a denial.
    pub(crate) async fn crew_review_action(
        self: &Arc<Self>,
        scope: &RunScope,
        ask: &ActionAsk,
    ) -> Review {
        if ask.detail.get("crew_review_comment").is_some() {
            return self.review_comment_action(scope, ask).await;
        }
        let found = self.store.crew_task_for_worker(&scope.thread_id);
        let Ok(found) = found else {
            return Review::Deny("Orbyn could not check this action.".to_owned());
        };
        let Some((task, run)) = found else {
            let account = self.account_only(ask);
            if account != Review::Pass {
                return account;
            }
            if let Some(denial) = self.deny_chief_of_staff_internal_subagent(scope, ask) {
                return denial;
            }
            if let Some(denial) = self.deny_chief_of_staff_excessive_writes(scope, ask) {
                return denial;
            }
            return self.review_channel_bot(scope, ask).await;
        };
        match self.review_for_task(&task, &run, scope, ask).await {
            Ok(review) => review,
            Err(error) => {
                tracing::warn!(%error, "autopilot could not check an action; denying");
                Review::Deny("Orbyn could not check this action.".to_owned())
            }
        }
    }
}
