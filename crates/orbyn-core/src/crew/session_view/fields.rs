//! Field extraction for the session view: worker motion annotations, shared-task brief/scope
//! facts and the Environment rows. Pure reads over stored state; nothing comes from text.

use std::collections::BTreeMap;

use orbyn_contracts::{
    CrewGoal, CrewGoalStep, EngineStatus, EngineTier, LeaseMode, LeaseState, Project,
    QuestionState, SessionEnvironment, SessionPlanRecovery, SessionWorker, SessionWorkspaceLease,
    SessionWorkspaceMode, Thread, ThreadEvent,
};

use super::context::latest_context;
use super::motion::{attempt_number, elapsed_secs, verified_candidates, worker_motion};
use crate::app::Core;
use crate::crew::plan_restore::{PLAN_RECOVERY_NOTE, plan_recovery};
use crate::error::Result;

/// Facts from the latest attempt's own task: brief outcome, declared write scope and recorded
/// candidate revision. Goal steps do not persist a planned owner or per-step acceptance.
pub(super) struct TaskFacts {
    pub(super) brief: Option<String>,
    pub(super) write_scope: Vec<String>,
    pub(super) candidate_revision: Option<String>,
    pub(super) planned_role: Option<&'static str>,
    pub(super) acceptance_checks: Vec<String>,
}

/// Read the brief, leases and writer evidence of `step`'s latest attempt.
pub(super) fn task_facts(
    core: &Core,
    goal: &CrewGoal,
    step: &CrewGoalStep,
    profile_checks: &[String],
) -> Result<TaskFacts> {
    let latest_attempt = goal.attempts.iter().rev().find(|a| a.step_id == step.id);
    let brief = latest_attempt.and_then(|a| core.store.crew_brief(&a.task_id).ok().flatten());
    let brief_outcome = brief.as_ref().map(|b| b.outcome.clone());
    let mut write_scope: Vec<String> = brief
        .as_ref()
        .map(|b| {
            b.files
                .iter()
                .filter(|f| f.mode == LeaseMode::Write)
                .map(|f| f.path.as_str().to_owned())
                .collect()
        })
        .unwrap_or_default();
    if write_scope.is_empty()
        && let Some(attempt) = latest_attempt
    {
        write_scope = core
            .store
            .crew_leases(&attempt.task_id)?
            .into_iter()
            .filter(|lease| {
                lease.mode == LeaseMode::Write
                    && matches!(lease.state, LeaseState::Granted | LeaseState::Transferred)
            })
            .flat_map(|lease| lease.paths.into_iter().map(|path| path.as_str().to_owned()))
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
        profile_checks.to_vec()
    } else {
        Vec::new()
    };
    Ok(TaskFacts {
        brief: brief_outcome,
        write_scope,
        candidate_revision,
        planned_role,
        acceptance_checks,
    })
}

/// Fill each worker's motion fields: its own plan, pending approval/question, failure marker,
/// attempt metadata and verified result. Read-only; never inferred from matching text.
pub(super) fn annotate_workers(
    core: &Core,
    workers: &mut [SessionWorker],
    goal: Option<&CrewGoal>,
    task_workers: &BTreeMap<String, String>,
    events_by_thread: &BTreeMap<String, Vec<ThreadEvent>>,
    project_id: &str,
    parent_cwd: &str,
) -> Result<()> {
    let verified = goal.map(verified_candidates).unwrap_or_default();
    let now_secs = crate::util::unix_now();
    for worker in workers {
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
            worker.context = latest_context(thread_events);
            worker.plan_recovery =
                plan_recovery(thread_events).map(|recovery| SessionPlanRecovery {
                    state: recovery.state,
                    episode: recovery.episode,
                    requested_at: recovery.requested_at,
                    restored_at: recovery.restored_at,
                    item_count: recovery.item_count,
                    unfinished: recovery.unfinished,
                    plan_digest: recovery.plan_digest,
                    note: PLAN_RECOVERY_NOTE.to_owned(),
                });
            worker.context_restore =
                crate::crew::channel_runner::context_restore::read_state(thread_events);
            worker.last_known_at = worker.last_activity_at.clone();
            worker.approval_id = core
                .store
                .pending_for_thread(worker_id)?
                .into_iter()
                .next()
                .map(|row| row.id);
            worker.question_id = core
                .store
                .list_questions(Some(worker_id), Some(QuestionState::Pending))?
                .into_iter()
                .next()
                .map(|row| row.id);
        }
        if let Some(goal) = goal {
            let attempt = worker
                .task_id
                .as_deref()
                .and_then(|tid| goal.attempts.iter().rev().find(|a| a.task_id == tid))
                .or_else(|| {
                    worker.worker_thread_id.as_deref().and_then(|wid| {
                        goal.attempts.iter().rev().find(|a| {
                            task_workers
                                .get(&a.task_id)
                                .is_some_and(|w| w.as_str() == wid)
                        })
                    })
                });
            if let Some(attempt) = attempt {
                worker.attempt_id = Some(attempt.task_id.clone());
                worker
                    .task_id
                    .get_or_insert_with(|| attempt.task_id.clone());
                worker.attempt_number = attempt
                    .attempt_number
                    .or_else(|| attempt_number(goal, &attempt.task_id));
                worker.started_at = attempt.started_at.clone();
                worker.ended_at = attempt.ended_at.clone();
                worker.elapsed_secs = elapsed_secs(attempt, now_secs);
                match verified.get(&attempt.task_id) {
                    Some(candidate) => {
                        worker.verified_result = Some(true);
                        worker.candidate_revision = Some(candidate.clone());
                    }
                    None => worker.verified_result = Some(false),
                }
            }
        }
        if let Some(active_lease) = goal.and_then(|g| {
            core.crew.workspace_leases.active_for_worker(
                project_id,
                &g.id,
                worker.task_id.as_deref(),
                &worker.bot_id,
            )
        }) {
            worker.workspace = Some(active_lease);
        } else if worker.workspace.is_none() {
            worker.workspace = worker_workspace_lease(core, worker, parent_cwd);
        } else if let (Some(lease), Some(attempt_num)) =
            (worker.workspace.as_mut(), worker.attempt_number)
        {
            lease.generation = lease.generation.max(u64::from(attempt_num.max(1)));
        }
        if worker.attempt_id.is_none() {
            worker.attempt_id = worker.task_id.clone();
        }
    }
    Ok(())
}

/// Derives an isolated code workspace lease from stored run or worker-thread worktree facts.
/// Returns `None` when the worker has no isolated worktree or only points at the shared parent
/// checkout; never fabricates a workspace lease or substitutes a branch name for a checkout path.
fn worker_workspace_lease(
    core: &Core,
    worker: &SessionWorker,
    parent_cwd: &str,
) -> Option<SessionWorkspaceLease> {
    let parent_root = parent_cwd.trim();
    let is_isolated_path = |path: &str| !path.is_empty() && path != parent_root;
    let thread_worktree = worker
        .worker_thread_id
        .as_deref()
        .and_then(|wid| core.store.thread(wid).ok())
        .and_then(|thread| thread.worktree)
        .map(|wt| wt.path.trim().to_owned())
        .filter(|path| is_isolated_path(path));
    let run_worktree = worker
        .task_id
        .as_deref()
        .and_then(|task_id| core.store.crew_run(task_id).ok().flatten())
        .and_then(|run| run.worktree)
        .map(|s| s.trim().to_owned())
        .filter(|path| is_isolated_path(path));
    let checkout = run_worktree.or(thread_worktree)?;
    Some(SessionWorkspaceLease {
        workspace_id: format!("ws:code:{}", worker.bot_id.to_ascii_lowercase()),
        mode: SessionWorkspaceMode::Code,
        generation: u64::from(worker.attempt_number.unwrap_or(1).max(1)),
        checkout: Some(checkout),
        profile_id: None,
        preview_tab_id: None,
        expires_at: None,
        policy_revision: None,
    })
}

/// The Environment rows: checkout, host, cached runtime status and engine-profile kind.
pub(super) fn environment(
    project: &Project,
    thread: &Thread,
    goal: Option<&CrewGoal>,
    engine_status: Option<&EngineStatus>,
) -> SessionEnvironment {
    SessionEnvironment {
        project_name: project.name.clone(),
        trusted: project.trusted,
        branch: thread.worktree.as_ref().map(|w| w.branch.clone()),
        worktree: thread.worktree.as_ref().map(|w| w.path.clone()),
        baseline_head: goal
            .map(|g| g.baseline_head.clone())
            .filter(|head| !head.trim().is_empty()),
        goal_state: goal.map(|g| g.state.clone()),
        execution_host: Some("local_service".into()),
        execution_host_os: Some(std::env::consts::OS.to_owned()),
        runtime_engine: engine_status
            .map(|status| status.id.clone())
            .or_else(|| Some(thread.engine.clone())),
        runtime_name: engine_status.map(|status| status.name.clone()),
        runtime_version: engine_status.and_then(|status| status.version.clone()),
        runtime_tier: engine_status.map(|status| {
            serde_json::to_value(status.tier)
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_default()
        }),
        runtime_installed: engine_status.map(|status| status.installed),
        profile_kind: engine_status.and_then(|status| match status.tier {
            EngineTier::Native => Some("native".into()),
            EngineTier::Acp => Some("acp".into()),
            _ => None,
        }),
    }
}

/// The goal's plan-level acceptance text, when one is recorded.
pub(super) fn goal_acceptance(goal: Option<&CrewGoal>) -> Option<String> {
    goal.map(|g| g.plan.acceptance.clone())
        .filter(|acceptance| !acceptance.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{CrewGoalAttempt, CrewGoalPlan, SessionWorker};

    use super::*;
    use crate::app::CoreConfig;
    use crate::testing::TempDir;

    #[test]
    fn task_facts_and_annotate_workers_propagate_store_errors() {
        let dir = TempDir::new();
        let core = Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();
        let db_path = core.config.data_dir.join("orbyn.sqlite3");
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute_batch("DROP TABLE crew_leases; DROP TABLE approvals;")
            .unwrap();

        let step = CrewGoalStep {
            id: "work-1".into(),
            title: "Build".into(),
            kind: "work".into(),
            ..Default::default()
        };
        let goal = CrewGoal {
            id: "goal-1".into(),
            plan: CrewGoalPlan {
                objective: "obj".into(),
                acceptance: "acc".into(),
                delivery: "patch".into(),
                steps: vec![step.clone()],
            },
            baseline_head: "abc".into(),
            baseline_branch: None,
            origin: None,
            checks: Vec::new(),
            state: "active".into(),
            attempts: vec![CrewGoalAttempt {
                task_id: "task-1".into(),
                step_id: "work-1".into(),
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                reason: "work".into(),
                state: "running".into(),
                queued_at: "2026-01-01T00:00:00Z".into(),
                started_at: None,
                ended_at: None,
                attempt_number: Some(1),
                evidence: None,
                superseded_at: None,
                writer_head: None,
                wait_reason: None,
                provider: None,
                model: None,
                effort: None,
            }],
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            summary: None,
        };
        assert!(task_facts(&core, &goal, &step, &[]).is_err());

        let mut worker: SessionWorker = serde_json::from_value(serde_json::json!({
            "bot_id": "builder",
            "bot_name": "Builder",
            "group": "running",
            "status_label": "Working",
            "queue_depth": 0,
            "source": "channel",
            "worker_thread_id": "thread-w1"
        }))
        .unwrap();
        let res = annotate_workers(
            &core,
            std::slice::from_mut(&mut worker),
            None,
            &BTreeMap::new(),
            &BTreeMap::new(),
            "proj-1",
            "/tmp",
        );
        assert!(res.is_err());
    }
}
