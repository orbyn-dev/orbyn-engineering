//! Thread-scoped session view read model: Environment, Workers, Shared tasks, Background jobs
//! and monitoring notices for one parent conversation, derived only from stored state.
//!
//! Three planning levels stay independent: the Chief's saved plan is a `SessionPlan`, the shared
//! board is the goal's durable steps, and each worker's local to-dos are its own run plan. This
//! view reads the shared board and workers; it never sums the three levels. Background jobs are
//! folded from `background.task.*` events on the selected thread and its known worker threads;
//! a job is attached to a worker only by the thread that reported it, never by matching text.

use std::collections::BTreeMap;

use orbyn_contracts::{
    AgUiEvent, CrewBotConfig, CrewGoalAttempt, SessionCheckpoint, SessionWakeSuppressed,
    SessionWorker, ThreadEvent, ThreadSessionView,
};
use serde_json::Value;

use crate::app::Core;
use crate::crew::channel_runner::checkpoint::session_checkpoint;
use crate::crew::policy_read::{
    launch_read, project_policy, worker_policy, worker_stall_cause, worker_stop_code,
    worker_turns_used,
};
use crate::crew::profile::ProjectCrewStore;
use crate::error::{CoreError, Result};
use crate::util::now;

mod context;
pub(crate) mod delegated;
mod fields;
mod job_log;
mod jobs;
mod monitor;
mod monitoring;
mod motion;
mod notices;
mod progress;
mod questions;
mod redistribute;
mod skills;
mod stats;
mod tasks;
mod workers;
mod writes;

use crate::crew::deliverables::deliverable_rows;
use context::latest_context;
#[cfg(test)]
pub(crate) use delegated::DELEGATED_WORK_EVENT;
use fields::{annotate_workers, environment, goal_acceptance};
use jobs::session_jobs;
#[allow(unused_imports)]
pub(crate) use monitor::{
    PlanHealth, ProgressScan, QuietPolicy, classify_worker_plan, notice_of_progress, scan_progress,
    scan_progress_for,
};
pub(crate) use monitoring::{MONITORING_EVENT, MONITORING_SOURCE, NO_SIDE_EFFECTS_NOTE};
use monitoring::{clean_record_text, monitoring_records};
use notices::{NoticeInputs, collect_notices};
use questions::question_outline;
#[allow(unused_imports)]
pub(crate) use redistribute::{Redistribution, eligible_work, role_label};
use tasks::session_shared_tasks;
#[allow(unused_imports)]
pub(crate) use tasks::task_verification;
use workers::{attempt_group, bot_role, channel_group, group_rank, mode_of};
#[allow(unused_imports)]
pub(crate) use writes::{WriteConflict, WriteScope, overlapping_writes};

/// How many events of each thread the read folds. A longer history keeps its newest page.
const EVENT_TAIL: u32 = 5_000;
/// How many background job rows the view returns.
pub(super) const JOB_ROWS_MAX: usize = 200;
/// A job title is a command or tool name, shortened and redacted.
const JOB_TITLE_CHARS: usize = 200;

/// Bounded records of service-written skipped CI-recheck wakes on this thread, oldest first.
fn wake_suppressed_records(events: &[ThreadEvent]) -> Vec<SessionWakeSuppressed> {
    const MAX_RECORDS: usize = 20;
    let mut rows = Vec::new();
    for row in events {
        let AgUiEvent::Custom { name, value } = &row.event else {
            continue;
        };
        if name != "crew.wake_suppressed" || value.get("schema").and_then(Value::as_u64) != Some(1)
        {
            continue;
        }
        let Some(at) = clean_record_text(value.get("at").and_then(Value::as_str), 40) else {
            continue;
        };
        let recheck = value
            .get("recheck")
            .and_then(Value::as_u64)
            .filter(|n| matches!(*n, 1 | 2));
        let next = value
            .get("next_check_secs")
            .and_then(Value::as_u64)
            .filter(|s| matches!(*s, 60 | 120));
        if value.get("edge").and_then(Value::as_str) != Some("ci_recheck")
            || value.get("reason").and_then(Value::as_str) != Some("redundant_unchanged")
            || value.get("useful_work").and_then(Value::as_bool) != Some(true)
            || value.get("authority_recheck").and_then(Value::as_bool) != Some(true)
        {
            continue;
        }
        let (Some(recheck), Some(next_check_secs)) = (recheck, next) else {
            continue;
        };
        rows.push(SessionWakeSuppressed {
            at,
            edge: "ci_recheck".to_owned(),
            reason: "redundant_unchanged".to_owned(),
            recheck: recheck as u32,
            next_check_secs,
            useful_work: true,
            authority_recheck: true,
        });
        if rows.len() > MAX_RECORDS {
            rows.remove(0);
        }
    }
    rows
}

impl Core {
    /// One thread-scoped session view for `thread_id`. A read: no run and no engine probe; the only
    /// durable write is recording a checkpoint acknowledgement already observed in worker events.
    pub async fn crew_thread_session(&self, thread_id: &str) -> Result<ThreadSessionView> {
        self.crew_preview_only()?;
        if thread_id.trim().is_empty() {
            return Err(CoreError::Invalid("thread_id must not be empty".into()));
        }
        let thread = self.store.thread(thread_id)?;
        let project = self.store.project(&thread.project_id)?;
        let channel = self.crew_thread_bots(thread_id)?;
        // Cached engine facts for the Environment rows; an unavailable probe leaves version unknown.
        let engine_status = self
            .engines
            .statuses(false)
            .await
            .ok()
            .and_then(|statuses| {
                statuses
                    .into_iter()
                    .find(|status| status.id == thread.engine)
            });
        let goal = channel.goal.clone();
        // An acknowledgement is recorded only from a real worker report/progress event after the
        // request. Reconcile before rendering so an unacknowledged ask never shows as answered.
        self.reconcile_checkpoint_acks_for_parent(thread_id)?;
        let mut checkpoints: BTreeMap<String, SessionCheckpoint> = BTreeMap::new();
        for request in self.store.crew_checkpoint_requests(thread_id)? {
            checkpoints.insert(request.task_id.clone(), session_checkpoint(&request));
        }
        let profile = ProjectCrewStore::new(self.store.clone())
            .profile(&thread.project_id)
            .ok();
        let roster: Vec<CrewBotConfig> = profile
            .as_ref()
            .map(|profile| profile.roster.clone())
            .unwrap_or_default();

        // Worker threads come from channel bots and from goal attempts, each linked by its run.
        // The job-log read uses the same scope, so it sees exactly the jobs this view shows.
        let (task_workers, threads_to_read) =
            self.session_job_threads(thread_id, &channel, goal.as_ref());
        let last_events: BTreeMap<String, String> = self
            .store
            .thread_last_events(&threads_to_read)?
            .into_iter()
            .collect();
        let tokens = self.store.threads_cumulative_tokens(&threads_to_read)?;
        let mut events_by_thread: BTreeMap<String, Vec<ThreadEvent>> = BTreeMap::new();
        for id in &threads_to_read {
            let events = self.store.thread_event_tail(id, EVENT_TAIL)?;
            events_by_thread.insert(id.clone(), events);
        }
        let tokens_of = |worker: Option<&str>| {
            worker
                .and_then(|w| tokens.get(w))
                .and_then(|tokens| tokens.tokens_total)
        };

        // 1. Workers: attention, then running, waiting, settled. Channel bots keep their live
        //    summary; goal attempts add formal workers and fill a missing attempt link.
        let mut workers: Vec<SessionWorker> = Vec::new();
        for bot in &channel.bots {
            let worker = bot.worker_thread_id.clone();
            let mode = worker
                .as_deref()
                .and_then(|w| self.store.thread(w).ok())
                .and_then(|t| mode_of(&t));
            // P0 read-only projection: launch snapshot policy only when it still matches the
            // current profile; effective turns formula from observe; closed stop code only from
            // recorded causes/labels. Unknowns stay absent.
            let launch = launch_read(self, worker.as_deref(), bot.active_task_id.as_deref());
            let stall_cause = worker_stall_cause(self, bot.active_task_id.as_deref());
            let policy = worker_policy(profile.as_ref(), launch.as_ref());
            let turns_used = worker_turns_used(launch.as_ref());
            let stop_code = worker_stop_code(
                &bot.status_label,
                None,
                stall_cause,
                launch.as_ref().is_some_and(|launch| launch.turn_budget_hit),
            );
            workers.push(SessionWorker {
                worker_thread_id: worker.clone(),
                task_id: bot.active_task_id.clone(),
                bot_id: bot.bot_id.clone(),
                bot_name: bot.bot_name.clone(),
                role: Some(bot.role),
                group: channel_group(bot.state).to_owned(),
                status_label: bot.status_label.clone(),
                last_activity_at: worker.as_deref().and_then(|w| last_events.get(w).cloned()),
                queue_depth: bot.queue_depth,
                context_percent: bot.context_percent,
                cumulative_tokens: tokens_of(worker.as_deref()),
                mode,
                source: "channel".into(),
                attempt_id: bot
                    .attempt_id
                    .clone()
                    .or_else(|| bot.active_task_id.clone()),
                attempt_number: bot.attempt_number,
                elapsed_secs: None,
                plan: Vec::new(),
                plan_revision: None,
                plan_updated_at: None,
                last_known_at: None,
                approval_id: None,
                question_id: None,
                failure_event_id: None,
                verified_result: None,
                candidate_revision: None,
                context: None,
                checkpoint: bot
                    .active_task_id
                    .as_deref()
                    .and_then(|task| checkpoints.get(task).cloned()),
                plan_recovery: None,
                progress: None,
                stats: None,
                context_restore: None,
                policy,
                turns_used,
                stop_code,
                started_at: bot.started_at.clone(),
                ended_at: bot.ended_at.clone(),
                workspace: bot.workspace.clone(),
            });
        }
        if let Some(goal) = &goal {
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
                let worker = task_workers.get(&attempt.task_id).cloned();
                if let Some(existing) = workers
                    .iter_mut()
                    .find(|w| w.bot_id.eq_ignore_ascii_case(&attempt.bot_id))
                {
                    if existing.task_id.is_none() {
                        existing.task_id = Some(attempt.task_id.clone());
                    }
                    if existing.worker_thread_id.is_none() {
                        existing.worker_thread_id.clone_from(&worker);
                    }
                    if existing.role.is_none() {
                        existing.role = bot_role(&roster, &attempt.bot_id);
                    }
                    if existing.checkpoint.is_none() {
                        existing.checkpoint = checkpoints.get(&attempt.task_id).cloned();
                    }
                    if existing.task_id.as_deref() == Some(attempt.task_id.as_str()) {
                        // A goal attempt may carry the human-stop evidence while the channel label
                        // is only the generic Stopped; upgrade only from a real recorded fact.
                        let attempt_stop = worker_stop_code(
                            &existing.status_label,
                            Some(attempt),
                            worker_stall_cause(self, Some(&attempt.task_id)),
                            false,
                        );
                        if attempt_stop.is_some() {
                            existing.stop_code = attempt_stop;
                        }
                    }
                    continue;
                }
                // A held task keeps its worker in attention and says so; a crash-loop hold (the
                // attempt was interrupted and the task now needs a person) names the paused
                // automatic resume, while other held tasks read a plain Needs person.
                let held = self
                    .store
                    .crew_task(&attempt.task_id)
                    .ok()
                    .flatten()
                    .is_some_and(|task| task.state == "needs_person");
                let (group, label) = if held {
                    (
                        "attention",
                        if attempt.state == "interrupted" {
                            "Needs person · automatic resume paused"
                        } else {
                            "Needs person"
                        },
                    )
                } else {
                    attempt_group(&attempt.state)
                };
                let mode = worker
                    .as_deref()
                    .and_then(|w| self.store.thread(w).ok())
                    .and_then(|t| mode_of(&t));
                let stop_code = worker_stop_code(
                    label,
                    Some(attempt),
                    worker_stall_cause(self, Some(&attempt.task_id)),
                    false,
                );
                workers.push(SessionWorker {
                    worker_thread_id: worker.clone(),
                    task_id: Some(attempt.task_id.clone()),
                    bot_id: attempt.bot_id.clone(),
                    bot_name: attempt.bot_name.clone(),
                    role: bot_role(&roster, &attempt.bot_id),
                    group: group.to_owned(),
                    status_label: label.to_owned(),
                    last_activity_at: worker.as_deref().and_then(|w| last_events.get(w).cloned()),
                    queue_depth: 0,
                    context_percent: None,
                    cumulative_tokens: tokens_of(worker.as_deref()),
                    mode,
                    source: "goal".into(),
                    attempt_id: Some(attempt.task_id.clone()),
                    attempt_number: attempt.attempt_number,
                    elapsed_secs: None,
                    plan: Vec::new(),
                    plan_revision: None,
                    plan_updated_at: None,
                    last_known_at: None,
                    approval_id: None,
                    question_id: None,
                    failure_event_id: None,
                    verified_result: None,
                    candidate_revision: None,
                    context: None,
                    checkpoint: checkpoints.get(&attempt.task_id).cloned(),
                    plan_recovery: None,
                    progress: None,
                    stats: None,
                    context_restore: None,
                    policy: None,
                    turns_used: None,
                    stop_code,
                    started_at: attempt.started_at.clone(),
                    ended_at: attempt.ended_at.clone(),
                    workspace: None,
                });
            }
        }
        // Motion/session extras: the worker's own plan, pending approval/question, failure marker,
        // verified result and attempt metadata. Read-only; never inferred from text.
        annotate_workers(
            self,
            &mut workers,
            goal.as_ref(),
            &task_workers,
            &events_by_thread,
            &thread.project_id,
            &thread.cwd,
        );
        workers.sort_by(|a, b| {
            group_rank(&a.group)
                .cmp(&group_rank(&b.group))
                .then_with(|| b.last_activity_at.cmp(&a.last_activity_at))
                .then_with(|| a.bot_name.cmp(&b.bot_name))
                .then_with(|| a.task_id.cmp(&b.task_id))
        });

        let mut shared_tasks = session_shared_tasks(
            self,
            goal.as_ref(),
            profile.as_ref(),
            &task_workers,
            &checkpoints,
        );
        progress::apply(self, &mut workers, &mut shared_tasks, &task_workers);
        let stats = stats::apply(self, thread_id, &events_by_thread, &mut workers);

        // 3. Background jobs: folded from the selected thread and its known worker threads.
        let jobs = session_jobs(thread_id, &events_by_thread);
        // 3b. Honest delegated-work status: derived from the workers, task rows, jobs and queued
        //     direct messages above; independent of the conversation's own run state.
        let delegated_work = delegated::derive(
            self,
            &thread,
            &project,
            goal.as_ref(),
            delegated::WorkerCounts::from_workers(&workers),
            &shared_tasks,
            &jobs,
        );

        let notices = collect_notices(NoticeInputs {
            core: self,
            thread_id,
            goal: goal.as_ref(),
            profile: profile.as_ref(),
            bots: &channel.bots,
            shared_tasks: &shared_tasks,
            task_workers: &task_workers,
            events_by_thread: &events_by_thread,
            checkpoints: &checkpoints,
        });
        let monitoring = monitoring_records(
            events_by_thread
                .get(thread_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
        );
        let selected_events = events_by_thread
            .get(thread_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let wake_suppressed = wake_suppressed_records(selected_events);
        let max_event_seq: u64 = events_by_thread
            .values()
            .filter_map(|events| events.last().map(|event| event.seq.max(0) as u64))
            .max()
            .unwrap_or(0);
        let channel_seq = self.crew.channels.channel_seq(thread_id);

        let mut view = ThreadSessionView {
            thread_id: thread_id.to_owned(),
            project_id: thread.project_id.clone(),
            generated_at: String::new(),
            revision: None,
            goal_acceptance: goal_acceptance(goal.as_ref()),
            delegated_work: Some(delegated_work),
            context: latest_context(selected_events),
            questions: question_outline(self, thread_id, &threads_to_read, &task_workers),
            deliverables: deliverable_rows(self, &thread, goal.as_ref()),
            environment: environment(&project, &thread, goal.as_ref(), engine_status.as_ref()),
            workers,
            shared_tasks,
            background_jobs: jobs.rows,
            notices,
            monitoring: (!monitoring.is_empty()).then_some(monitoring),
            wake_suppressed: (!wake_suppressed.is_empty()).then_some(wake_suppressed),
            skill_inventory: skills::latest_skill_inventory(selected_events),
            stats,
            policy: profile.as_ref().map(project_policy),
        };
        let fingerprint = session_view_fingerprint(
            &view,
            max_event_seq,
            channel_seq,
            goal.as_ref().map(|g| g.updated_at.as_str()),
        );
        let seed = max_event_seq.max(channel_seq).max(1);
        let revision = {
            let mut map = self
                .crew
                .session_view_revisions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match map.get_mut(thread_id) {
                Some((prev_fp, prev_rev)) if *prev_fp == fingerprint => *prev_rev,
                Some((prev_fp, prev_rev)) => {
                    *prev_fp = fingerprint;
                    *prev_rev = (*prev_rev).saturating_add(1).max(seed);
                    *prev_rev
                }
                None => {
                    map.insert(thread_id.to_owned(), (fingerprint, seed));
                    seed
                }
            }
        };
        view.generated_at = now();
        view.revision = Some(revision);
        Ok(view)
    }
}

/// Deterministic fingerprint of a `ThreadSessionView` excluding wall-clock fields (`generated_at`,
/// `delegated_work.at`, `worker.elapsed_secs`) so identical state re-reads keep the same revision
/// while any real state change advances it monotonically.
fn session_view_fingerprint(
    view: &ThreadSessionView,
    max_event_seq: u64,
    channel_seq: u64,
    goal_updated_at: Option<&str>,
) -> u64 {
    use std::hash::{Hash, Hasher};

    let mut canonical = view.clone();
    canonical.generated_at.clear();
    canonical.revision = None;
    if let Some(delegated) = canonical.delegated_work.as_mut() {
        delegated.at.clear();
    }
    for worker in &mut canonical.workers {
        worker.elapsed_secs = None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if let Ok(bytes) = serde_json::to_vec(&canonical) {
        bytes.hash(&mut hasher);
    }
    max_event_seq.hash(&mut hasher);
    channel_seq.hash(&mut hasher);
    goal_updated_at.hash(&mut hasher);
    hasher.finish()
}
