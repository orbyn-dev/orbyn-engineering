//! F3 write-overlap, F4 redistribution and F5 lost-plan notices for the session view.
//!
//! Pure detection over live goal attempts, channel bot summaries, brief/lease write scopes,
//! observed changed files and worker event tails. The read model never moves work, stops a
//! worker or edits a plan; it reports what a person or the Chief should decide.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    BotSessionState, CrewGoal, CrewGoalAttempt, DelegatedBotSummary, DelegationOrigin, LeaseMode,
    LeaseState, ProjectCrewProfile, ProjectCrewProfileState, RunState, SessionCheckpoint,
    SessionNotice, SessionTask, ThreadEvent,
};

use super::monitor::{
    PlanHealth, QuietPolicy, classify_worker_plan, notice_of_progress, scan_progress,
};
use super::redistribute::{eligible_work, role_label};
use super::writes::{WriteScope, observed_changes, overlapping_writes};
use crate::app::Core;
use crate::crew::plan_restore::plan_recovery;
use crate::util::{parse_time, unix_now};

/// How many monitoring notices one read returns.
pub(super) const NOTICE_ROWS_MAX: usize = 100;

/// Build the F3/F4/F5 notices for one session view read.
pub(super) fn f3_f4_f5_notices(
    core: &Core,
    goal: Option<&CrewGoal>,
    profile: Option<&ProjectCrewProfile>,
    bots: &[DelegatedBotSummary],
    task_workers: &BTreeMap<String, String>,
    events_by_thread: &BTreeMap<String, Vec<ThreadEvent>>,
) -> Vec<SessionNotice> {
    let mut notices: Vec<SessionNotice> = Vec::new();
    // 4b. F3: competing writes across live attempts. Reviewers and shared reads declare no
    //     write scope and change nothing, so they never raise this notice.
    let live_attempts: Vec<&CrewGoalAttempt> = goal
        .map(|goal| {
            goal.attempts
                .iter()
                .filter(|a| {
                    a.superseded_at.is_none() && matches!(a.state.as_str(), "queued" | "running")
                })
                .collect()
        })
        .unwrap_or_default();
    let mut scopes: Vec<WriteScope<'_>> = Vec::new();
    for attempt in &live_attempts {
        let mut declared: Vec<String> = core
            .store
            .crew_brief(&attempt.task_id)
            .ok()
            .flatten()
            .map(|brief| {
                brief
                    .files
                    .into_iter()
                    .filter(|file| file.mode == LeaseMode::Write)
                    .map(|file| file.path.as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        if declared.is_empty() {
            declared = core
                .store
                .crew_leases(&attempt.task_id)
                .ok()
                .unwrap_or_default()
                .into_iter()
                .filter(|lease| {
                    lease.mode == LeaseMode::Write
                        && matches!(lease.state, LeaseState::Granted | LeaseState::Transferred)
                })
                .flat_map(|lease| lease.paths.into_iter().map(|path| path.as_str().to_owned()))
                .collect();
        }
        let worker = task_workers.get(&attempt.task_id).map(String::as_str);
        let observed = observed_changes(core, worker);
        scopes.push(WriteScope {
            owner: &attempt.bot_name,
            step_id: Some(&attempt.step_id),
            task_id: &attempt.task_id,
            bot_id: &attempt.bot_id,
            worker_thread_id: worker,
            declared,
            observed,
        });
    }
    for bot in bots {
        if !matches!(
            bot.state,
            BotSessionState::Executing | BotSessionState::Acquiring | BotSessionState::Compacting
        ) || bot.owned_paths.is_empty()
        {
            continue;
        }
        let worker = bot.worker_thread_id.as_deref();
        let task_id = bot.active_task_id.as_deref().unwrap_or(bot.bot_id.as_str());
        scopes.push(WriteScope {
            owner: &bot.bot_name,
            step_id: None,
            task_id,
            bot_id: &bot.bot_id,
            worker_thread_id: worker,
            declared: bot.owned_paths.clone(),
            observed: observed_changes(core, worker),
        });
    }
    for conflict in overlapping_writes(&scopes) {
        let first = &scopes[conflict.first];
        let second = &scopes[conflict.second];
        let reason = format!(
            "{} and {} both write {}; hold the new write, keep one owner, or split the paths.",
            first.owner, second.owner, conflict.path
        );
        notices.push(SessionNotice {
            code: "write_overlap".into(),
            tone: "warning".into(),
            reason: reason.chars().take(300).collect(),
            task_id: second
                .step_id
                .map(str::to_owned)
                .or_else(|| Some(second.task_id.to_owned())),
            attempt_id: Some(second.task_id.to_owned()),
            bot_id: Some(second.bot_id.to_owned()),
            worker_thread_id: second.worker_thread_id.map(str::to_owned),
            checkpoint: None,
        });
    }

    // 4c. F4: unclaimed dependency-ready work that can move to an idle capable bot while
    //     downstream steps wait. Active work is never listed; moving it needs checkpoint,
    //     reconciled changes and old-claim release before a new claim.
    if let (Some(goal), Some(profile)) = (goal, profile)
        && profile.state == ProjectCrewProfileState::Ready
    {
        let live_bots: BTreeSet<String> = live_attempts
            .iter()
            .map(|attempt| attempt.bot_id.to_ascii_lowercase())
            .collect();
        let channel_busy: BTreeSet<String> = bots
            .iter()
            .filter(|bot| {
                matches!(
                    bot.state,
                    BotSessionState::Executing
                        | BotSessionState::Acquiring
                        | BotSessionState::Compacting
                )
            })
            .map(|bot| bot.bot_id.to_ascii_lowercase())
            .collect();
        for candidate in eligible_work(
            &goal.plan,
            &goal.attempts,
            &goal.state,
            &profile.roster,
            &live_bots,
            &channel_busy,
            profile.max_parallel_bots,
        ) {
            notices.push(SessionNotice {
                    code: "redistributable_work".into(),
                    tone: "neutral".into(),
                    reason: format!(
                        "{} can move to idle {} ({}) within the approved plan; {} waiting step(s) would start sooner.",
                        candidate.title,
                        candidate.bot_name,
                        role_label(candidate.role),
                        candidate.waiting.len()
                    ),
                    task_id: Some(candidate.step_id),
                    attempt_id: None,
                    bot_id: Some(candidate.bot_id),
                    worker_thread_id: None,
                    checkpoint: None,
                });
        }
    }

    // 4d. F5: a worker's own plan confirmed lost after compaction. Unavailable telemetry,
    //     an intentional edit and a just-compacted worker never raise this notice; the
    //     Chief's checklist is never substituted for the worker's own plan.
    if let Some(goal) = goal {
        for attempt in &goal.attempts {
            if attempt.state != "running" || attempt.superseded_at.is_some() {
                continue;
            }
            let worker = task_workers.get(&attempt.task_id).cloned();
            let events = worker
                .as_deref()
                .and_then(|w| events_by_thread.get(w))
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let base = |code: &str, tone: &str, reason: String| SessionNotice {
                code: code.into(),
                tone: tone.into(),
                reason,
                task_id: Some(attempt.step_id.clone()),
                attempt_id: Some(attempt.task_id.clone()),
                bot_id: Some(attempt.bot_id.clone()),
                worker_thread_id: worker.clone(),
                checkpoint: None,
            };
            if let Some(recovery) = plan_recovery(events) {
                match recovery.state.as_str() {
                    "restored" => {
                        let items = recovery.item_count.unwrap_or(0);
                        let progress = match recovery.unfinished {
                            Some(unfinished) => format!("{items} item(s), {unfinished} unfinished"),
                            None => format!("{items} item(s)"),
                        };
                        notices.push(base(
                            "worker_plan_restored",
                            "neutral",
                            format!(
                                "{}'s own pre-compaction plan was restored once at the start of its run ({progress}). Nothing was invented.",
                                attempt.bot_name
                            ),
                        ));
                        continue;
                    }
                    "awaiting" => {
                        notices.push(base(
                            "worker_plan_restore_requested",
                            "neutral",
                            format!(
                                "{}'s own pre-compaction plan restore was requested; it is applied once at the start of the next run. No other worker's plan or the Chief's checklist is used.",
                                attempt.bot_name
                            ),
                        ));
                        continue;
                    }
                    "unavailable" => {
                        notices.push(base(
                            "worker_plan_unavailable",
                            "warning",
                            format!(
                                "{}'s plan cannot be restored: no pre-compaction plan snapshot is recorded. Nothing is invented and the Chief's checklist is not substituted.",
                                attempt.bot_name
                            ),
                        ));
                        continue;
                    }
                    _ => {}
                }
            }
            if let PlanHealth::Lost { unfinished } = classify_worker_plan(events) {
                let count = match unfinished {
                    Some(n) => format!(" ({n} unfinished)"),
                    None => String::new(),
                };
                notices.push(base(
                    "worker_plan_lost",
                    "warning",
                    format!(
                        "{}'s local to-dos{} did not reappear after compaction; ask the worker to call crew_restore_plan once before dependent writes; only its own recorded pre-compaction plan can be restored.",
                        attempt.bot_name, count
                    ),
                ));
            }
        }
    }
    notices
}

/// Inputs for the shared monitoring notice collection used by the session view and the Chief
/// monitoring route. The two reads must never diverge on notice rules.
pub(super) struct NoticeInputs<'a> {
    pub(super) core: &'a Core,
    pub(super) thread_id: &'a str,
    pub(super) goal: Option<&'a CrewGoal>,
    pub(super) profile: Option<&'a ProjectCrewProfile>,
    pub(super) bots: &'a [DelegatedBotSummary],
    pub(super) shared_tasks: &'a [SessionTask],
    pub(super) task_workers: &'a BTreeMap<String, String>,
    pub(super) events_by_thread: &'a BTreeMap<String, Vec<ThreadEvent>>,
    pub(super) checkpoints: &'a BTreeMap<String, SessionCheckpoint>,
}

/// Every currently active monitoring notice for one thread, coalesced by code/task/attempt/reason
/// exactly as the session view renders them. Read-only: no cancellation, retry, claim or run.
pub(super) fn collect_notices(input: NoticeInputs<'_>) -> Vec<SessionNotice> {
    let NoticeInputs {
        core,
        thread_id,
        goal,
        profile,
        bots,
        shared_tasks,
        task_workers,
        events_by_thread,
        checkpoints,
    } = input;
    // 4. Monitoring notices: verification states, repeated calls, quiet and possible stall.
    let now_secs = unix_now();
    let policy = QuietPolicy {
        quiet_secs: core.config.crew_quiet_secs.max(1),
        stall_secs: core
            .config
            .crew_stall_secs
            .max(core.config.crew_quiet_secs.max(1)),
    };
    let mut notices: Vec<SessionNotice> = Vec::new();
    let goal_tasks: BTreeSet<&str> = goal
        .map(|goal| goal.attempts.iter().map(|a| a.task_id.as_str()).collect())
        .unwrap_or_default();
    // E2: non-goal channel workers are active channel entries with a non-human origin; direct
    // @bot/human work and formal Crew lanes have no such entry and keep their existing behavior.
    let active_origins: BTreeMap<String, bool> = core
        .crew
        .channel_runs
        .lock()
        .map(|reg| {
            reg.active_by_child
                .iter()
                .map(|(worker, active)| {
                    (
                        worker.clone(),
                        !matches!(active.origin, DelegationOrigin::Human),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    for task in shared_tasks {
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
    if let Some(goal) = goal {
        for attempt in &goal.attempts {
            if attempt.state != "running" || attempt.superseded_at.is_some() {
                continue;
            }
            if attempt.wait_reason.is_some() {
                continue;
            }
            let task_state = core
                .store
                .crew_task(&attempt.task_id)
                .ok()
                .flatten()
                .map(|task| task.state);
            if task_state
                .as_deref()
                .is_some_and(|state| matches!(state, "verifying" | "needs_person"))
            {
                continue;
            }
            let worker = task_workers.get(&attempt.task_id).cloned();
            if let Some(worker) = worker.as_deref()
                && let Ok(thread) = core.store.thread(worker)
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
            if let Some((code, reason)) = notice_of_progress(&scan, last_progress, now_secs, policy)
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
    // E2: non-goal channel workers get the same read-only repeat/quiet/stall notices as goal
    // attempts. Direct @bot/human work is skipped (origin Human or no active channel entry).
    for bot in bots {
        let Some(task_id) = bot.active_task_id.as_deref() else {
            continue;
        };
        if goal_tasks.contains(task_id)
            || !matches!(
                bot.state,
                BotSessionState::Executing
                    | BotSessionState::Acquiring
                    | BotSessionState::Compacting
            )
            || bot.status_label.contains("Waiting for CI")
        {
            continue;
        }
        let Some(worker) = bot.worker_thread_id.as_deref() else {
            continue;
        };
        if !active_origins.get(worker).copied().unwrap_or(false) {
            continue;
        }
        if core.store.thread(worker).is_ok_and(|thread| {
            thread
                .active_run
                .as_ref()
                .is_some_and(|run| run.state == RunState::AwaitingApproval)
        }) {
            continue;
        }
        let events = events_by_thread
            .get(worker)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let scan = scan_progress(events);
        if scan.running_jobs > 0 {
            continue;
        }
        let Some(last_progress) = scan.last_progress else {
            continue;
        };
        if let Some((code, reason)) = notice_of_progress(&scan, last_progress, now_secs, policy) {
            notices.push(SessionNotice {
                code: code.into(),
                tone: "warning".into(),
                reason,
                task_id: Some(task_id.to_owned()),
                attempt_id: Some(task_id.to_owned()),
                bot_id: Some(bot.bot_id.clone()),
                worker_thread_id: Some(worker.to_owned()),
                checkpoint: None,
            });
        }
    }
    // Chief checkpoint asks: one honest notice per running attempt's latest request. Pending
    // stays pending (“No answer yet”); only a real worker report/progress acknowledges it.
    if let Some(goal) = goal {
        for attempt in &goal.attempts {
            if attempt.state != "running" || attempt.superseded_at.is_some() {
                continue;
            }
            let Some(checkpoint) = checkpoints.get(&attempt.task_id).cloned() else {
                continue;
            };
            let pending = checkpoint.acknowledged_at.is_none();
            let worker = task_workers.get(&attempt.task_id).cloned().or_else(|| {
                bots.iter()
                    .find(|bot| bot.active_task_id.as_deref() == Some(attempt.task_id.as_str()))
                    .and_then(|bot| bot.worker_thread_id.clone())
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
    // E2: pending/acknowledged durable asks for non-goal channel workers use the same honest
    // checkpoint notice shape as goal attempts.
    for bot in bots {
        let Some(task_id) = bot.active_task_id.as_deref() else {
            continue;
        };
        if goal_tasks.contains(task_id)
            || !matches!(
                bot.state,
                BotSessionState::Executing
                    | BotSessionState::Acquiring
                    | BotSessionState::Compacting
            )
        {
            continue;
        }
        let Some(worker) = bot.worker_thread_id.as_deref() else {
            continue;
        };
        if !active_origins.get(worker).copied().unwrap_or(false) {
            continue;
        }
        let Some(checkpoint) = checkpoints.get(task_id).cloned() else {
            continue;
        };
        let pending = checkpoint.acknowledged_at.is_none();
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
            task_id: Some(task_id.to_owned()),
            attempt_id: Some(task_id.to_owned()),
            bot_id: Some(bot.bot_id.clone()),
            worker_thread_id: Some(worker.to_owned()),
            checkpoint: Some(checkpoint),
        });
    }
    notices.extend(f3_f4_f5_notices(
        core,
        goal,
        profile,
        bots,
        task_workers,
        events_by_thread,
    ));
    notices.extend(recovery_notices(
        thread_id,
        bots,
        task_workers,
        events_by_thread,
    ));
    // Coalesce repeats by code, task, attempt and reason, matching the session view.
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
    notices
}

/// Closed notices for worker recovery records (restart/checkpoint/grant/restore). Read only from
/// existing `context.recovery` events; no run is started, resumed or changed by this read.
fn recovery_notices(
    thread_id: &str,
    bots: &[DelegatedBotSummary],
    task_workers: &BTreeMap<String, String>,
    events_by_thread: &BTreeMap<String, Vec<ThreadEvent>>,
) -> Vec<SessionNotice> {
    use crate::agents::context_recovery::{RecoveryCode, read_records};

    let mut notices = Vec::new();
    for (worker, events) in events_by_thread {
        if worker == thread_id {
            continue;
        }
        let records = read_records(events);
        let Some(latest) = records.last() else {
            continue;
        };
        let bot = bots
            .iter()
            .find(|bot| bot.worker_thread_id.as_deref() == Some(worker.as_str()));
        let task_id = task_workers
            .iter()
            .find_map(|(task, worker_id)| (worker_id == worker).then(|| task.clone()))
            .or_else(|| bot.and_then(|bot| bot.active_task_id.clone()));
        let names = |record: &crate::agents::context_recovery::RecoveryRecord| {
            record.required_restored.join(", ")
        };
        let (code, tone, reason) = match latest.code {
            RecoveryCode::GrantRevoked => (
                "worker_recovery_grant_revoked",
                "error",
                "Recovery is blocked because project trust or a grant is closed. Nothing was resumed automatically.".to_owned(),
            ),
            RecoveryCode::PrivateHistoryNotRestored => (
                "worker_private_history_not_restored",
                "warning",
                "A recorded-context selection was not restored automatically after a restart. It stays pending for explicit action.".to_owned(),
            ),
            RecoveryCode::RestartInterrupted | RecoveryCode::CheckpointSaved => (
                "worker_restart_paused",
                "warning",
                "A restart interrupted this run. A paused checkpoint is saved; nothing continues automatically until a person resumes it.".to_owned(),
            ),
            RecoveryCode::CheckpointUnavailable => (
                "worker_restart_no_checkpoint",
                "warning",
                "A restart interrupted this run and no durable checkpoint was saved. Nothing continues automatically.".to_owned(),
            ),
            RecoveryCode::ReplayUnsafe | RecoveryCode::WriteOutcomeUnknown => (
                "worker_restart_paused",
                "warning",
                "A restart interrupted a tool action; replay safety is unknown. Nothing continues automatically.".to_owned(),
            ),
            RecoveryCode::Stopped => (
                "worker_restart_stopped",
                "neutral",
                "Automatic continuation after the restart did not start.".to_owned(),
            ),
            RecoveryCode::RequiredSourceUnavailable => (
                "worker_restore_unavailable",
                "warning",
                format!(
                    "After compaction, a required source could not be re-sent: {}.",
                    names(latest)
                ),
            ),
            RecoveryCode::NativeReconciled => (
                "worker_compaction_reconciled",
                "neutral",
                format!(
                    "A native compaction completed; the next run re-sent: {}.",
                    names(latest)
                ),
            ),
            RecoveryCode::StaleGeneration => (
                "worker_compaction_stale",
                "warning",
                "A compaction completion for an older generation was recorded and not attributed to the current session.".to_owned(),
            ),
            _ => continue,
        };
        notices.push(SessionNotice {
            code: code.into(),
            tone: tone.into(),
            reason,
            task_id: task_id.clone(),
            attempt_id: task_id,
            bot_id: bot.map(|bot| bot.bot_id.clone()),
            worker_thread_id: Some(worker.clone()),
            checkpoint: None,
        });
    }
    notices
}
