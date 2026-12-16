//! F3 write-overlap, F4 redistribution and F5 lost-plan notices for the session view.
//!
//! Pure detection over live goal attempts, channel bot summaries, brief/lease write scopes,
//! observed changed files and worker event tails. The read model never moves work, stops a
//! worker or edits a plan; it reports what a person or the Chief should decide.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    BotSessionState, CrewGoal, CrewGoalAttempt, DelegatedBotSummary, LeaseMode, LeaseState,
    ProjectCrewProfile, ProjectCrewProfileState, SessionNotice, ThreadEvent,
};

use super::monitor::{PlanHealth, classify_worker_plan};
use super::redistribute::{eligible_work, role_label};
use super::writes::{WriteScope, observed_changes, overlapping_writes};
use crate::app::Core;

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
            if let PlanHealth::Lost { unfinished } = classify_worker_plan(events) {
                let count = match unfinished {
                    Some(n) => format!(" ({n} unfinished)"),
                    None => String::new(),
                };
                notices.push(SessionNotice {
                        code: "worker_plan_lost".into(),
                        tone: "warning".into(),
                        reason: format!(
                            "{}'s local to-dos{} did not reappear after compaction; restore its own plan once before dependent writes.",
                            attempt.bot_name, count
                        ),
                        task_id: Some(attempt.step_id.clone()),
                        attempt_id: Some(attempt.task_id.clone()),
                        bot_id: Some(attempt.bot_id.clone()),
                        worker_thread_id: worker,
                        checkpoint: None,
                    });
            }
        }
    }
    notices
}
