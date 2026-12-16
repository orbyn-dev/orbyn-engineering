//! Thread-scoped session view read model: Environment, Workers, Shared tasks, Background jobs
//! and monitoring notices for one parent conversation, derived only from stored state.
//!
//! Three planning levels stay independent: the Chief's saved plan is a `SessionPlan`, the shared
//! board is the goal's durable steps, and each worker's local to-dos are its own run plan. This
//! view reads the shared board and workers; it never sums the three levels. Background jobs are
//! folded from `background.task.*` events on the selected thread and its known worker threads;
//! a job is attached to a worker only by the thread that reported it, never by matching text.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    CrewBotConfig, CrewGoalAttempt, RunState, SessionAttempt, SessionCheckpoint, SessionNotice,
    SessionTask, SessionWorker, ThreadEvent, ThreadSessionView,
};

use crate::app::Core;
use crate::crew::channel_runner::checkpoint::session_checkpoint;
use crate::crew::profile::ProjectCrewStore;
use crate::error::{CoreError, Result};
use crate::util::{now, parse_time, unix_now};

mod context;
mod fields;
mod jobs;
mod monitor;
mod motion;
mod notices;
mod questions;
mod redistribute;
mod tasks;
mod workers;
mod writes;

use crate::crew::deliverables::deliverable_rows;
use context::latest_context;
use fields::{annotate_workers, environment, goal_acceptance, task_facts};
use jobs::session_jobs;
#[allow(unused_imports)]
pub(crate) use monitor::{
    PlanHealth, ProgressScan, QuietPolicy, classify_worker_plan, notice_of_progress, scan_progress,
};
use notices::f3_f4_f5_notices;
use questions::question_outline;
#[allow(unused_imports)]
pub(crate) use redistribute::{Redistribution, eligible_work, role_label};
use tasks::step_passed;
pub(crate) use tasks::task_verification;
use workers::{attempt_group, bot_role, channel_group, group_rank, mode_of};
#[allow(unused_imports)]
pub(crate) use writes::{WriteConflict, WriteScope, overlapping_writes};

/// How many events of each thread the read folds. A longer history keeps its newest page.
const EVENT_TAIL: u32 = 5_000;
/// How many background job rows the view returns.
const JOB_ROWS_MAX: usize = 200;
/// How many monitoring notices the view returns.
const NOTICE_ROWS_MAX: usize = 100;
/// A job title is a command or tool name, shortened and redacted.
const JOB_TITLE_CHARS: usize = 200;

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
        let mut task_workers: BTreeMap<String, String> = BTreeMap::new();
        if let Some(goal) = &goal {
            for attempt in &goal.attempts {
                if let Ok(Some(run)) = self.store.crew_run(&attempt.task_id)
                    && let Some(worker) = run.worker_thread_id
                {
                    task_workers.insert(attempt.task_id.clone(), worker);
                }
            }
        }
        let mut threads_to_read: Vec<String> = vec![thread_id.to_owned()];
        for bot in &channel.bots {
            if let Some(worker) = bot.worker_thread_id.as_deref()
                && !threads_to_read.iter().any(|t| t == worker)
            {
                threads_to_read.push(worker.to_owned());
            }
        }
        for worker in task_workers.values() {
            if !threads_to_read.iter().any(|t| t == worker) {
                threads_to_read.push(worker.clone());
            }
        }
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
                attempt_id: bot.active_task_id.clone(),
                attempt_number: None,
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
                    continue;
                }
                let (group, label) = attempt_group(&attempt.state);
                let mode = worker
                    .as_deref()
                    .and_then(|w| self.store.thread(w).ok())
                    .and_then(|t| mode_of(&t));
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
                    attempt_number: None,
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
        );
        workers.sort_by(|a, b| {
            group_rank(&a.group)
                .cmp(&group_rank(&b.group))
                .then_with(|| b.last_activity_at.cmp(&a.last_activity_at))
                .then_with(|| a.bot_name.cmp(&b.bot_name))
                .then_with(|| a.task_id.cmp(&b.task_id))
        });

        // 2. Shared tasks: the goal's durable steps. Chief plan and bot-local to-dos are separate.
        let profile_checks: Vec<String> = profile
            .as_ref()
            .map(|profile| profile.checks.clone())
            .unwrap_or_default();
        let shared_tasks: Vec<SessionTask> = match &goal {
            None => Vec::new(),
            Some(goal) => goal
                .plan
                .steps
                .iter()
                .map(|step| {
                    let passed = step_passed(&goal.attempts, &step.id);
                    let live = goal.attempts.iter().any(|a| {
                        a.step_id == step.id
                            && a.superseded_at.is_none()
                            && matches!(a.state.as_str(), "queued" | "running")
                    });
                    let blocked_by: Vec<String> = step
                        .depends_on
                        .iter()
                        .filter(|dep| !step_passed(&goal.attempts, dep))
                        .cloned()
                        .collect();
                    let state = if passed {
                        "completed"
                    } else if live {
                        "in_progress"
                    } else if !blocked_by.is_empty() {
                        "blocked"
                    } else {
                        "pending"
                    };
                    let attempts: Vec<SessionAttempt> = goal
                        .attempts
                        .iter()
                        .filter(|a| a.step_id == step.id)
                        .map(|a| SessionAttempt {
                            task_id: a.task_id.clone(),
                            bot_id: a.bot_id.clone(),
                            bot_name: a.bot_name.clone(),
                            state: a.state.clone(),
                            worker_thread_id: task_workers.get(&a.task_id).cloned(),
                            started_at: a.started_at.clone(),
                            ended_at: a.ended_at.clone(),
                            evidence: a.evidence.clone(),
                            superseded: a.superseded_at.is_some(),
                            writer_head: a.writer_head.clone(),
                            checkpoint: checkpoints.get(&a.task_id).cloned(),
                        })
                        .collect();
                    let owner = goal
                        .attempts
                        .iter()
                        .rev()
                        .find(|a| a.step_id == step.id && a.superseded_at.is_none());
                    // Brief, scope and revision facts come from the latest attempt's own task.
                    let facts = task_facts(self, goal, step, &profile_checks);
                    SessionTask {
                        id: step.id.clone(),
                        title: step.title.clone(),
                        kind: step.kind.clone(),
                        state: state.to_owned(),
                        depends_on: step.depends_on.clone(),
                        blocked_by,
                        owner_bot_id: owner.map(|a| a.bot_id.clone()),
                        owner_bot_name: owner.map(|a| a.bot_name.clone()),
                        verification: task_verification(&goal.plan, &goal.attempts, &step.id)
                            .to_owned(),
                        brief: facts.brief,
                        write_scope: facts.write_scope,
                        planned_role: facts.planned_role.map(str::to_owned),
                        planned_owner: None,
                        task_revision: Some(goal.updated_at.clone()),
                        candidate_revision: facts.candidate_revision,
                        acceptance_checks: facts.acceptance_checks,
                        attempts,
                    }
                })
                .collect(),
        };

        // 3. Background jobs: folded from the selected thread and its known worker threads.
        let with_ids = session_jobs(thread_id, &events_by_thread);

        // 4. Monitoring notices: verification states, repeated calls, quiet and possible stall.
        let now_secs = unix_now();
        let policy = QuietPolicy {
            quiet_secs: self.config.crew_quiet_secs.max(1),
            stall_secs: self
                .config
                .crew_stall_secs
                .max(self.config.crew_quiet_secs.max(1)),
        };
        let mut notices: Vec<SessionNotice> = Vec::new();
        for task in &shared_tasks {
            if task.state != "completed" {
                continue;
            }
            let (code, reason) = match task.verification.as_str() {
                "pending" => (
                    "verification_pending",
                    "Checklist complete · Verification pending.",
                ),
                "unknown" => ("verification_unknown", "Completed · Verification unknown."),
                _ => continue,
            };
            let last = task
                .attempts
                .iter()
                .rev()
                .find(|a| a.state == "succeeded" && !a.superseded);
            notices.push(SessionNotice {
                code: code.into(),
                tone: "warning".into(),
                reason: reason.into(),
                task_id: Some(task.id.clone()),
                attempt_id: last.map(|a| a.task_id.clone()),
                bot_id: last.map(|a| a.bot_id.clone()),
                worker_thread_id: last.and_then(|a| a.worker_thread_id.clone()),
                checkpoint: None,
            });
        }
        if let Some(goal) = &goal {
            for attempt in &goal.attempts {
                if attempt.state != "running" || attempt.superseded_at.is_some() {
                    continue;
                }
                if attempt.wait_reason.is_some() {
                    continue;
                }
                let task_state = self
                    .store
                    .crew_task(&attempt.task_id)?
                    .map(|task| task.state);
                if task_state
                    .as_deref()
                    .is_some_and(|state| matches!(state, "verifying" | "needs_person"))
                {
                    continue;
                }
                let worker = task_workers.get(&attempt.task_id).cloned();
                if let Some(worker) = worker.as_deref()
                    && let Ok(thread) = self.store.thread(worker)
                    && thread
                        .active_run
                        .as_ref()
                        .is_some_and(|run| run.state == RunState::AwaitingApproval)
                {
                    continue;
                }
                let events = worker
                    .as_deref()
                    .and_then(|w| events_by_thread.get(w))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let scan = scan_progress(events);
                if scan.running_jobs > 0 {
                    continue;
                }
                let last_progress = scan
                    .last_progress
                    .into_iter()
                    .chain(attempt.started_at.as_deref().and_then(parse_time))
                    .max();
                let Some(last_progress) = last_progress else {
                    continue;
                };
                if let Some((code, reason)) =
                    notice_of_progress(&scan, last_progress, now_secs, policy)
                {
                    notices.push(SessionNotice {
                        code: code.into(),
                        tone: "warning".into(),
                        reason,
                        task_id: Some(attempt.step_id.clone()),
                        attempt_id: Some(attempt.task_id.clone()),
                        bot_id: Some(attempt.bot_id.clone()),
                        worker_thread_id: worker,
                        checkpoint: None,
                    });
                }
            }
        }
        // Chief checkpoint asks: one honest notice per running attempt's latest request. Pending
        // stays pending (“No answer yet”); only a real worker report/progress acknowledges it.
        if let Some(goal) = &goal {
            for attempt in &goal.attempts {
                if attempt.state != "running" || attempt.superseded_at.is_some() {
                    continue;
                }
                let Some(checkpoint) = checkpoints.get(&attempt.task_id).cloned() else {
                    continue;
                };
                let pending = checkpoint.acknowledged_at.is_none();
                let worker = task_workers.get(&attempt.task_id).cloned().or_else(|| {
                    workers
                        .iter()
                        .find(|worker| worker.task_id.as_deref() == Some(attempt.task_id.as_str()))
                        .and_then(|worker| worker.worker_thread_id.clone())
                });
                notices.push(SessionNotice {
                    code: if pending {
                        "checkpoint_requested"
                    } else {
                        "checkpoint_acknowledged"
                    }
                    .into(),
                    tone: if pending { "warning" } else { "neutral" }.into(),
                    reason: if pending {
                        "Checkpoint requested; no answer yet. Work continues and was not cancelled."
                    } else {
                        "Checkpoint acknowledged. Work continues."
                    }
                    .into(),
                    task_id: Some(attempt.step_id.clone()),
                    attempt_id: Some(attempt.task_id.clone()),
                    bot_id: Some(attempt.bot_id.clone()),
                    worker_thread_id: worker,
                    checkpoint: Some(checkpoint),
                });
            }
        }
        notices.extend(f3_f4_f5_notices(
            self,
            goal.as_ref(),
            profile.as_ref(),
            &channel.bots,
            &task_workers,
            &events_by_thread,
        ));
        // Coalesce repeats by code, task, attempt and reason.
        let mut seen_notices: BTreeSet<(String, Option<String>, Option<String>, String)> =
            BTreeSet::new();
        notices.retain(|notice| {
            seen_notices.insert((
                notice.code.clone(),
                notice.task_id.clone(),
                notice.attempt_id.clone(),
                notice.reason.clone(),
            ))
        });
        notices.truncate(NOTICE_ROWS_MAX);

        Ok(ThreadSessionView {
            thread_id: thread_id.to_owned(),
            project_id: thread.project_id.clone(),
            generated_at: now(),
            goal_acceptance: goal_acceptance(goal.as_ref()),
            context: latest_context(
                events_by_thread
                    .get(thread_id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
            ),
            questions: question_outline(self, thread_id, &threads_to_read, &task_workers),
            deliverables: deliverable_rows(self, &thread, goal.as_ref()),
            environment: environment(&project, &thread, goal.as_ref(), engine_status.as_ref()),
            workers,
            shared_tasks,
            background_jobs: with_ids,
            notices,
        })
    }
}
