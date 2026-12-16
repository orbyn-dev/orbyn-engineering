//! Goal steps are durable intent. Pure goal state-machine and store extension live in
//! [`orbyn_crew::goal`]; this facade adds the [`crate::app::Core`] snapshot helper.

pub use orbyn_crew::goal::*;

use orbyn_contracts::CrewGoal;

use crate::error::Result;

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
            self.crew
                .bot_drain
                .describe_goal_waits(thread_id, &mut goal.attempts, limit);
        }
        Ok(Some(goal))
    }
}
