use std::sync::Arc;

use orbyn_contracts::{Brief, CrewError, ErrorCode};

use crate::app::Core;
use crate::crew::filters;
use crate::crew::router::{RouteFailure, RouteInput, route};
use crate::crew::score::EvalHistory;
use crate::crew::view::EngineView;
use crate::settings::preferences::CREW_TURN_BUDGET;

/// What a person and the lead read when the crew-wide turn budget is spent. Code-owned text: no
/// frame draws a start refusal, and the owner's ruling asks for a plain reason (2026-11-20).
const CREW_TURNS_SPENT: &str = "The crew has spent its turn budget, so no new task can start.";

/// What a person and the lead read when the crew-wide turn budget itself cannot be read. The same
/// code-owned text as the spend refusal, for the same reason: a refusal with no frame that draws it.
const CREW_TURN_BUDGET_UNREADABLE: &str =
    "The crew's turn budget could not be read, so no new task can start. Try again.";

/// What a person and the lead read when the crew's spend cannot be read. Kept apart from the
/// budget's own sentence so a person can tell which read failed.
const CREW_TURNS_UNREADABLE: &str =
    "The crew's turns could not be read, so no new task can start. Try again.";

impl Core {
    /// The crew-wide turn budget from Settings (`crew_turn_budget`, device-local): whole turns per
    /// crew, 0 or unset meaning no budget. It fails closed: a budget no read can settle refuses the
    /// start, because the budget is what decides whether a task may start, so treating an unknown
    /// one as "no budget" would let every task through exactly when the app cannot tell. The
    /// background crews' daily budget reads the same way (see `refuse_background_daily`).
    fn crew_turn_budget(&self) -> Result<Option<u64>, CrewError> {
        let unreadable = |error: &dyn std::fmt::Display| {
            tracing::warn!(
                %error,
                "the crew's turn budget could not be read, so no new task can start"
            );
            CrewError::new(ErrorCode::NotAuthorized, CREW_TURN_BUDGET_UNREADABLE)
        };
        let value = self
            .preference(CREW_TURN_BUDGET, None)
            .map_err(|error| unreadable(&error))?;
        if value.is_null() {
            return Ok(None);
        }
        // A stored value the setting cannot hold (a text, a fraction) is not read as no budget
        // either: the setting only ever writes whole turns, so anything else is a count nobody
        // can settle.
        match value.as_u64() {
            Some(turns) => Ok((turns > 0).then_some(turns)),
            None => Err(unreadable(&format!("a non-whole turn budget: {value}"))),
        }
    }

    /// Refuses a new task once its crew has spent the crew-wide turn budget. The spend is the same
    /// per-task tally the brief's own budget reads, summed over the crew, so the two cannot
    /// disagree. Checked before anything is stored or sent; a task already running keeps its turns
    /// (owner ruling, 2026-11-20). A spend no read can settle refuses the start as the budget's own
    /// unreadable case does: an unknown spend is never read as under budget.
    pub(super) fn refuse_spent_crew_budget(&self, brief: &Brief) -> Result<(), CrewError> {
        self.refuse_spent_turn_budget(brief.crew_id.as_str())
    }

    /// Refuses a channel bot launch once its crew has spent the crew-wide turn budget. Channel
    /// task launches are recorded in `crew_runs` as channel rows, so the same tally counts both.
    pub(in crate::crew) fn refuse_spent_channel_turn_budget(
        &self,
        crew_id: &str,
    ) -> Result<(), CrewError> {
        self.refuse_spent_turn_budget(crew_id)
    }

    fn refuse_spent_turn_budget(&self, crew_id: &str) -> Result<(), CrewError> {
        let Some(limit) = self.crew_turn_budget()? else {
            return Ok(());
        };
        let spent = match self.store.crew_turns_spent_in_crew(crew_id) {
            Ok(spent) => spent,
            Err(error) => {
                tracing::warn!(
                    %error,
                    "the crew's turns could not be read, so no new task can start"
                );
                return Err(CrewError::new(
                    ErrorCode::NotAuthorized,
                    CREW_TURNS_UNREADABLE,
                ));
            }
        };
        if spent < limit {
            return Ok(());
        }
        Err(CrewError::new(ErrorCode::NotAuthorized, CREW_TURNS_SPENT))
    }

    /// Routes the brief on the machine's engines before any task exists. The router leaves out an engine whose worker run would
    /// be refused at its start; when that leaves nothing, or the brief pins such an engine, the start ends here with the one
    /// plain reason. Any other refusal is left to the routing after the task is stored, as before.
    pub(super) fn refuse_unrunnable_route(
        &self,
        input: &RouteInput<'_>,
        views: &[EngineView],
        project_id: &str,
    ) -> Result<(), CrewError> {
        let Ok(config) = self.crew_router_config_with_mappings(project_id) else {
            return Ok(());
        };
        let Err(RouteFailure::Refused(refusal)) =
            route(input, views, &config, &EvalHistory::default())
        else {
            return Ok(());
        };
        let refused = refusal.rejected.iter().find(|why| {
            views.iter().any(|view| {
                view.id == why.engine
                    && filters::crew_refusal(view)
                        .is_some_and(|own| own.text.as_str() == why.text.as_str())
            })
        });
        match refused {
            Some(why) => Err(CrewError::new(ErrorCode::NotAuthorized, why.text.as_str())),
            None => Ok(()),
        }
    }

    /// Ends the task when its time budget runs out, even in the middle of a turn. The timer
    /// holds the core weakly, so it keeps nothing alive.
    pub(in crate::crew) fn watch_crew_budget(
        self: &Arc<Self>,
        task_id: &str,
        wait: std::time::Duration,
    ) {
        let (core, id) = (Arc::downgrade(self), task_id.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            if let Some(core) = core.upgrade() {
                core.crew_budget_ended(&id);
            }
        });
    }
}
