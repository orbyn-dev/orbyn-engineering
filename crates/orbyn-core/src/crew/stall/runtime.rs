//! Runtime for all-channel stall episodes (E1 goal attempts + E2 non-goal channel workers):
//! in-memory episodes, one bounded timer, the existing checkpoint request owner and one safe
//! pause. Cleared on progress, human message/steer/resume, stop/retire, approval, run end and
//! restart (fail-open). Never retries, replays, restarts or requeues a worker.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{CrewGoal, CrewGoalAttempt, RunState};

use super::target::{
    ActiveTarget, active_target, bot_held_or_paused, bot_queued_or_acquiring, bot_running_state,
};

use super::{
    EPISODE_QUIET, EPISODE_REPEATED_FAILURE, EPISODE_STALL, STALL_GRACE_MAX_SECS, StallDecision,
    StallInput, ToolOutcomeClass, decide, is_queued_or_acquiring, pause_label, pause_summary,
    quiet_episode_key, unknown_write_evidence,
};
use crate::app::Core;
use crate::crew::goal::CrewGoalStore;
use crate::crew::session_view::scan_progress_for;
use crate::util::{parse_time, unix_now};

const STALL_EVENT_TAIL: u32 = 5_000;

/// In-memory episode/delivery state for one goal attempt task id. Never persisted; a restart
/// starts empty and fails open (the durable checkpoint row is only a request record).
#[derive(Clone, Debug, Default)]
pub(crate) struct StallAttemptState {
    pub parent_thread_id: String,
    pub episode_key: Option<String>,
    pub episode_kind: Option<&'static str>,
    pub requested_at: Option<i64>,
    pub episodes_used: usize,
    pub pause: Option<StallPauseRecord>,
    pub timer_token: u64,
    /// Deadline of the one active bounded timer; identical re-evaluations re-use it rather than
    /// spawning another timer for the same episode.
    pub timer_deadline: Option<i64>,
}

/// Closed pause record handed from the runtime to run_ended for the status label/summary.
#[derive(Clone, Debug)]
pub(crate) struct StallPauseRecord {
    pub label: &'static str,
    pub summary: String,
    pub cause: &'static str,
}

/// One deterministic evaluation for a channel worker (goal attempt or non-goal crew_delegate
/// worker). now is explicit so tests can drive quiet/stall/grace boundaries without sleeping.
/// Returns true when this call paused the episode. Direct @bot/human work, formal Crew runs and
/// non-channel lanes never have an active channel entry here and are untouched.
pub(crate) async fn evaluate(core: &Arc<Core>, worker: &str, now: i64) -> bool {
    let Some(target) = active_target(core, worker) else {
        return false;
    };
    let ActiveTarget {
        parent,
        task,
        project,
        bot_id: active_bot_id,
        origin_human,
    } = target;
    let goal_now = core.store.crew_goal(&parent).ok().flatten();
    let goal_task = goal_now
        .as_ref()
        .is_some_and(|goal| goal.attempts.iter().any(|attempt| attempt.task_id == task));
    let (goal, attempt): (Option<CrewGoal>, Option<CrewGoalAttempt>) = if goal_task {
        let Some(goal) = goal_now else {
            return false;
        };
        if goal.state != "active" {
            return false;
        }
        let Some(attempt) = goal
            .attempts
            .iter()
            .find(|attempt| {
                attempt.task_id == task
                    && matches!(attempt.state.as_str(), "running" | "queued" | "acquiring")
                    && attempt.superseded_at.is_none()
            })
            .cloned()
        else {
            return false;
        };
        (Some(goal), Some(attempt))
    } else {
        // Non-goal channel workers: channel crew_delegate work only (origin ChiefOfStaff/Bot).
        // Direct @bot/human work has origin Human and is untouched by E2.
        if origin_human {
            return false;
        }
        (None, None)
    };
    let goal_target = goal.is_some();
    let bot_summary = core
        .crew
        .channels
        .thread_bots(&parent)
        .bots
        .into_iter()
        .find(|bot| {
            bot.active_task_id.as_deref() == Some(task.as_str())
                || bot.bot_id.eq_ignore_ascii_case(&active_bot_id)
        });
    let bot_state = bot_summary.as_ref().map(|bot| bot.state);
    let non_goal_state = if goal_target {
        None
    } else {
        bot_state
            .as_ref()
            .and_then(bot_running_state)
            .map(str::to_owned)
    };
    let bot_id = attempt
        .as_ref()
        .map(|attempt| attempt.bot_id.clone())
        .unwrap_or(active_bot_id);
    let attempt_state = attempt
        .as_ref()
        .map(|attempt| attempt.state.clone())
        .or(non_goal_state.clone())
        .unwrap_or_else(|| "running".to_owned());
    let started_hint = attempt
        .as_ref()
        .and_then(|attempt| attempt.started_at.as_deref())
        .and_then(parse_time);
    let waiting_approval = {
        let reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child
            .get(worker)
            .is_some_and(|active| active.waiting_approval)
    };
    let task_state = core
        .store
        .crew_task(&task)
        .ok()
        .flatten()
        .map(|task| task.state);
    let queued_or_acquiring = is_queued_or_acquiring(&attempt_state, task_state.as_deref())
        || bot_state.as_ref().is_some_and(bot_queued_or_acquiring);
    let run_awaiting_approval = core.store.thread(worker).is_ok_and(|thread| {
        thread
            .active_run
            .as_ref()
            .is_some_and(|run| run.state == RunState::AwaitingApproval)
    });
    // Goal CI delivery is the attempt's Waiting for CI evidence (delivery_wait owns that timer);
    // a non-goal channel worker is exempt when its bot summary shows a CI delivery wait.
    let ci_delivery = match &attempt {
        Some(attempt) => {
            attempt.bot_id == "chief"
                && attempt
                    .evidence
                    .as_deref()
                    .and_then(|text| text.lines().next())
                    .is_some_and(|line| line.starts_with("Waiting for CI "))
        }
        None => bot_summary.as_ref().is_some_and(|bot| {
            bot.status_label.contains("Waiting for CI")
                || bot
                    .last_error
                    .as_deref()
                    .is_some_and(|error| error.contains("Waiting for CI"))
        }),
    };
    let has_approval_or_wait = waiting_approval
        || run_awaiting_approval
        || attempt
            .as_ref()
            .is_some_and(|attempt| attempt.wait_reason.is_some())
        || bot_state.as_ref().is_some_and(bot_held_or_paused)
        || task_state
            .as_deref()
            .is_some_and(|state| matches!(state, "verifying" | "needs_person"));
    let events = core
        .store
        .thread_event_tail(worker, STALL_EVENT_TAIL)
        .unwrap_or_default();
    let scan = scan_progress_for(&events, &task);
    let _ = core.reconcile_checkpoint_acks_for_worker(worker);
    let quiet_secs = core.config.crew_quiet_secs.max(1);
    let stall_secs = core.config.crew_stall_secs.max(quiet_secs);
    let grace = quiet_secs.min(STALL_GRACE_MAX_SECS);
    let earliest_event = events.iter().find_map(|row| parse_time(&row.ts));
    let attempt_started = started_hint.or(earliest_event);
    let last_progress = scan.last_progress.into_iter().chain(attempt_started).max();
    let failure = scan.last_tool_outcome == ToolOutcomeClass::Failed
        && scan.failure_streak >= super::FAILURE_CHECKPOINT_STREAK
        && scan.failure_episode_key.is_some();
    let latest_key = if failure {
        scan.failure_episode_key.clone().unwrap_or_default()
    } else {
        quiet_episode_key(&task, scan.progress_generation)
    };
    let idle = last_progress.map(|at| now.saturating_sub(at).max(0));
    let latest_kind = if failure {
        EPISODE_REPEATED_FAILURE
    } else if idle.is_some_and(|idle| idle >= stall_secs) {
        EPISODE_STALL
    } else {
        EPISODE_QUIET
    };
    let state = {
        let reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.stall_episodes.get(&task).cloned().unwrap_or_default()
    };
    if state.pause.is_some() {
        return true;
    }
    let exempt = has_approval_or_wait
        || ci_delivery
        || scan.running_jobs > 0
        || scan.open_tool_calls > 0
        || scan.polling_wait_active;
    if exempt {
        // Approval, CI delivery, a running job, an open call or a successful polling wait is a
        // valid asynchronous wait: no checkpoint, no pause and no timer; the end event re-arms.
        return false;
    }
    let row = core
        .store
        .crew_checkpoint_request_for_episode(&task, &latest_key)
        .ok()
        .flatten();
    // At most one pending ask per attempt across episode keys: a Chief quiet ask and an automatic
    // failure ask never coexist as two pending rows; whichever is pending is reused.
    let pending_task = core
        .store
        .pending_crew_checkpoint_requests_for_worker(worker)
        .ok()
        .and_then(|rows| rows.into_iter().find(|row| row.task_id == task));
    let pending_task_requested = pending_task
        .as_ref()
        .and_then(|row| parse_time(&row.requested_at));
    // Restart fail-open: with no in-memory episode for this attempt, never pause from old durable
    // evidence; the first evaluation adopts/asks once with a fresh grace window.
    let same_episode = state.episode_key.as_deref() == Some(latest_key.as_str());
    let requested_at = if same_episode {
        state
            .requested_at
            .or_else(|| row.as_ref().and_then(|row| parse_time(&row.requested_at)))
            .or(pending_task_requested)
    } else {
        None
    };
    let current_pending = same_episode
        && (row
            .as_ref()
            .is_some_and(|row| row.acknowledged_at.is_none())
            || pending_task.is_some());
    let current_acked = same_episode
        && row
            .as_ref()
            .is_some_and(|row| row.acknowledged_at.is_some())
        && pending_task.is_none();
    let active_run_id = core
        .store
        .thread(worker)
        .ok()
        .and_then(|thread| thread.active_run.map(|run| run.id));
    let write_unknown = core
        .store
        .list_crew_worker_checkpoints(&project)
        .map(|rows| {
            rows.iter().any(|checkpoint| {
                unknown_write_evidence(
                    checkpoint.thread_id.as_deref() == Some(worker),
                    matches!(
                        checkpoint.replay_safety,
                        orbyn_contracts::ReplaySafetyClass::BeforeAccept
                    ),
                    &checkpoint.run_id,
                    parse_time(&checkpoint.created_at),
                    active_run_id.as_deref(),
                    attempt_started,
                )
            })
        })
        .unwrap_or(false);
    let input = StallInput {
        attempt_id: task.clone(),
        now,
        quiet_secs,
        stall_secs,
        running_jobs: scan.running_jobs,
        open_tool_calls: scan.open_tool_calls,
        polling_wait: scan.polling_wait_active,
        has_approval_or_wait,
        ci_delivery,
        queued_or_acquiring,
        last_progress,
        progress_generation: scan.progress_generation,
        failure_streak: scan.failure_streak,
        last_outcome: scan.last_tool_outcome,
        failure_episode_key: scan.failure_episode_key.clone(),
        failure_tool: scan.repeat_tool.clone(),
        write_outcome_unknown: write_unknown,
        episodes_used: state.episodes_used,
        current_key: same_episode.then(|| latest_key.clone()),
        current_requested_at: requested_at,
        current_acked,
        current_pending,
    };
    let decision = decide(&input);
    if queued_or_acquiring {
        // Exercise the queued/acquiring exemption through the same pure decision; never ask or
        // pause while work is queued, acquiring or waiting on a lease. A lease rollback/acquiring
        // transition wins: clear any in-memory episode and invalidate its pending timer so stale
        // pre-rollback evidence cannot pause after the work resumes.
        debug_assert!(matches!(decision, StallDecision::None));
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(state) = reg.stall_episodes.get_mut(&task) {
            state.timer_token = state.timer_token.wrapping_add(1);
            state.timer_deadline = None;
        }
        reg.stall_episodes.remove(&task);
        return false;
    }
    match decision {
        StallDecision::None => {
            // Close a superseded in-memory episode on progress/ack; keep the per-attempt counter.
            {
                let mut reg = core
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if same_episode {
                    if let Some(state) = reg.stall_episodes.get_mut(&task) {
                        state.parent_thread_id = parent.clone();
                        state.episode_kind = Some(latest_kind);
                    }
                } else {
                    let token = reg
                        .stall_episodes
                        .get(&task)
                        .map(|state| state.timer_token)
                        .unwrap_or(0);
                    let episodes_used = reg
                        .stall_episodes
                        .get(&task)
                        .map(|state| state.episodes_used)
                        .unwrap_or(0);
                    reg.stall_episodes.insert(
                        task.clone(),
                        StallAttemptState {
                            parent_thread_id: parent.clone(),
                            episodes_used,
                            timer_token: token.wrapping_add(1),
                            ..Default::default()
                        },
                    );
                }
            }
            let deadline = if failure {
                requested_at.map(|at| at + grace)
            } else {
                match last_progress {
                    Some(progress) if idle.is_some_and(|idle| idle < quiet_secs) => {
                        Some(progress + quiet_secs)
                    }
                    Some(progress) => {
                        requested_at.map(|at| (progress + stall_secs).min(at + grace))
                    }
                    None => None,
                }
            };
            if let Some(deadline) = deadline
                && deadline > now
            {
                schedule_timer(core, worker, &task, &parent, deadline);
            }
            false
        }
        StallDecision::Checkpoint {
            episode_key,
            kind,
            tool: _,
            count: _,
        } => {
            // E2: repeated_failure is a durable kind (migration 142); goal attempts carry
            // goal/step through the E1 owner, non-goal channel workers pass both absent (NULL).
            let checkpoint = match (&goal, &attempt) {
                (Some(goal), Some(attempt)) => {
                    core.auto_goal_checkpoint(
                        &project,
                        &parent,
                        goal,
                        attempt,
                        worker,
                        &episode_key,
                        kind,
                    )
                    .await
                }
                _ => {
                    core.auto_channel_checkpoint(
                        &project,
                        &parent,
                        None,
                        None,
                        &task,
                        &bot_id,
                        worker,
                        &episode_key,
                        kind,
                    )
                    .await
                }
            };
            match checkpoint {
                Ok((_request, created)) => {
                    // Grace is measured from this evaluation's logical now so tests with explicit
                    // now are deterministic; production now is wall time and the durable row
                    // carries the same real timestamp.
                    let requested_at = now;
                    {
                        let mut reg = core
                            .crew
                            .channel_runs
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let state = reg.stall_episodes.entry(task.clone()).or_default();
                        state.parent_thread_id = parent.clone();
                        state.episode_key = Some(episode_key.clone());
                        state.episode_kind = Some(kind);
                        state.requested_at = Some(requested_at);
                        if created {
                            state.episodes_used += 1;
                        } else {
                            state.episodes_used = state.episodes_used.max(1);
                        }
                        state.timer_token = state.timer_token.wrapping_add(1);
                        state.timer_deadline = None;
                    }
                    let deadline = if failure {
                        requested_at + grace
                    } else {
                        let stall_deadline = last_progress.map(|at| at + stall_secs);
                        stall_deadline
                            .map(|deadline| deadline.min(requested_at + grace))
                            .unwrap_or(requested_at + grace)
                    };
                    schedule_timer(core, worker, &task, &parent, deadline.max(now + 1));
                    false
                }
                Err(error) => {
                    tracing::warn!(%error, %worker, "could not record an automatic stall checkpoint");
                    false
                }
            }
        }
        StallDecision::Pause {
            cause,
            episode_key,
            kind,
            tool,
            count,
        } => {
            let label = pause_label(cause);
            let summary = pause_summary(cause, kind, tool.as_deref(), count, &episode_key);
            {
                let mut reg = core
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let state = reg.stall_episodes.entry(task.clone()).or_default();
                state.parent_thread_id = parent.clone();
                state.episode_key = Some(episode_key);
                state.episode_kind = Some(kind);
                state.pause = Some(StallPauseRecord {
                    label,
                    summary: summary.clone(),
                    cause,
                });
                state.timer_token = state.timer_token.wrapping_add(1);
                state.timer_deadline = None;
            }
            // Goal attempts: pause the goal first so idle/wake paths cannot enqueue a retry, then
            // cancel the one active child run. Non-goal channel workers: never create/update a
            // goal; pause the channel task through the existing pause_bot_task/cancel path.
            if goal_target {
                core.pause_current_goal(&parent, &summary);
            }
            let cancelled = core
                .store
                .thread(worker)
                .ok()
                .and_then(|thread| thread.active_run)
                .map(|run| core.runs.cancel(&run.id));
            if cancelled.as_ref().is_some_and(|result| result.is_ok()) {
                // run_ended reads the pause record, applies the closed label/summary, and for a
                // goal attempt records the cancelled attempt; no goal is touched for non-goal work.
                true
            } else if goal_target {
                // No live run to end through run_ended: record the closed cancelled outcome now.
                if let Err(error) =
                    core.store
                        .mark_crew_goal_attempt(&parent, &task, "cancelled", Some(&summary))
                {
                    tracing::warn!(%error, %worker, "could not record the stalled goal attempt");
                }
                core.crew.channels.notify_goal(&parent);
                true
            } else {
                // Non-goal fallback: no live run to cancel. Pause the channel task through the
                // existing bot pause path so the state is visible in crew_thread_bots, then drop
                // the active entry; no goal is created or updated.
                let _ = core.crew.channels.pause_bot_task(
                    &parent,
                    &bot_id,
                    &task,
                    label.to_owned(),
                    Some(summary.clone()),
                    Some(summary.clone()),
                );
                {
                    let mut reg = core
                        .crew
                        .channel_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.active_by_child.remove(worker);
                }
                true
            }
        }
    }
}

fn schedule_timer(core: &Arc<Core>, worker: &str, task: &str, parent: &str, deadline: i64) {
    let token = {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = reg.stall_episodes.entry(task.to_owned()).or_default();
        state.parent_thread_id = parent.to_owned();
        if state.timer_token != 0 && state.timer_deadline == Some(deadline) {
            return;
        }
        state.timer_deadline = Some(deadline);
        state.timer_token = state.timer_token.wrapping_add(1);
        state.timer_token
    };
    let delay = deadline.saturating_sub(unix_now()).max(0) as u64;
    let core = Arc::clone(core);
    let worker = worker.to_owned();
    let task = task.to_owned();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(delay)).await;
        {
            let reg = core
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let current = reg
                .stall_episodes
                .get(&task)
                .is_some_and(|state| state.timer_token == token && state.pause.is_none());
            if !current {
                return;
            }
        }
        {
            let mut reg = core
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(state) = reg.stall_episodes.get_mut(&task)
                && state.timer_token == token
            {
                state.timer_deadline = None;
            }
        }
        let now = deadline.max(unix_now());
        let _ = evaluate(&core, &worker, now).await;
    });
}
