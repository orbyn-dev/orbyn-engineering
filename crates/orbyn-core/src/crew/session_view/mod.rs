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
    BotSessionState, CrewBotConfig, CrewGoalAttempt, EngineTier, LeaseMode, LeaseState,
    ProjectCrewProfileState, QuestionState, RunState, SessionAttempt, SessionEnvironment,
    SessionJob, SessionNotice, SessionTask, SessionWorker, ThreadEvent, ThreadSessionView,
};

use crate::app::Core;
use crate::crew::profile::ProjectCrewStore;
use crate::error::{CoreError, Result};
use crate::util::{now, parse_time, unix_now};

mod jobs;
mod monitor;
mod motion;
mod notices;
mod redistribute;
mod tasks;
mod workers;
mod writes;

use jobs::{JobTrack, fold_jobs};
#[allow(unused_imports)]
pub(crate) use monitor::{
    PlanHealth, ProgressScan, QuietPolicy, classify_worker_plan, notice_of_progress, scan_progress,
};
use motion::{attempt_number, elapsed_secs, verified_candidates, worker_motion};
use notices::f3_f4_f5_notices;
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
    /// One thread-scoped session view for `thread_id`. A read: no write, no run, no engine probe.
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
                });
            }
        }
        // Motion/session extras: the worker's own plan, pending approval/question, failure marker,
        // verified result and attempt metadata. Read-only; never inferred from text.
        let verified = goal.as_ref().map(verified_candidates).unwrap_or_default();
        let now_secs_worker = unix_now();
        for worker in &mut workers {
            let thread_events = worker
                .worker_thread_id
                .as_deref()
                .and_then(|worker| events_by_thread.get(worker))
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if let Some(worker_id) = worker.worker_thread_id.as_deref() {
                let motion = worker_motion(worker_id, thread_events);
                worker.plan = motion.plan;
                worker.plan_revision = motion.plan_revision;
                worker.plan_updated_at = motion.plan_updated_at;
                worker.failure_event_id = motion.failure_event_id;
                worker.last_known_at = worker.last_activity_at.clone();
                worker.approval_id = self
                    .store
                    .pending_for_thread(worker_id)
                    .ok()
                    .and_then(|rows| rows.into_iter().next().map(|row| row.id));
                worker.question_id = self
                    .store
                    .list_questions(Some(worker_id), Some(QuestionState::Pending))
                    .ok()
                    .and_then(|rows| rows.into_iter().next().map(|row| row.id));
            }
            if let Some(goal) = &goal {
                let attempt = goal.attempts.iter().find(|attempt| {
                    worker.task_id.as_deref() == Some(attempt.task_id.as_str())
                        || task_workers
                            .get(&attempt.task_id)
                            .is_some_and(|w| worker.worker_thread_id.as_deref() == Some(w.as_str()))
                });
                if let Some(attempt) = attempt {
                    worker.attempt_id = Some(attempt.task_id.clone());
                    worker
                        .task_id
                        .get_or_insert_with(|| attempt.task_id.clone());
                    worker.attempt_number = attempt_number(goal, &attempt.task_id);
                    worker.elapsed_secs = elapsed_secs(attempt, now_secs_worker);
                    match verified.get(&attempt.task_id) {
                        Some(candidate) => {
                            worker.verified_result = Some(true);
                            worker.candidate_revision = Some(candidate.clone());
                        }
                        None => worker.verified_result = Some(false),
                    }
                }
            }
            if worker.attempt_id.is_none() {
                worker.attempt_id = worker.task_id.clone();
            }
        }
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
                        })
                        .collect();
                    let owner = goal
                        .attempts
                        .iter()
                        .rev()
                        .find(|a| a.step_id == step.id && a.superseded_at.is_none());
                    // Brief, scope and revision facts come from the latest attempt's own task.
                    let latest_attempt = goal.attempts.iter().rev().find(|a| a.step_id == step.id);
                    let brief = latest_attempt
                        .and_then(|a| self.store.crew_brief(&a.task_id).ok().flatten());
                    let brief_outcome = brief.as_ref().map(|b| b.outcome.clone());
                    let mut write_scope: Vec<String> = brief
                        .as_ref()
                        .map(|b| {
                            b.files
                                .iter()
                                .filter(|f| f.mode == orbyn_contracts::LeaseMode::Write)
                                .map(|f| f.path.as_str().to_owned())
                                .collect()
                        })
                        .unwrap_or_default();
                    if write_scope.is_empty()
                        && let Some(attempt) = latest_attempt
                    {
                        write_scope = self
                            .store
                            .crew_leases(&attempt.task_id)
                            .ok()
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|lease| {
                                lease.mode == orbyn_contracts::LeaseMode::Write
                                    && matches!(
                                        lease.state,
                                        orbyn_contracts::LeaseState::Granted
                                            | orbyn_contracts::LeaseState::Transferred
                                    )
                            })
                            .flat_map(|lease| {
                                lease.paths.into_iter().map(|path| path.as_str().to_owned())
                            })
                            .collect();
                    }
                    let candidate_revision = goal
                        .attempts
                        .iter()
                        .rev()
                        .find(|a| {
                            a.step_id == step.id
                                && a.superseded_at.is_none()
                                && a.state == "succeeded"
                                && a.writer_head.is_some()
                        })
                        .and_then(|a| a.writer_head.clone());
                    let planned_role = match step.kind.as_str() {
                        "work" => Some("Builder"),
                        "check" => Some("Tester"),
                        "review" => Some("Reviewer"),
                        _ => None,
                    };
                    let acceptance_checks = if step.kind == "check" {
                        profile_checks.clone()
                    } else {
                        Vec::new()
                    };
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
                        brief: brief_outcome,
                        write_scope,
                        planned_role: planned_role.map(str::to_owned),
                        planned_owner: None,
                        task_revision: Some(goal.updated_at.clone()),
                        candidate_revision,
                        acceptance_checks,
                        attempts,
                    }
                })
                .collect(),
        };

        // 3. Background jobs: folded from the selected thread and its known worker threads.
        let mut jobs: BTreeMap<(String, String), (JobTrack, Option<String>)> = BTreeMap::new();
        for (id, events) in &events_by_thread {
            fold_jobs(id, id != thread_id, events, &mut jobs);
        }
        let mut with_ids: Vec<SessionJob> = Vec::new();
        for ((_source, task_id), (track, worker)) in jobs {
            let elapsed_secs = track.elapsed_secs.or_else(|| {
                let start = parse_time(&track.started_at)?;
                let end = track
                    .ended_at
                    .as_deref()
                    .and_then(parse_time)
                    .unwrap_or_else(unix_now);
                Some(end.saturating_sub(start).max(0) as u64)
            });
            with_ids.push(SessionJob {
                task_id,
                kind: track.kind,
                title: track.title,
                state: track.state,
                started_at: track.started_at,
                ended_at: track.ended_at,
                elapsed_secs,
                stoppable: track.stoppable,
                worker_thread_id: worker,
                exit_code: track.exit_code,
                failure_reason: track.failure_reason,
                output_available: Some(track.output_seen || track.output_tail.is_some()),
                output_tail: track.output_tail,
            });
            if with_ids.len() >= JOB_ROWS_MAX {
                break;
            }
        }
        with_ids.sort_by(|a, b| {
            let rank = |state: &str| if state == "running" { 0 } else { 1 };
            rank(&a.state)
                .cmp(&rank(&b.state))
                .then_with(|| b.ended_at.cmp(&a.ended_at))
                .then_with(|| b.started_at.cmp(&a.started_at))
                .then_with(|| a.task_id.cmp(&b.task_id))
        });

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
                    });
                }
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
            goal_acceptance: goal
                .as_ref()
                .map(|g| g.plan.acceptance.clone())
                .filter(|acceptance| !acceptance.trim().is_empty()),
            environment: SessionEnvironment {
                project_name: project.name,
                trusted: project.trusted,
                branch: thread.worktree.as_ref().map(|w| w.branch.clone()),
                worktree: thread.worktree.as_ref().map(|w| w.path.clone()),
                baseline_head: goal
                    .as_ref()
                    .map(|g| g.baseline_head.clone())
                    .filter(|head| !head.trim().is_empty()),
                goal_state: goal.as_ref().map(|g| g.state.clone()),
                execution_host: Some("local_service".into()),
                execution_host_os: Some(std::env::consts::OS.to_owned()),
                runtime_engine: engine_status
                    .as_ref()
                    .map(|status| status.id.clone())
                    .or_else(|| Some(thread.engine.clone())),
                runtime_name: engine_status.as_ref().map(|status| status.name.clone()),
                runtime_version: engine_status
                    .as_ref()
                    .and_then(|status| status.version.clone()),
                runtime_tier: engine_status.as_ref().map(|status| {
                    serde_json::to_value(status.tier)
                        .ok()
                        .and_then(|value| value.as_str().map(str::to_owned))
                        .unwrap_or_default()
                }),
                runtime_installed: engine_status.as_ref().map(|status| status.installed),
                profile_kind: engine_status.as_ref().and_then(|status| match status.tier {
                    EngineTier::Native => Some("native".into()),
                    EngineTier::Acp => Some("acp".into()),
                    _ => None,
                }),
            },
            workers,
            shared_tasks,
            background_jobs: with_ids,
            notices,
        })
    }
}
