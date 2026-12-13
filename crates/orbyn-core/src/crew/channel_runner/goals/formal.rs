//! The formal merge subject and its review lanes already have their own run
//! lifecycle and result notifications. Never infer ownership from a task name.
use std::sync::Arc;

use orbyn_contracts::CrewGoal;
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::lifecycle::is_final;
use crate::error::{CoreError, Result};

fn awaiting_result(state: &str) -> bool {
    !is_final(state) && state != "needs_person"
}

impl Core {
    fn formal_task_ids(&self, subject: &str) -> Result<Vec<String>> {
        let mut ids = vec![subject.to_owned()];
        ids.extend(
            self.store
                .crew_reviews_of(subject)?
                .into_iter()
                .map(|r| r.task_id),
        );
        ids.extend(
            self.store
                .crew_fixes_of(subject)?
                .into_iter()
                .map(|f| f.fix_task_id),
        );
        Ok(ids)
    }

    pub(super) fn formal_goal_status(&self, goal: &CrewGoal) -> Result<Option<Value>> {
        if goal.plan.delivery != "merge" {
            return Ok(None);
        }
        let Some(task) = self.store.crew_goal_candidate_task(&goal.id)? else {
            return Ok(None);
        };
        let (_, _, head) = self
            .store
            .crew_goal_subject(&task)?
            .filter(|(owner, _, _)| owner == &goal.id)
            .ok_or_else(|| CoreError::Invalid("The formal candidate binding changed.".into()))?;
        let mut pending = false;
        let mut tasks = Vec::new();
        for id in self.formal_task_ids(&task)? {
            let row = self
                .store
                .crew_task(&id)?
                .ok_or_else(|| CoreError::NotFound("formal task".into()))?;
            pending |= awaiting_result(&row.state);
            tasks.push(json!({"id":id,"state":row.state}));
        }
        Ok(Some(
            json!({"task_id":task,"head":head,"pending":pending,"tasks":tasks}),
        ))
    }

    /// Only the person's explicit Stop of this exact goal cancels formal tasks.
    pub(in crate::crew) async fn cancel_goal_verification(
        self: &Arc<Self>,
        thread: &str,
        goal: &CrewGoal,
    ) -> Result<()> {
        if goal.plan.delivery != "merge" {
            return Ok(());
        }
        let mut failure = None;
        for subject in self.store.crew_goal_candidate_tasks(&goal.id)? {
            for id in self.formal_task_ids(&subject)? {
                let Some(task) = self.store.crew_task(&id)? else {
                    continue;
                };
                if task.crew_id != thread
                    || is_final(&task.state)
                    || self
                        .store
                        .crew_run(&id)?
                        .is_none_or(|run| run.lead_thread_id != thread)
                {
                    continue;
                }
                if let Err(err) = self
                    .crew_cancel_task(&id, Some("The person stopped the Crew goal."), "user")
                    .await
                    && !self
                        .store
                        .crew_task(&id)?
                        .is_some_and(|t| is_final(&t.state))
                {
                    failure = Some(err);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }

    /// A late formal result must not launch an extra lead turn for a paused,
    /// stopped, superseded or already completed goal. Ordinary Crew notices pass through.
    pub(in crate::crew) fn formal_goal_notice(
        &self,
        thread: &str,
        task: &str,
        text: String,
    ) -> Result<Option<String>> {
        let subject = if let Some(review) = self.store.crew_review(task)? {
            review.subject_id
        } else if let Some(fix) = self.store.crew_fix_for_task(task)? {
            fix.subject_id
        } else {
            task.to_owned()
        };
        let Some((owner, _, _)) = self.store.crew_goal_subject(&subject)? else {
            return Ok(Some(text));
        };
        self.crew_channels.notify_goal(thread);
        let active = self
            .store
            .crew_goal(thread)?
            .is_some_and(|g| g.id == owner && g.state == "active");
        if !active
            || self.store.crew_goal_candidate_task(&owner)?.as_deref() != Some(subject.as_str())
        {
            return Ok(None);
        }
        Ok(Some(format!("<crew-goal-wake id=\"{owner}\"/>\n{text}")))
    }
}

#[cfg(test)]
mod tests {
    use super::awaiting_result;

    #[test]
    fn formal_verification_yields_to_real_results_or_person_decisions() {
        for state in [
            "briefed",
            "routed",
            "running",
            "verifying",
            "changed_approach",
            "failed",
        ] {
            assert!(awaiting_result(state), "{state}");
        }
        for state in ["passed", "cancelled", "stopped", "needs_person"] {
            assert!(!awaiting_result(state), "{state}");
        }
    }
}
