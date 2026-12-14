//! Thread-local goals. Claims and their prerequisite reads share a single immediate transaction.
//! Work is queued only after a successful claim. A reboot reconciles the gap against the durable FIFO.

use orbyn_contracts::{CrewBotConfig, CrewGoal, CrewGoalPlan, ModelSelection};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::Store;
use crate::crew::goal::{self, Claim};
use crate::error::{CoreError, Result};

#[cfg(test)]
mod tests;

fn decode(raw: &str) -> Result<CrewGoal> {
    serde_json::from_str(raw)
        .map_err(|_| CoreError::StoredDataDamaged("The stored Crew goal is unreadable.".into()))
}

fn latest(conn: &Connection, thread: &str) -> Result<Option<CrewGoal>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT body FROM crew_goals WHERE thread_id = ?1 ORDER BY seq DESC LIMIT 1",
            [thread],
            |row| row.get(0),
        )
        .optional()?;
    raw.as_deref().map(decode).transpose()
}

fn current(tx: &Transaction<'_>, thread: &str, goal_id: &str) -> Result<CrewGoal> {
    latest(tx, thread)?
        .filter(|g| g.id == goal_id)
        .ok_or_else(|| CoreError::NotFound("current Crew goal".into()))
}

fn save(tx: &Transaction<'_>, thread: &str, goal: &CrewGoal) -> Result<()> {
    let changed = tx.execute(
        "UPDATE crew_goals SET body = ?3 WHERE thread_id = ?1 AND id = ?2",
        params![thread, goal.id, serde_json::to_string(goal)?],
    )?;
    if changed != 1 {
        return Err(CoreError::NotFound("Crew goal".into()));
    }
    Ok(())
}

fn user_message(
    conn: &Connection,
    thread: &str,
    run_id: &str,
    epoch: &str,
) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT m.text FROM runs r
         JOIN thread_messages m ON m.thread_id = r.thread_id AND m.run_key = r.id
            AND m.message_id = r.id || ':prompt' AND m.role = 'user'
         WHERE r.thread_id = ?1 AND r.id = ?2 AND r.owner_epoch = ?3
            AND r.ended_at IS NULL AND r.crew_note = 0
            AND EXISTS (SELECT 1 FROM audit_events a
                WHERE a.thread_id = r.thread_id AND a.run_id = r.id
                AND a.action = 'run.admit' AND a.actor = 'person:crew_goal')
            AND NOT EXISTS (SELECT 1 FROM crew_goals WHERE source_run = r.id AND json_extract(body, '$.state') != 'planning')",
            params![thread, run_id, epoch],
            |row| row.get(0),
        )
        .optional()?)
}

pub(in crate::store) fn record_planning(
    tx: &Transaction<'_>,
    epoch: &str,
    thread: &str,
    run: &str,
    goal: &CrewGoal,
    expected: Option<&str>,
) -> Result<()> {
    let busy: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crew_bot_queue WHERE thread_id = ?1)
         OR EXISTS(SELECT 1 FROM queued_messages WHERE thread_id = ?1 AND crew_note = 1)",
        [thread],
        |row| row.get(0),
    )?;
    if busy {
        return Err(CoreError::CrewTaskBusy(
            "Wait for queued Crew work to finish before starting a goal.".into(),
        ));
    }
    let previous = latest(tx, thread)?;
    if previous
        .as_ref()
        .is_some_and(|g| matches!(g.state.as_str(), "planning" | "active" | "paused"))
    {
        return Err(CoreError::CrewTaskBusy(
            "Finish or stop the current Crew goal first.".into(),
        ));
    }
    if let Some(expected) = expected {
        let old = previous
            .filter(|g| g.id == expected && matches!(g.state.as_str(), "plan_failed" | "exhausted"))
            .ok_or_else(|| {
                CoreError::CrewTaskBusy(
                    "This goal changed. Refresh Activity before retrying.".into(),
                )
            })?;
        if old.plan.objective != goal.plan.objective
            || old.plan.acceptance != goal.plan.acceptance
            || old.plan.delivery != goal.plan.delivery
        {
            return Err(CoreError::Invalid(
                "Retry the original request or start a new goal.".into(),
            ));
        }
    }
    let prompt = format!(
        "Run as a Crew goal\nObjective: {}\nAcceptance: {}\nDelivery: {}",
        goal.plan.objective, goal.plan.acceptance, goal.plan.delivery
    );
    if goal.state != "planning"
        || !goal.plan.steps.is_empty()
        || !goal.attempts.is_empty()
        || user_message(tx, thread, run, epoch)?.as_deref() != Some(prompt.as_str())
    {
        return Err(CoreError::Invalid(
            "Start a goal from the current Team request.".into(),
        ));
    }
    tx.execute(
        "INSERT INTO crew_goals (thread_id,id,body,source_run) VALUES (?1,?2,?3,?4)",
        params![thread, goal.id, serde_json::to_string(goal)?, run],
    )?;
    Ok(())
}

/// Called by the run's closing transaction. The source_run index keeps regular turns cheap.
pub(in crate::store) fn finish_planning(
    tx: &Transaction<'_>,
    run: &str,
    cancelled: bool,
) -> Result<()> {
    tx.execute(
        "UPDATE crew_goals SET body=json_set(body,'$.state',?2,'$.summary',?3,'$.updated_at',?4)
        WHERE source_run=?1 AND json_extract(body,'$.state')='planning'",
        params![
            run,
            if cancelled { "stopped" } else { "plan_failed" },
            if cancelled {
                "Planning stopped."
            } else {
                "The lead finished without a valid plan. Review the thread and try again."
            },
            crate::util::now()
        ],
    )?;
    Ok(())
}

impl Store {
    #[cfg(test)]
    pub(crate) fn record_planning_goal(
        &self,
        thread: &str,
        run_id: &str,
        goal: &CrewGoal,
    ) -> Result<()> {
        self.commit(|tx, _| record_planning(tx, &self.epoch, thread, run_id, goal, None))
    }

    /// Only an admitted user prompt on this exact live run can authorize a new plan.
    /// A delegated result or queued system message cannot impersonate a person's request.
    pub fn crew_goal_user_message(&self, thread: &str, run_id: &str) -> Result<Option<String>> {
        user_message(&self.reader(), thread, run_id, &self.epoch)
    }

    pub fn crew_goal(&self, thread: &str) -> Result<Option<CrewGoal>> {
        latest(&self.reader(), thread)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn create_crew_goal(
        &self,
        thread: &str,
        plan: CrewGoalPlan,
        origin: Option<String>,
    ) -> Result<CrewGoal> {
        self.insert_goal(thread, None, plan, origin)
    }

    pub fn create_crew_goal_for_run(
        &self,
        thread: &str,
        run_id: &str,
        plan: CrewGoalPlan,
        origin: Option<String>,
    ) -> Result<CrewGoal> {
        self.insert_goal(thread, Some(run_id), plan, origin)
    }

    fn insert_goal(
        &self,
        thread: &str,
        run: Option<&str>,
        plan: CrewGoalPlan,
        origin: Option<String>,
    ) -> Result<CrewGoal> {
        let goal = goal::new(plan, origin)?;
        self.commit(|tx, _| {
            if let Some(run_id) = run {
                let message = user_message(tx, thread, run_id, &self.epoch)?;
                let expected = format!(
                    "Run as a Crew goal\nObjective: {}\nAcceptance: {}\nDelivery: {}",
                    goal.plan.objective, goal.plan.acceptance, goal.plan.delivery
                );
                if message.as_deref() != Some(expected.as_str()) {
                    return Err(CoreError::Invalid(
                        "Start a new goal from the current Team request.".into(),
                    ));
                }
                let mut pending = latest(tx, thread)?
                    .filter(|g| g.state == "planning")
                    .ok_or_else(|| {
                        CoreError::Invalid("The planning request is no longer active.".into())
                    })?;
                let source: String = tx.query_row(
                    "SELECT source_run FROM crew_goals WHERE id=?1",
                    [&pending.id],
                    |r| r.get(0),
                )?;
                if source != run_id || pending.origin != goal.origin {
                    return Err(CoreError::Invalid(
                        "The planning request or repository changed.".into(),
                    ));
                }
                pending.plan = goal.plan;
                pending.state = "active".into();
                pending.updated_at = crate::util::now();
                save(tx, thread, &pending)?;
                return Ok(pending);
            }
            if latest(tx, thread)?.is_some_and(|g| matches!(g.state.as_str(), "active" | "paused"))
            {
                return Err(CoreError::CrewTaskBusy(
                    "Finish or stop this thread's current goal first.".into(),
                ));
            }
            tx.execute(
                "INSERT INTO crew_goals (thread_id, id, body, source_run) VALUES (?1, ?2, ?3, ?4)",
                params![thread, goal.id, serde_json::to_string(&goal)?, run],
            )?;
            Ok(goal)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn claim_crew_goal_step(
        &self,
        thread: &str,
        goal_id: &str,
        step_id: &str,
        task_id: &str,
        bot_id: &str,
        bot_name: &str,
        reason: &str,
    ) -> Result<CrewGoal> {
        self.claim_goal(
            thread,
            goal_id,
            Claim {
                step_id,
                task_id,
                bot_id,
                bot_name,
                reason,
                bot: None,
            },
        )
    }

    pub(crate) fn claim_crew_goal_bot(
        &self,
        thread: &str,
        goal_id: &str,
        step_id: &str,
        task_id: &str,
        bot: &CrewBotConfig,
        reason: &str,
    ) -> Result<CrewGoal> {
        self.claim_goal(
            thread,
            goal_id,
            Claim {
                step_id,
                task_id,
                bot_id: &bot.id,
                bot_name: &bot.name,
                reason,
                bot: Some(bot),
            },
        )
    }

    fn claim_goal(&self, thread: &str, goal_id: &str, claim: Claim<'_>) -> Result<CrewGoal> {
        self.commit(|tx, _| {
            let mut goal = current(tx, thread, goal_id)?;
            goal::claim(&mut goal, claim)?;
            save(tx, thread, &goal)?;
            Ok(goal)
        })
    }

    pub(crate) fn start_crew_goal_bot(
        &self,
        thread: &str,
        task_id: &str,
        evidence: Option<&str>,
        provider: &str,
        selection: &ModelSelection,
    ) -> Result<()> {
        self.commit(|tx, _| {
            let mut goal =
                latest(tx, thread)?.ok_or_else(|| CoreError::NotFound("Crew goal".into()))?;
            goal::start_bot(&mut goal, task_id, evidence, provider, selection)?;
            save(tx, thread, &goal)
        })
    }

    /// Only the Git proof path can attach a commit to a successful attempt. Persist
    /// both in one transaction, so a stale result cannot relabel a stopped worker.
    pub(crate) fn finish_crew_goal_writer(
        &self,
        thread: &str,
        task_id: &str,
        tip: &str,
        evidence: &str,
    ) -> Result<()> {
        if !crate::source_control::forge::crew::is_commit(tip) {
            return Err(CoreError::Invalid("Invalid worker commit.".into()));
        }
        self.commit(|tx, _| {
            let mut goal =
                latest(tx, thread)?.ok_or_else(|| CoreError::NotFound("Crew goal".into()))?;
            if !goal::mark(&mut goal, task_id, "succeeded", Some(evidence))? {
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
            save(tx, thread, &goal)
        })
    }

    /// Ordinary channel tasks share this lifecycle and have no goal, so unmatched events are ignored.
    pub fn mark_crew_goal_attempt(
        &self,
        thread: &str,
        task_id: &str,
        state: &str,
        evidence: Option<&str>,
    ) -> Result<()> {
        self.commit(|tx, _| {
            let raw: Option<String> = tx
                .query_row(
                    "SELECT body FROM crew_goals g WHERE thread_id = ?1 AND EXISTS
                 (SELECT 1 FROM json_each(g.body, '$.attempts') a
                  WHERE json_extract(a.value, '$.task_id') = ?2) ORDER BY seq DESC LIMIT 1",
                    params![thread, task_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(raw) = raw {
                let mut goal = decode(&raw)?;
                if goal::mark(&mut goal, task_id, state, evidence)? {
                    save(tx, thread, &goal)?;
                }
            }
            Ok(())
        })
    }

    pub fn invalidate_crew_goal_revision(
        &self,
        thread: &str,
        goal_id: &str,
        head: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            let mut goal = current(tx, thread, goal_id)?;
            if goal::invalidate_revision(&mut goal, head)? {
                save(tx, thread, &goal)?;
            }
            Ok(())
        })
    }

    pub fn control_crew_goal(
        &self,
        thread: &str,
        goal_id: &str,
        action: &str,
        summary: Option<&str>,
    ) -> Result<CrewGoal> {
        self.commit(|tx, _| {
            let mut goal = current(tx, thread, goal_id)?;
            goal::control(&mut goal, action, summary)?;
            if action == "stop" {
                // Clear only this goal's durable queue entries, even if the service dies before
                // the in-memory scheduler and already running children receive the stop.
                for attempt in &goal.attempts {
                    tx.execute(
                        "DELETE FROM crew_bot_queue WHERE thread_id = ?1 AND task_id = ?2",
                        params![thread, attempt.task_id],
                    )?;
                }
            }
            save(tx, thread, &goal)?;
            Ok(goal)
        })
    }

    /// Queued work with a durable FIFO entry is safe to resume. Once execution might have
    /// started, replay would risk a second write. Require a person to reconcile the result.
    pub fn recover_crew_goals(&self) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute("UPDATE crew_goals SET body=json_set(body,'$.state','plan_failed','$.summary','Planning was interrupted. Review the thread and try again.','$.updated_at',?1)
                WHERE json_extract(body,'$.state')='planning' AND NOT EXISTS (
                    SELECT 1 FROM runs WHERE runs.id=crew_goals.source_run AND ended_at IS NULL AND owner_epoch=?2)",
                params![crate::util::now(),self.epoch])?;
            let mut stmt = tx.prepare(
                "SELECT thread_id, body FROM crew_goals
                 WHERE json_extract(body, '$.state') IN ('active', 'paused')",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (thread, raw) in rows {
                let mut goal = decode(&raw)?;
                let mut uncertain = Vec::new();
                for attempt in &goal.attempts {
                    match attempt.state.as_str() {
                        "queued" => {
                            let present: bool = tx.query_row(
                                "SELECT EXISTS(SELECT 1 FROM crew_bot_queue
                                     WHERE thread_id = ?1 AND task_id = ?2 AND bot_id = ?3)",
                                params![thread, attempt.task_id, attempt.bot_id],
                                |row| row.get(0),
                            )?;
                            if present {
                                continue;
                            }
                        }
                        "running" => {
                            tx.execute(
                                "DELETE FROM crew_bot_queue WHERE thread_id = ?1 AND task_id = ?2",
                                params![thread, attempt.task_id],
                            )?;
                        }
                        _ => continue,
                    }
                    uncertain.push(attempt.task_id.clone());
                }
                if !uncertain.is_empty() {
                    for task_id in uncertain {
                        goal::mark(
                            &mut goal,
                            &task_id,
                            "interrupted",
                            Some("The service restarted. Check the previous attempt's effects before resuming."),
                        )?;
                    }
                    if goal.state == "active" {
                        goal::control(&mut goal, "pause", Some("The service restarted. Check interrupted attempts before resuming."))?;
                    }
                    save(tx, &thread, &goal)?;
                } else if goal.state == "active" && !goal.attempts.iter().any(|a| a.state == "queued") {
                    // A lost continuation cannot wake itself. Keep a pending lead note or
                    // a live lead intact, otherwise show the person a recoverable pause.
                    let scheduled: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM runs WHERE thread_id = ?1 AND owner_epoch = ?2 AND ended_at IS NULL)
                         OR EXISTS(SELECT 1 FROM queued_messages WHERE thread_id = ?1 AND crew_note = 1 AND held = 0)",
                        params![thread, self.epoch],
                        |row| row.get(0),
                    )?;
                    if !scheduled {
                        goal::control(&mut goal, "pause", Some("The service restarted before the lead continued. Resume to continue from the saved results."))?;
                        save(tx, &thread, &goal)?;
                    }
                }
            }
            Ok(())
        })
    }
}

impl Store {
    /// A goal may cancel its source and its own system-enqueued wakes only. A person's
    /// turn with identical text, another Crew note and unrelated queue rows survive.
    pub(crate) fn remove_goal_wakes(&self, thread: &str, goal: &str) -> Result<Option<String>> {
        let marker = format!("<crew-goal-wake id=\"{goal}\"/>\n");
        self.commit(|tx,_| {
            tx.execute("DELETE FROM queued_messages WHERE thread_id=?1 AND crew_note=1 AND instr(prompt,?2)=1",params![thread,marker])?;
            Ok(tx.query_row(
                "SELECT r.id FROM runs r WHERE r.thread_id=?1 AND r.ended_at IS NULL AND r.owner_epoch=?2
                 AND (EXISTS (SELECT 1 FROM crew_goals WHERE thread_id=?1 AND id=?3 AND source_run=r.id)
                 OR (r.crew_note=1 AND EXISTS (SELECT 1 FROM thread_messages m WHERE m.thread_id=r.thread_id
                 AND m.run_key=r.id AND m.message_id=r.id || ':prompt' AND instr(m.text,?4)=1))) LIMIT 1",
                params![thread,self.epoch,goal,marker], |row| row.get(0)).optional()?)
        })
    }

    /// Replace delivery wait evidence only if the same live attempt still owns the request.
    /// This compare-and-set excludes parallel retries without spending another attempt.
    pub(crate) fn swap_goal_delivery_wait(
        &self,
        thread: &str,
        goal_id: &str,
        task: &str,
        expected: &str,
        next: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            let mut goal = current(tx, thread, goal_id)?;
            let attempt = goal
                .attempts
                .iter_mut()
                .find(|a| {
                    a.task_id == task
                        && a.state == "running"
                        && a.superseded_at.is_none()
                        && a.bot_id == "chief"
                        && a.evidence.as_deref() == Some(expected)
                })
                .ok_or_else(|| {
                    CoreError::CrewTaskBusy("Delivery changed. Read its current status.".into())
                })?;
            if goal.state != "active"
                && !(goal.state == "paused" && next.starts_with("Waiting for CI "))
            {
                return Err(CoreError::CrewTaskBusy(
                    "Delivery is no longer active.".into(),
                ));
            }
            attempt.evidence = Some(next.chars().take(2000).collect());
            goal.updated_at = crate::util::now();
            save(tx, thread, &goal)
        })
    }
}
