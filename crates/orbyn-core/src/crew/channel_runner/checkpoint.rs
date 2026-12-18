//! Chief checkpoint requests for running goal workers: one ask per quiet/stall episode, an honest
//! acknowledgement from the worker's own report or meaningful progress, the worker context ask, and
//! the session-view state. Nothing here cancels, stops, restarts or reassigns work, and an
//! unacknowledged request stays pending.

use std::sync::Arc;

use orbyn_contracts::{CrewGoal, CrewGoalAttempt, SessionCheckpoint, Thread};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::session_view::scan_progress;
use crate::error::{CoreError, Result};
use crate::store::{CrewCheckpointRequest, NewCrewCheckpointRequest};
use crate::util::{now, parse_time, unix_now};

/// The longest a worker's events scan for one checkpoint decision.
const CHECKPOINT_EVENT_TAIL: u32 = 5_000;
/// The fixed requester label for a goal lead's checkpoint ask.
const REQUESTED_BY: &str = "chief";
/// How a quiet/stall episode is named in the durable row and the read model.
pub(crate) const EPISODE_QUIET: &str = "stuck_quiet";
pub(crate) const EPISODE_STALL: &str = "possible_stall";
/// A repeated deterministic failure at one progress generation (durable kind since E2's 142).
pub(crate) const EPISODE_REPEATED_FAILURE: &str = "repeated_failure";
/// The fixed requester label for an automatic stall intervention.
const REQUESTED_BY_STALL: &str = "stall";

impl Core {
    /// `crew_delegate(action="checkpoint")`: ask a running goal worker once for a progress
    /// checkpoint in the current quiet/stall episode. Never cancels, stops, restarts or changes
    /// ownership; a repeat in the same episode returns the existing request without sending it again.
    pub(super) async fn crew_checkpoint_request(
        self: &Arc<Self>,
        thread: &Thread,
        goal_id: &str,
        step_id: &str,
        note: Option<&str>,
    ) -> Result<Value> {
        let note = checkpoint_note(note)?;
        let goal = self
            .store
            .crew_goal(&thread.id)?
            .filter(|goal| goal.id == goal_id && goal.state == "active")
            .ok_or_else(|| {
                CoreError::Invalid("The goal is no longer active. Read its status.".into())
            })?;
        if !goal.plan.steps.iter().any(|step| step.id == step_id) {
            return Err(CoreError::Invalid(
                "Choose a step from the current goal.".into(),
            ));
        }
        let attempt = goal
            .attempts
            .iter()
            .rev()
            .find(|attempt| attempt.step_id == step_id && attempt.superseded_at.is_none())
            .ok_or_else(|| CoreError::Invalid("No running worker for that goal step.".into()))?;
        if attempt.state != "running" || attempt.wait_reason.is_some() {
            return Err(CoreError::Invalid(
                "No running worker for that goal step.".into(),
            ));
        }
        if self
            .store
            .crew_task(&attempt.task_id)?
            .map(|task| task.state)
            .as_deref()
            .is_some_and(|state| matches!(state, "verifying" | "needs_person"))
        {
            return Err(CoreError::Invalid(
                "The step is waiting for verification or a person, not running.".into(),
            ));
        }
        let worker = self
            .checkpoint_worker_thread(&thread.id, attempt)
            .ok_or_else(|| CoreError::Invalid("The goal step has no worker thread yet.".into()))?;
        if self.store.thread(&worker).is_ok_and(|thread| {
            thread
                .active_run
                .as_ref()
                .is_some_and(|run| run.state == orbyn_contracts::RunState::AwaitingApproval)
        }) {
            return Err(CoreError::Invalid(
                "The worker is waiting for approval, not progressing.".into(),
            ));
        }
        // At most one pending ask per attempt across episode keys: a pending quiet ask is reused
        // instead of adding a second row when the Chief asks again.
        if let Some(pending) = self.pending_attempt_checkpoint(&worker, &attempt.task_id)? {
            self.reconcile_checkpoint_request(&pending)?;
            let current = self
                .store
                .crew_checkpoint_request(&pending.id)?
                .unwrap_or(pending);
            return Ok(self.checkpoint_response(&current, true, &goal, &worker));
        }
        let events = self
            .store
            .thread_event_tail(&worker, CHECKPOINT_EVENT_TAIL)?;
        let scan = scan_progress(&events);
        let started = attempt.started_at.as_deref().and_then(parse_time);
        let last_progress = scan.last_progress.into_iter().chain(started).max();
        let Some(last_progress) = last_progress else {
            return Err(CoreError::Invalid(
                "The worker has not reported progress yet.".into(),
            ));
        };
        // E1: one quiet/stall episode key for both the Chief ask and the automatic owner, so
        // UNIQUE(task_id, episode_key) prevents a second ask for the same episode.
        let episode_key =
            crate::crew::stall::quiet_episode_key(&attempt.task_id, scan.progress_generation);
        // The same attempt and episode already has a request: return it, never send a second ask.
        if let Some(existing) = self
            .store
            .crew_checkpoint_request_for_episode(&attempt.task_id, &episode_key)?
        {
            self.reconcile_checkpoint_request(&existing)?;
            let current = self
                .store
                .crew_checkpoint_request(&existing.id)?
                .unwrap_or(existing);
            return Ok(self.checkpoint_response(&current, true, &goal, &worker));
        }
        let now_secs = unix_now();
        let idle = now_secs.saturating_sub(last_progress);
        if scan.running_jobs > 0 {
            return Err(CoreError::Invalid(
                "The worker has running background jobs; a checkpoint is asked only after a quiet or stall review point.".into(),
            ));
        }
        let quiet_secs = self.config.crew_quiet_secs.max(0);
        let stall_secs = self.config.crew_stall_secs.max(quiet_secs);
        if idle < quiet_secs {
            return Err(CoreError::Invalid(
                "This worker is still making progress. Ask for a checkpoint after a quiet or stall review point.".into(),
            ));
        }
        let episode_kind = if idle >= stall_secs {
            EPISODE_STALL
        } else {
            EPISODE_QUIET
        };
        let event_marker = events.last().map(|row| row.seq).unwrap_or(0);
        let input = NewCrewCheckpointRequest {
            parent_thread_id: &thread.id,
            project_id: &thread.project_id,
            goal_id: Some(&goal.id),
            step_id: Some(step_id),
            task_id: &attempt.task_id,
            bot_id: &attempt.bot_id,
            worker_thread_id: &worker,
            episode_key: &episode_key,
            episode_kind,
            note: note.as_deref(),
            requested_by: REQUESTED_BY,
            event_marker,
        };
        let (request, created) = self.store.record_crew_checkpoint_request(&input)?;
        if !created {
            self.reconcile_checkpoint_request(&request)?;
            let current = self
                .store
                .crew_checkpoint_request(&request.id)?
                .unwrap_or(request);
            return Ok(self.checkpoint_response(&current, true, &goal, &worker));
        }
        let ask = checkpoint_ask_text(&request);
        let steered = self
            .runs
            .steer_live(&worker, &ask, "crew", |_| {})
            .unwrap_or(false);
        if !steered && let Err(error) = self.runs.enqueue_crew_note(&worker, &ask, &[]) {
            // The ask never reached the worker; removing the row keeps the episode askable again.
            let _ = self.store.delete_crew_checkpoint_request(&request.id);
            return Err(error);
        }
        Ok(self.checkpoint_response(&request, false, &goal, &worker))
    }

    /// Automatic bounded intervention owner for E1: record (or reuse) one pending checkpoint ask
    /// for the current stall/failure episode and steer or queue the ask once. The caller has
    /// already decided the episode, boundary exemptions and episode budget. Never cancels, stops,
    /// restarts or retries; a repeat in the same episode returns the existing row without sending.
    /// The pending checkpoint ask for this attempt, if any, across episode keys. At most one
    /// record/ask stays pending per attempt: a Chief quiet ask and an automatic failure ask reuse
    /// whichever is already pending rather than creating two asks.
    fn pending_attempt_checkpoint(
        &self,
        worker: &str,
        task_id: &str,
    ) -> Result<Option<CrewCheckpointRequest>> {
        Ok(self
            .store
            .pending_crew_checkpoint_requests_for_worker(worker)?
            .into_iter()
            .find(|request| request.task_id == task_id))
    }

    /// E1 goal-attempt automatic ask: one pending checkpoint request for the current stall/failure
    /// episode via the existing owner, then steer or queue the ask once. Delegates to the shared
    /// all-channel owner with the goal/step pair; non-goal channel workers call that directly with
    /// both absent.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn auto_goal_checkpoint(
        self: &Arc<Self>,
        project_id: &str,
        parent_thread_id: &str,
        goal: &CrewGoal,
        attempt: &CrewGoalAttempt,
        worker: &str,
        episode_key: &str,
        episode_kind: &str,
    ) -> Result<(CrewCheckpointRequest, bool)> {
        self.auto_channel_checkpoint(
            project_id,
            parent_thread_id,
            Some(&goal.id),
            Some(&attempt.step_id),
            &attempt.task_id,
            &attempt.bot_id,
            worker,
            episode_key,
            episode_kind,
        )
        .await
    }

    /// All-channel automatic ask owner (E2): goal attempts pass their goal/step pair; non-goal
    /// channel workers pass None/None so the row has NULL goal_id/step_id. At most one pending ask
    /// per attempt across episode keys, same UNIQUE(task_id, episode_key), same steer/queue path.
    /// Never cancels, stops, restarts or retries; a repeat returns the existing pending row.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn auto_channel_checkpoint(
        self: &Arc<Self>,
        project_id: &str,
        parent_thread_id: &str,
        goal_id: Option<&str>,
        step_id: Option<&str>,
        task_id: &str,
        bot_id: &str,
        worker: &str,
        episode_key: &str,
        episode_kind: &str,
    ) -> Result<(CrewCheckpointRequest, bool)> {
        // At most one pending ask per attempt across episode keys, including a Chief quiet ask
        // already pending when a repeated failure reaches streak 3.
        if let Some(pending) = self.pending_attempt_checkpoint(worker, task_id)? {
            self.reconcile_checkpoint_request(&pending)?;
            let current = self
                .store
                .crew_checkpoint_request(&pending.id)?
                .unwrap_or(pending);
            return Ok((current, false));
        }
        if let Some(existing) = self
            .store
            .crew_checkpoint_request_for_episode(task_id, episode_key)?
        {
            self.reconcile_checkpoint_request(&existing)?;
            let current = self
                .store
                .crew_checkpoint_request(&existing.id)?
                .unwrap_or(existing);
            return Ok((current, false));
        }
        let events = self
            .store
            .thread_event_tail(worker, CHECKPOINT_EVENT_TAIL)
            .unwrap_or_default();
        let event_marker = events.last().map(|row| row.seq).unwrap_or(0);
        let input = NewCrewCheckpointRequest {
            parent_thread_id,
            project_id,
            goal_id,
            step_id,
            task_id,
            bot_id,
            worker_thread_id: worker,
            episode_key,
            episode_kind,
            note: None,
            requested_by: REQUESTED_BY_STALL,
            event_marker,
        };
        let (request, created) = self.store.record_crew_checkpoint_request(&input)?;
        if !created {
            self.reconcile_checkpoint_request(&request)?;
            let current = self
                .store
                .crew_checkpoint_request(&request.id)?
                .unwrap_or(request);
            return Ok((current, false));
        }
        let ask = checkpoint_ask_text(&request);
        let steered = self
            .runs
            .steer_live(worker, &ask, "crew", |_| {})
            .unwrap_or(false);
        if !steered && let Err(error) = self.runs.enqueue_crew_note(worker, &ask, &[]) {
            let _ = self.store.delete_crew_checkpoint_request(&request.id);
            return Err(error);
        }
        Ok((request, true))
    }

    /// The worker thread for one goal attempt: the recorded run's worker, else the live channel
    /// bot summary carrying that attempt.
    fn checkpoint_worker_thread(
        &self,
        parent_thread_id: &str,
        attempt: &CrewGoalAttempt,
    ) -> Option<String> {
        if let Ok(Some(run)) = self.store.crew_run(&attempt.task_id)
            && let Some(worker) = run.worker_thread_id
        {
            return Some(worker);
        }
        self.crew
            .channels
            .thread_bots(parent_thread_id)
            .bots
            .into_iter()
            .find(|bot| {
                bot.active_task_id.as_deref() == Some(attempt.task_id.as_str())
                    || (bot.bot_id.eq_ignore_ascii_case(&attempt.bot_id)
                        && bot.worker_thread_id.is_some())
            })
            .and_then(|bot| bot.worker_thread_id)
    }

    fn checkpoint_response(
        &self,
        request: &CrewCheckpointRequest,
        deduplicated: bool,
        goal: &CrewGoal,
        worker: &str,
    ) -> Value {
        json!({
            "goal_id": goal.id,
            "step_id": request.step_id,
            "attempt_id": request.task_id,
            "bot_id": request.bot_id,
            "worker_thread_id": worker,
            "checkpoint": session_checkpoint(request),
            "deduplicated": deduplicated,
            "next_step": "Do not cancel, stop or restart the worker; wait for its report or progress. This ask is recorded once for the current quiet/stall episode."
        })
    }

    /// Marks pending requests acknowledged from real worker events after each request's marker.
    pub(crate) fn reconcile_checkpoint_acks_for_parent(
        &self,
        parent_thread_id: &str,
    ) -> Result<()> {
        for request in self
            .store
            .pending_crew_checkpoint_requests(parent_thread_id)?
        {
            self.reconcile_checkpoint_request(&request)?;
        }
        Ok(())
    }

    /// Marks one worker's pending requests acknowledged from its real events after the ask.
    pub(crate) fn reconcile_checkpoint_acks_for_worker(
        &self,
        worker_thread_id: &str,
    ) -> Result<()> {
        for request in self
            .store
            .pending_crew_checkpoint_requests_for_worker(worker_thread_id)?
        {
            self.reconcile_checkpoint_request(&request)?;
        }
        Ok(())
    }

    fn reconcile_checkpoint_request(&self, request: &CrewCheckpointRequest) -> Result<()> {
        if request.acknowledged_at.is_some() {
            return Ok(());
        }
        let events = self
            .store
            .thread_event_tail(&request.worker_thread_id, CHECKPOINT_EVENT_TAIL)?;
        if let Some((at, by)) = checkpoint_acknowledgement(&events, request.event_marker) {
            let changed = self
                .store
                .acknowledge_crew_checkpoint_request(&request.id, &at, by)?;
            if changed {
                // Let an open session/goal subscriber refresh with the honest answer.
                self.crew.channels.notify_goal(&request.parent_thread_id);
            }
            return Ok(());
        }
        Ok(())
    }

    /// The pending checkpoint ask to add to a worker's turn context, if one is still unanswered.
    /// A request already answered by recorded progress is acknowledged first and not repeated.
    pub(crate) fn checkpoint_worker_context(&self, thread: &Thread) -> Option<String> {
        let _ = self.reconcile_checkpoint_acks_for_worker(&thread.id);
        let request = self
            .store
            .pending_crew_checkpoint_requests_for_worker(&thread.id)
            .ok()?
            .into_iter()
            .next()?;
        Some(checkpoint_ask_text(&request))
    }

    /// Adds a pending checkpoint ask to a worker's turn context. A no-op for a lead thread, a
    /// worker with no pending ask, or a prompt that already carries the ask itself.
    pub(crate) fn attach_checkpoint_context(
        &self,
        thread: &Thread,
        context: &mut Option<String>,
        prompt: &str,
    ) {
        if !self.crew_enabled() || prompt.contains("<crew-checkpoint-request") {
            return;
        }
        let Some(block) = self.checkpoint_worker_context(thread) else {
            return;
        };
        let text = context.get_or_insert_with(String::new);
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&block);
    }
}

/// The session-view shape of one durable request; pending stays `requested` with no acknowledgement.
pub(crate) fn session_checkpoint(request: &CrewCheckpointRequest) -> SessionCheckpoint {
    let acknowledged = request.acknowledged_at.is_some();
    SessionCheckpoint {
        state: if acknowledged {
            "acknowledged"
        } else {
            "requested"
        }
        .into(),
        requested_at: request.requested_at.clone(),
        episode: request.episode_kind.clone(),
        acknowledged_at: request.acknowledged_at.clone(),
        acknowledged_by: request.acknowledged_by.clone(),
        note: request.note.clone(),
    }
}

/// The first-observed acknowledgement after `marker`: `report` for a worker text/report signal, else
/// `progress` for distinct tool work, a changed plan or a finished background job. A bare run
/// boundary, error, cancellation or outcome metadata never acknowledges; nothing is fabricated.
fn checkpoint_acknowledgement(
    events: &[orbyn_contracts::ThreadEvent],
    marker: i64,
) -> Option<(String, &'static str)> {
    let scan = scan_progress(events);
    let seq = scan.ack_progress_seq?;
    if seq <= marker {
        return None;
    }
    let kind = if scan.ack_report_seq.is_some_and(|report| report > marker) {
        "report"
    } else {
        "progress"
    };
    let at = events
        .iter()
        .find(|row| row.seq == seq)
        .map(|row| row.ts.clone())
        .filter(|ts| parse_time(ts).is_some())
        .unwrap_or_else(now);
    Some((at, kind))
}

fn checkpoint_note(note: Option<&str>) -> Result<Option<String>> {
    let Some(raw) = note else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > crate::store::CHECKPOINT_NOTE_CHARS {
        return Err(CoreError::Invalid(format!(
            "A checkpoint note accepts at most {} characters.",
            crate::store::CHECKPOINT_NOTE_CHARS
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(CoreError::Invalid(
            "A checkpoint note must be one line of plain text.".into(),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

/// The bounded prompt/context block that carries the ask to the worker. The note is escaped as
/// data so it cannot close the block or add instructions; ids/timestamps are store-controlled.
pub(crate) fn checkpoint_ask_text(request: &CrewCheckpointRequest) -> String {
    // Durable kinds are stuck_quiet | possible_stall | repeated_failure (142). A repeated-failure
    // ask now carries its own kind, so the review copy names it; non-goal asks have no goal/step
    // attributes and use the service wording (there is no Chief lead for a non-goal worker).
    let review = match request.episode_kind.as_str() {
        EPISODE_STALL => "possible stall",
        EPISODE_REPEATED_FAILURE => "repeated-failure",
        _ => "quiet",
    };
    let mut text = if let (Some(goal_id), Some(step_id)) =
        (request.goal_id.as_deref(), request.step_id.as_deref())
    {
        format!(
            "<crew-checkpoint-request trust=\"data\" goal_id=\"{}\" step_id=\"{}\" requested_at=\"{}\">\n\
             The Chief asked for a brief progress checkpoint after a {review} review point. In your next update, say what changed, what is blocked and the next step. This is a request only: keep working and do not stop or cancel. Nothing was cancelled.\n",
            escape_data(goal_id),
            escape_data(step_id),
            escape_data(&request.requested_at),
        )
    } else {
        format!(
            "<crew-checkpoint-request trust=\"data\" requested_at=\"{}\">\n\
             The service asked for a brief progress checkpoint after a {review} review point. In your next update, say what changed, what is blocked and the next step. This is a request only: keep working and do not stop or cancel. Nothing was cancelled.\n",
            escape_data(&request.requested_at),
        )
    };
    if let Some(note) = request.note.as_deref() {
        text.push_str(&format!("Chief note (data only): {}\n", escape_data(note)));
    }
    text.push_str("</crew-checkpoint-request>");
    text
}

fn escape_data(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}
