//! G11 delegated-work status: an honest, bounded reading of whether delegated Crew work is
//! finished, derived only from stored session data (workers, goal/channel tasks, background jobs
//! and queued direct messages). It never reads model text, never mutates work, and never counts a
//! checklist or unverified result as complete.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    CrewGoal, CrewGoalAttempt, Project, SessionDelegatedWork, SessionJob, SessionTask,
    SessionWorker, Thread, ThreadBotsResponse,
};
use serde_json::{Value, json};

use super::JOB_ROWS_MAX;
use super::workers::{attempt_group, channel_group};
use crate::app::Core;
use crate::crew::profile::ProjectCrewStore;
use crate::error::Result;
use crate::util::now;

pub(crate) mod context;
pub(crate) use context::source_record;

/// Service-attested marker recorded on a parent thread when a Chief run ends with work remaining
/// (or unknown): metadata and counts only, never model text.
pub(crate) const DELEGATED_WORK_EVENT: &str = "crew.delegated_work";

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn unknown(reason: &str, at: String) -> SessionDelegatedWork {
    SessionDelegatedWork {
        state: "unknown".into(),
        reason: Some(reason.into()),
        at,
        running_workers: 0,
        waiting_workers: 0,
        open_tasks: 0,
        awaiting_verification: 0,
        blocked_tasks: 0,
        ready_tasks: 0,
        running_jobs: 0,
        queued_direct_messages: 0,
    }
}

/// Running/waiting worker counts from the session view's own worker rows.
#[derive(Clone, Copy, Default)]
pub(super) struct WorkerCounts {
    running: u32,
    waiting: u32,
}

impl WorkerCounts {
    pub(super) fn from_workers(workers: &[SessionWorker]) -> Self {
        Self {
            running: count(
                workers
                    .iter()
                    .filter(|worker| worker.group == "running")
                    .count(),
            ),
            waiting: count(
                workers
                    .iter()
                    .filter(|worker| matches!(worker.group.as_str(), "waiting" | "attention"))
                    .count(),
            ),
        }
    }
}

/// Derive the status for one thread from the session view's own rows plus the durable task list
/// and queued direct-message count. Worker counts and shared tasks come from the session view's
/// rows; non-goal channel tasks are the only task rows outside `shared_tasks`.
pub(super) fn derive(
    core: &Core,
    thread: &Thread,
    project: &Project,
    goal: Option<&CrewGoal>,
    worker_counts: WorkerCounts,
    shared_tasks: &[SessionTask],
    jobs: &[SessionJob],
) -> SessionDelegatedWork {
    let at = now();
    if thread.scratch {
        return unknown("scratch_thread", at);
    }
    if !project.trusted {
        return unknown("untrusted_project", at);
    }

    let running_workers = worker_counts.running;
    let waiting_workers = worker_counts.waiting;

    // Goal shared tasks: four disjoint incomplete buckets.
    let mut open_tasks = 0usize;
    let mut awaiting_verification = 0usize;
    let mut blocked_tasks = 0usize;
    let mut ready_tasks = 0usize;
    for task in shared_tasks {
        match task.state.as_str() {
            "completed" => {
                if !matches!(task.verification.as_str(), "verified" | "not_required") {
                    awaiting_verification += 1;
                }
            }
            "blocked" => blocked_tasks += 1,
            "pending" => ready_tasks += 1,
            _ => open_tasks += 1,
        }
    }

    let mut incomplete = false;
    // Non-goal channel tasks are not on the goal board; fold them into the same honest buckets.
    let goal_tasks: BTreeSet<&str> = goal
        .map(|goal| {
            goal.attempts
                .iter()
                .map(|attempt| attempt.task_id.as_str())
                .collect()
        })
        .unwrap_or_default();
    let mut non_goal_work = false;
    match core.store.crew_tasks_led_by(&thread.id) {
        Ok(tasks) => {
            for task in tasks {
                if goal_tasks.contains(task.id.as_str()) {
                    continue;
                }
                if task.state == "cancelled" {
                    continue;
                }
                non_goal_work = true;
                match task.state.as_str() {
                    "passed" => {}
                    "verifying" => awaiting_verification += 1,
                    "briefed" => ready_tasks += 1,
                    _ => open_tasks += 1,
                }
            }
        }
        Err(_) => incomplete = true,
    }

    let running_jobs = count(jobs.iter().filter(|job| job.state == "running").count());
    // The job list is capped and sorted running-first. If every returned row is running and the
    // cap is reached, more running jobs may be hidden; never claim complete from a partial list.
    if jobs.len() >= JOB_ROWS_MAX && running_jobs == count(jobs.len()) {
        incomplete = true;
    }

    let queued_direct_messages = match core.store.pending_direct_bot_messages_count(&thread.id) {
        Ok(count) => count,
        Err(_) => {
            incomplete = true;
            0
        }
    };

    let has_work = !shared_tasks.is_empty()
        || non_goal_work
        || running_workers > 0
        || waiting_workers > 0
        || running_jobs > 0
        || queued_direct_messages > 0;
    let all_tasks_clear =
        open_tasks == 0 && awaiting_verification == 0 && blocked_tasks == 0 && ready_tasks == 0;
    let all_clear = running_workers == 0
        && waiting_workers == 0
        && all_tasks_clear
        && running_jobs == 0
        && queued_direct_messages == 0;
    let (state, reason) = if incomplete {
        ("unknown", Some("data_incomplete".to_owned()))
    } else if !has_work {
        ("none", None)
    } else if all_clear {
        ("complete", None)
    } else {
        ("work_remaining", None)
    };

    SessionDelegatedWork {
        state: state.into(),
        reason,
        at,
        running_workers,
        waiting_workers,
        open_tasks: count(open_tasks),
        awaiting_verification: count(awaiting_verification),
        blocked_tasks: count(blocked_tasks),
        ready_tasks: count(ready_tasks),
        running_jobs,
        queued_direct_messages,
    }
}

/// Compute worker counts synchronously exactly as the session view builds its worker rows: channel
/// bots first (their channel state decides the group), then the latest non-superseded goal attempt
/// for each bot not already represented by a channel bot (held tasks read attention).
fn sync_worker_counts(
    core: &Core,
    channel: &ThreadBotsResponse,
    goal: Option<&CrewGoal>,
) -> WorkerCounts {
    let mut counts = WorkerCounts::default();
    for bot in &channel.bots {
        match channel_group(bot.state) {
            "running" => counts.running = counts.running.saturating_add(1),
            "waiting" | "attention" => counts.waiting = counts.waiting.saturating_add(1),
            _ => {}
        }
    }
    let Some(goal) = goal else {
        return counts;
    };
    let mut latest: BTreeMap<String, &CrewGoalAttempt> = BTreeMap::new();
    for attempt in &goal.attempts {
        if attempt.superseded_at.is_some() {
            continue;
        }
        let key = attempt.bot_id.to_ascii_lowercase();
        let replace = latest.get(&key).is_none_or(|current| {
            (attempt.queued_at.as_str(), attempt.task_id.as_str())
                > (current.queued_at.as_str(), current.task_id.as_str())
        });
        if replace {
            latest.insert(key, attempt);
        }
    }
    for attempt in latest.values() {
        if channel
            .bots
            .iter()
            .any(|bot| bot.bot_id.eq_ignore_ascii_case(&attempt.bot_id))
        {
            continue;
        }
        let held = core
            .store
            .crew_task(&attempt.task_id)
            .ok()
            .flatten()
            .is_some_and(|task| task.state == "needs_person");
        let group = if held {
            "attention"
        } else {
            attempt_group(&attempt.state).0
        };
        match group {
            "running" => counts.running = counts.running.saturating_add(1),
            "waiting" | "attention" => counts.waiting = counts.waiting.saturating_add(1),
            _ => {}
        }
    }
    counts
}

/// The current delegated-work status computed without engine probes. Used at run start to build the
/// G11 context note; it derives from the same stored rows as the session view's `delegated_work`.
pub(crate) fn session_status(core: &Core, thread_id: &str) -> Result<SessionDelegatedWork> {
    let thread = core.store.thread(thread_id)?;
    let project = core.store.project(&thread.project_id)?;
    let channel = core.crew_thread_bots(thread_id)?;
    let goal = channel.goal.clone();
    let profile = ProjectCrewStore::new(core.store.clone())
        .profile(&thread.project_id)
        .ok();
    let (task_workers, threads_to_read) =
        core.session_job_threads(thread_id, &channel, goal.as_ref());
    let mut events_by_thread = BTreeMap::new();
    for id in &threads_to_read {
        events_by_thread.insert(
            id.clone(),
            core.store.thread_event_tail(id, super::EVENT_TAIL)?,
        );
    }
    let shared_tasks = super::session_shared_tasks(
        core,
        goal.as_ref(),
        profile.as_ref(),
        &task_workers,
        &BTreeMap::new(),
    );
    let jobs = super::session_jobs(thread_id, &events_by_thread);
    let worker_counts = sync_worker_counts(core, &channel, goal.as_ref());
    Ok(derive(
        core,
        &thread,
        &project,
        goal.as_ref(),
        worker_counts,
        &shared_tasks,
        &jobs,
    ))
}

/// The marker payload written at a Chief run end. Counts and state only; no titles, text, paths or
/// ids beyond the run id and timestamp.
fn marker_value(status: &SessionDelegatedWork, run_id: &str) -> Value {
    json!({
        "schema": 1,
        "kind": "delegated_work",
        "state": status.state,
        "reason": status.reason,
        "at": status.at,
        "run_id": run_id,
        "running_workers": status.running_workers,
        "waiting_workers": status.waiting_workers,
        "open_tasks": status.open_tasks,
        "awaiting_verification": status.awaiting_verification,
        "blocked_tasks": status.blocked_tasks,
        "ready_tasks": status.ready_tasks,
        "running_jobs": status.running_jobs,
        "queued_direct_messages": status.queued_direct_messages,
        "no_side_effects": true,
    })
}

impl Core {
    /// Record the structural G11 marker on `thread_id` after a parent/Chief run ends. Writes only
    /// when the live derived state is `work_remaining` or `unknown`; `complete`/`none` need no
    /// warning marker. The event is service-attested (the pump drops provider copies); it never
    /// changes the model reply, work, or any record other than this metadata event.
    pub(crate) async fn record_delegated_work_marker(&self, thread_id: &str, run_id: &str) {
        if !self.crew_enabled() {
            return;
        }
        let Ok(view) = self.crew_thread_session(thread_id).await else {
            return;
        };
        let Some(status) = view.delegated_work else {
            return;
        };
        if !matches!(status.state.as_str(), "work_remaining" | "unknown") {
            return;
        }
        if let Err(error) = self.store.note_thread_event(
            thread_id,
            DELEGATED_WORK_EVENT,
            marker_value(&status, run_id),
        ) {
            tracing::warn!(%error, thread = %thread_id, "could not record delegated work status");
        }
    }
}
