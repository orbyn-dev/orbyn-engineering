//! Crew-domain transactional goal operations layered over `Store`'s SQLite fencing primitives.

use orbyn_contracts::{CrewBotConfig, CrewGoal, CrewGoalPlan, ModelSelection};

use super::{
    Claim, claim, control, invalidate_candidate_revision, invalidate_revision, mark, new, start_bot,
};
use orbyn_store::Store;
use orbyn_util::error::{CoreError, Result};

/// Extension methods on [`Store`] for Crew goal state transitions.
pub trait CrewGoalStore {
    #[cfg(any(test, feature = "test-support"))]
    fn create_crew_goal(
        &self,
        thread: &str,
        plan: CrewGoalPlan,
        origin: Option<String>,
    ) -> Result<CrewGoal>;

    fn create_crew_goal_for_run(
        &self,
        thread: &str,
        run_id: &str,
        plan: CrewGoalPlan,
        origin: Option<String>,
    ) -> Result<CrewGoal>;

    #[allow(clippy::too_many_arguments)]
    fn claim_crew_goal_step(
        &self,
        thread: &str,
        goal_id: &str,
        step_id: &str,
        task_id: &str,
        bot_id: &str,
        bot_name: &str,
        reason: &str,
    ) -> Result<CrewGoal>;

    fn claim_crew_goal_bot(
        &self,
        thread: &str,
        goal_id: &str,
        step_id: &str,
        task_id: &str,
        bot: &CrewBotConfig,
        reason: &str,
    ) -> Result<CrewGoal>;

    fn start_crew_goal_bot(
        &self,
        thread: &str,
        task_id: &str,
        evidence: Option<&str>,
        provider: &str,
        selection: &ModelSelection,
    ) -> Result<()>;

    fn finish_crew_goal_writer(
        &self,
        thread: &str,
        task_id: &str,
        tip: &str,
        evidence: &str,
    ) -> Result<()>;

    fn mark_crew_goal_attempt(
        &self,
        thread: &str,
        task_id: &str,
        state: &str,
        evidence: Option<&str>,
    ) -> Result<()>;

    fn invalidate_crew_goal_revision(&self, thread: &str, goal_id: &str, head: &str) -> Result<()>;

    fn control_crew_goal(
        &self,
        thread: &str,
        goal_id: &str,
        action: &str,
        summary: Option<&str>,
    ) -> Result<CrewGoal>;

    fn recover_crew_goals(&self) -> Result<()>;
}

impl CrewGoalStore for Store {
    #[cfg(any(test, feature = "test-support"))]
    fn create_crew_goal(
        &self,
        thread: &str,
        plan: CrewGoalPlan,
        origin: Option<String>,
    ) -> Result<CrewGoal> {
        let goal = new(plan, origin)?;
        self.insert_crew_goal_record(thread, None, goal)
    }

    fn create_crew_goal_for_run(
        &self,
        thread: &str,
        run_id: &str,
        plan: CrewGoalPlan,
        origin: Option<String>,
    ) -> Result<CrewGoal> {
        let goal = new(plan, origin)?;
        self.insert_crew_goal_record(thread, Some(run_id), goal)
    }

    fn claim_crew_goal_step(
        &self,
        thread: &str,
        goal_id: &str,
        step_id: &str,
        task_id: &str,
        bot_id: &str,
        bot_name: &str,
        reason: &str,
    ) -> Result<CrewGoal> {
        self.mutate_current_crew_goal(thread, goal_id, false, |goal| {
            claim(
                goal,
                Claim {
                    step_id,
                    task_id,
                    bot_id,
                    bot_name,
                    reason,
                    bot: None,
                },
            )?;
            Ok(true)
        })
    }

    fn claim_crew_goal_bot(
        &self,
        thread: &str,
        goal_id: &str,
        step_id: &str,
        task_id: &str,
        bot: &CrewBotConfig,
        reason: &str,
    ) -> Result<CrewGoal> {
        self.mutate_current_crew_goal(thread, goal_id, false, |goal| {
            claim(
                goal,
                Claim {
                    step_id,
                    task_id,
                    bot_id: &bot.id,
                    bot_name: &bot.name,
                    reason,
                    bot: Some(bot),
                },
            )?;
            Ok(true)
        })
    }

    fn start_crew_goal_bot(
        &self,
        thread: &str,
        task_id: &str,
        evidence: Option<&str>,
        provider: &str,
        selection: &ModelSelection,
    ) -> Result<()> {
        self.mutate_latest_crew_goal(thread, |goal| {
            start_bot(goal, task_id, evidence, provider, selection)?;
            Ok(true)
        })
    }

    /// Only the Git proof path can attach a commit to a successful attempt. Persist
    /// both in one transaction, so a stale result cannot relabel a stopped worker.
    fn finish_crew_goal_writer(
        &self,
        thread: &str,
        task_id: &str,
        tip: &str,
        evidence: &str,
    ) -> Result<()> {
        if !orbyn_util::util::primitives::is_commit(tip) {
            return Err(CoreError::Invalid("Invalid worker commit.".into()));
        }
        self.mutate_latest_crew_goal(thread, |goal| {
            if !mark(goal, task_id, "succeeded", Some(evidence))? {
                return Err(CoreError::CrewTaskBusy(
                    "The writer attempt is no longer running.".into(),
                ));
            }
            let attempt = goal
                .attempts
                .iter_mut()
                .find(|a| a.task_id == task_id && a.superseded_at.is_none())
                .ok_or_else(|| CoreError::CrewTaskBusy("The writer attempt is outdated.".into()))?;
            attempt.writer_head = Some(tip.to_owned());
            let step_id = attempt.step_id.clone();
            if goal.state == "active"
                && goal
                    .plan
                    .steps
                    .iter()
                    .any(|s| s.id == step_id && s.kind == "work")
            {
                let _ = invalidate_candidate_revision(goal, &step_id, tip)?;
            }
            Ok(true)
        })
    }

    /// Ordinary channel tasks share this lifecycle and have no goal, so unmatched events are ignored.
    fn mark_crew_goal_attempt(
        &self,
        thread: &str,
        task_id: &str,
        state: &str,
        evidence: Option<&str>,
    ) -> Result<()> {
        self.mutate_crew_goal_by_task(thread, task_id, |goal| mark(goal, task_id, state, evidence))
    }

    fn invalidate_crew_goal_revision(&self, thread: &str, goal_id: &str, head: &str) -> Result<()> {
        self.mutate_current_crew_goal(thread, goal_id, false, |goal| {
            invalidate_revision(goal, head)
        })
        .map(|_| ())
    }

    fn control_crew_goal(
        &self,
        thread: &str,
        goal_id: &str,
        action: &str,
        summary: Option<&str>,
    ) -> Result<CrewGoal> {
        self.mutate_current_crew_goal(thread, goal_id, action == "stop", |goal| {
            control(goal, action, summary)?;
            Ok(true)
        })
    }

    fn recover_crew_goals(&self) -> Result<()> {
        self.recover_crew_goals_with(|goal, uncertain, scheduled| {
            if !uncertain.is_empty() {
                for task_id in uncertain {
                    mark(
                        goal,
                        task_id,
                        "interrupted",
                        Some(
                            "The service restarted. Check the previous attempt's effects before resuming.",
                        ),
                    )?;
                }
                if goal.state == "active" {
                    control(
                        goal,
                        "pause",
                        Some(
                            "The service restarted. Check interrupted attempts before resuming.",
                        ),
                    )?;
                }
                return Ok(true);
            }
            if goal.state == "active" && !scheduled {
                control(
                    goal,
                    "pause",
                    Some(
                        "The service restarted before the lead continued. Resume to continue from the saved results.",
                    ),
                )?;
                return Ok(true);
            }
            Ok(false)
        })
    }
}
