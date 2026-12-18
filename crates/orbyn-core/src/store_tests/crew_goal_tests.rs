//! Goal admission, claims, restart reconciliation and completion at the Store boundary.

use orbyn_contracts::*;

use super::tests::*;
use super::*;
use crate::crew::goal::{self, Claim, CrewGoalStore};

fn step(id: &str, kind: &str, depends_on: &[&str]) -> CrewGoalStep {
    CrewGoalStep {
        id: id.into(),
        title: format!("Run {id}"),
        kind: kind.into(),
        depends_on: depends_on.iter().map(|id| (*id).into()).collect(),
        ..Default::default()
    }
}

fn plan() -> CrewGoalPlan {
    CrewGoalPlan {
        objective: "Repair the invoice export".into(),
        acceptance: "The midnight fixture passes".into(),
        delivery: "patch".into(),
        steps: vec![
            step("api", "work", &[]),
            step("ui", "work", &[]),
            step("tests", "check", &["api", "ui"]),
            step("review", "review", &["api", "ui"]),
        ],
    }
}

fn start(f: &Fixture) -> String {
    f.store
        .create_crew_goal(&f.thread, plan(), None)
        .unwrap()
        .id
}

fn claim(f: &Fixture, id: &str, step: &str, task: &str) -> Result<CrewGoal> {
    f.store.claim_crew_goal_step(
        &f.thread,
        id,
        step,
        task,
        step,
        "Worker",
        "Matches the required role",
    )
}

fn observe(f: &Fixture, task: &str, state: &str) -> Result<()> {
    f.store.mark_crew_goal_attempt(
        &f.thread,
        task,
        state,
        Some(&format!("Verified HEAD {}\nResult", "b".repeat(40))),
    )
}

fn pass(f: &Fixture, id: &str, step: &str, task: &str) {
    claim(f, id, step, task).unwrap();
    observe(f, task, "running").unwrap();
    observe(f, task, "succeeded").unwrap();
}

fn control(f: &Fixture, id: &str, action: &str) -> Result<CrewGoal> {
    f.store
        .control_crew_goal(&f.thread, id, action, Some("Verified."))
}

#[test]
fn only_the_current_person_request_can_create_one_matching_goal() {
    let f = fixture();
    let message = "Run as a Crew goal\nObjective: Repair the invoice export\nAcceptance: The midnight fixture passes\nDelivery: patch";
    let admit = |actor| {
        f.store
            .admit_run(Admission {
                thread_id: &f.thread,
                prompt: message,
                actor,
            })
            .unwrap()
    };
    for actor in ["system:crew", "user", "agui"] {
        let other = admit(actor);
        assert_eq!(
            f.store
                .crew_goal_user_message(&f.thread, &other.id)
                .unwrap(),
            None
        );
        assert!(
            f.store
                .create_crew_goal_for_run(&f.thread, &other.id, plan(), None)
                .is_err()
        );
        f.store
            .finish_run(&other.id, RunState::Cancelled, None)
            .unwrap();
    }
    let failed = admit("person:crew_goal");
    let mut pending = goal::new(plan(), None).unwrap();
    pending.state = "planning".into();
    pending.plan.steps.clear();
    f.store
        .record_planning_goal(&f.thread, &failed.id, &pending)
        .unwrap();
    assert_eq!(
        f.store.crew_goal(&f.thread).unwrap().unwrap().state,
        "planning"
    );
    f.store
        .finish_run(&failed.id, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store.crew_goal(&f.thread).unwrap().unwrap().state,
        "plan_failed"
    );
    let run = admit("person:crew_goal");
    pending.id = crate::util::new_id();
    f.store
        .record_planning_goal(&f.thread, &run.id, &pending)
        .unwrap();
    assert_eq!(
        f.store
            .crew_goal_user_message(&f.thread, &run.id)
            .unwrap()
            .as_deref(),
        Some(message)
    );
    let mut changed = plan();
    changed.acceptance = "Remove the fixture".into();
    assert!(
        f.store
            .create_crew_goal_for_run(&f.thread, &run.id, changed, None)
            .is_err()
    );
    let goal = f
        .store
        .create_crew_goal_for_run(&f.thread, &run.id, plan(), None)
        .unwrap();
    control(&f, &goal.id, "stop").unwrap();
    assert!(
        f.store
            .create_crew_goal_for_run(&f.thread, &run.id, plan(), None)
            .is_err()
    );
    f.store
        .finish_run(&run.id, RunState::Cancelled, None)
        .unwrap();
    let stale = admit("person:crew_goal");
    f.store
        .finish_run(&stale.id, RunState::Cancelled, None)
        .unwrap();
    assert!(
        f.store
            .create_crew_goal_for_run(&f.thread, &stale.id, plan(), None)
            .is_err()
    );
}

#[test]
fn unknown_dependencies_duplicates_cycles_and_unverified_work_are_rejected() {
    let f = fixture();
    for broken in [
        step("api", "work", &["unknown"]),
        step("ui", "work", &[]),
        step("api", "work", &["tests"]),
        step("api", "work", &["ui", "ui"]),
        step("api", "publish", &[]),
    ] {
        let mut graph = plan();
        graph.steps[0] = broken;
        assert!(f.store.create_crew_goal(&f.thread, graph, None).is_err());
    }
    let mut orphan = plan();
    orphan.steps[3].depends_on.remove(1);
    assert!(f.store.create_crew_goal(&f.thread, orphan, None).is_err());
    assert!(f.store.crew_goal(&f.thread).unwrap().is_none());
}

#[test]
fn delivery_waits_for_both_gates_and_rejects_a_raw_remote() {
    let f = fixture();
    let mut graph = plan();
    graph.delivery = "pr".into();
    graph.steps.push(step("publish", "delivery", &["review"]));
    let pin = Some("github.com/example/project#main".to_string());
    assert!(
        f.store
            .create_crew_goal(&f.thread, graph.clone(), pin.clone())
            .is_err()
    );
    graph
        .steps
        .last_mut()
        .unwrap()
        .depends_on
        .push("tests".into());
    let raw = Some("https://user@example.org/example/project#main".to_string());
    assert!(
        f.store
            .create_crew_goal(&f.thread, graph.clone(), raw)
            .is_err()
    );
    let goal = f
        .store
        .create_crew_goal(&f.thread, graph, pin.clone())
        .unwrap();
    assert_eq!(goal.origin, pin);
    for step in ["api", "ui", "review"] {
        pass(&f, &goal.id, step, step);
    }
    assert!(claim(&f, &goal.id, "publish", "no").is_err());
    pass(&f, &goal.id, "tests", "tests");
    assert!(control(&f, &goal.id, "complete").is_err());
    pass(&f, &goal.id, "publish", "pr");
    assert_eq!(
        control(&f, &goal.id, "complete").unwrap().state,
        "completed"
    );
}

#[test]
fn a_new_revision_ends_the_previous_ci_wait_and_releases_verification() {
    let f = fixture();
    let mut graph = plan();
    graph.delivery = "merge".into();
    graph
        .steps
        .push(step("publish", "delivery", &["review", "tests"]));
    let id = f
        .store
        .create_crew_goal(
            &f.thread,
            graph,
            Some("github.com/example/project#main".into()),
        )
        .unwrap()
        .id;
    for step in ["api", "ui", "tests", "review"] {
        pass(&f, &id, step, step);
    }
    f.store
        .claim_crew_goal_step(
            &f.thread,
            &id,
            "publish",
            "delivery",
            "chief",
            "Chief of Staff",
            "Deliver verified commit",
        )
        .unwrap();
    let checking = "Checking authorized delivery";
    let waiting = "Waiting for CI digest run1\nPR 7 is pending";
    f.store
        .mark_crew_goal_attempt(&f.thread, "delivery", "running", Some(checking))
        .unwrap();
    f.store
        .swap_goal_delivery_wait(&f.thread, &id, "delivery", checking, waiting)
        .unwrap();
    f.store
        .invalidate_crew_goal_revision(&f.thread, &id, &"b".repeat(40))
        .unwrap();
    let same = f.store.crew_goal(&f.thread).unwrap().unwrap();
    assert_eq!(same.attempts.last().unwrap().state, "running");
    f.store
        .invalidate_crew_goal_revision(&f.thread, &id, &"a".repeat(40))
        .unwrap();
    assert!(
        f.store
            .swap_goal_delivery_wait(&f.thread, &id, "delivery", waiting, checking)
            .is_err()
    );
    observe(&f, "delivery", "succeeded").unwrap();
    let goal = f.store.crew_goal(&f.thread).unwrap().unwrap();
    let stale = goal.attempts.last().unwrap();
    assert_eq!(stale.state, "interrupted");
    assert!(stale.ended_at.is_some());
    assert_eq!(stale.ended_at, stale.superseded_at);
    assert_eq!(stale.evidence.as_deref(), Some(waiting));
    claim(&f, &id, "tests", "fresh-tests").unwrap();
    claim(&f, &id, "review", "fresh-review").unwrap();
}

#[test]
fn competing_claims_admit_one_attempt_and_independent_work_can_overlap() {
    let f = fixture();
    let id = start(&f);
    let winners = std::thread::scope(|scope| {
        let a = scope.spawn(|| claim(&f, &id, "api", "a"));
        let b = scope.spawn(|| claim(&f, &id, "api", "b"));
        [a.join().unwrap(), b.join().unwrap()]
            .into_iter()
            .filter_map(Result::ok)
            .collect::<Vec<_>>()
    });
    assert_eq!(winners.len(), 1);
    let attempt = &winners[0].attempts[0].task_id;
    assert!(observe(&f, attempt, "succeeded").is_err());
    observe(&f, attempt, "running").unwrap();
    assert!(observe(&f, attempt, "running").is_err());
    assert!(
        f.store
            .mark_crew_goal_attempt(&f.thread, attempt, "succeeded", None)
            .is_err()
    );
    pass(&f, &id, "ui", "ui");
    assert!(claim(&f, &id, "review", "review").is_err());
    observe(&f, attempt, "succeeded").unwrap();
    assert!(claim(&f, &id, "review", "review").is_ok());
    assert!(control(&f, &id, "complete").is_err());
}

#[test]
fn repair_preserves_history_but_invalidates_prior_checks_and_revision_changes_require_reverification()
 {
    let f = fixture();
    let id = start(&f);
    for step in ["api", "ui", "tests"] {
        pass(&f, &id, step, step);
    }
    claim(&f, &id, "review", "review").unwrap();
    observe(&f, "review", "running").unwrap();
    assert!(claim(&f, &id, "api", "fix").is_err());
    observe(&f, "review", "failed").unwrap();
    pass(&f, &id, "api", "fix");
    let current = f.store.crew_goal(&f.thread).unwrap().unwrap();
    assert!(current.attempts[1].superseded_at.is_none());
    assert_eq!(current.attempts[2].state, "succeeded");
    assert!(current.attempts[2].superseded_at.is_some());
    pass(&f, &id, "review", "review2");
    assert!(control(&f, &id, "complete").is_err());
    pass(&f, &id, "tests", "tests2");
    f.store
        .invalidate_crew_goal_revision(&f.thread, &id, &"a".repeat(40))
        .unwrap();
    assert!(control(&f, &id, "complete").is_err());
    pass(&f, &id, "tests", "tests3");
    pass(&f, &id, "review", "review3");
    f.store
        .invalidate_crew_goal_revision(&f.thread, &id, &"b".repeat(40))
        .unwrap();
    assert_eq!(
        control(&f, &id, "complete").unwrap().summary.as_deref(),
        Some("Verified.")
    );
    assert!(control(&f, &id, "resume").is_err());
}

#[test]
fn bounded_retries_remain_exhausted_after_late_results() {
    let f = fixture();
    let id = start(&f);
    for task in ["first", "second", "third"] {
        claim(&f, &id, "api", task).unwrap();
        observe(&f, task, "failed").unwrap();
        observe(&f, task, "succeeded").unwrap();
    }
    assert!(claim(&f, &id, "api", "fourth").is_err());
    assert!(claim(&f, &id, "ui", "held").is_err());
    for action in ["pause", "resume", "complete", "stop"] {
        assert!(control(&f, &id, action).is_err());
    }
    let goal = f.store.crew_goal(&f.thread).unwrap().unwrap();
    assert_eq!(goal.state, "exhausted");
    assert!(goal.summary.unwrap().contains("api"));
    assert_eq!(goal.attempts.len(), 3);
    assert!(goal.attempts.iter().all(|a| a.state == "failed"));
    assert_ne!(start(&f), id);
}

#[test]
fn spent_budget_blocks_new_claims_while_reserved_workers_drain() {
    let f = fixture();
    let mut graph = plan();
    graph.steps.push(step("docs", "work", &[]));
    for s in &mut graph.steps[2..4] {
        s.depends_on.push("docs".into());
    }
    let id = f.store.create_crew_goal(&f.thread, graph, None).unwrap().id;
    claim(&f, &id, "ui", "reserved").unwrap();
    for state in ["failed", "interrupted", "cancelled"] {
        claim(&f, &id, "api", state).unwrap();
        observe(&f, state, state).unwrap();
    }
    assert_eq!(
        f.store.crew_goal(&f.thread).unwrap().unwrap().state,
        "active"
    );
    assert!(claim(&f, &id, "docs", "new").is_err());
    observe(&f, "reserved", "running").unwrap();
    control(&f, &id, "pause").unwrap();
    observe(&f, "reserved", "succeeded").unwrap();
    let goal = f.store.crew_goal(&f.thread).unwrap().unwrap();
    assert_eq!(goal.state, "exhausted");
    assert_eq!(goal.attempts[0].state, "succeeded");
    assert!(control(&f, &id, "resume").is_err());
}

#[test]
fn superseded_passes_are_history_not_failed_retries() {
    let f = fixture();
    let id = start(&f);
    pass(&f, &id, "api", "api");
    pass(&f, &id, "ui", "ui");
    for n in 0..5 {
        pass(&f, &id, "tests", &format!("check-{n}"));
        f.store
            .invalidate_crew_goal_revision(&f.thread, &id, &"a".repeat(40))
            .unwrap();
    }
    for n in 0..2 {
        let task = format!("failed-{n}");
        claim(&f, &id, "tests", &task).unwrap();
        observe(&f, &task, "failed").unwrap();
    }
    pass(&f, &id, "tests", "verified");
    pass(&f, &id, "review", "reviewed");
    assert_eq!(control(&f, &id, "complete").unwrap().state, "completed");
}

#[test]
fn history_limit_preserves_final_success_until_evidence_changes() {
    let mut goal = goal::new(plan(), None).unwrap();
    let evidence = format!("Verified HEAD {}", "b".repeat(40));
    for n in 0..goal::MAX_HISTORY {
        let step = match n {
            0 => "api",
            1 => "ui",
            _ if n == goal::MAX_HISTORY - 1 => "review",
            _ => "tests",
        };
        let task = format!("attempt-{n}");
        goal::claim(
            &mut goal,
            Claim {
                step_id: step,
                task_id: &task,
                bot_id: step,
                bot_name: "Worker",
                reason: "Verify revision",
                bot: None,
            },
        )
        .unwrap();
        goal::mark(&mut goal, &task, "running", None).unwrap();
        goal::mark(&mut goal, &task, "succeeded", Some(&evidence)).unwrap();
        if step == "tests" && n < goal::MAX_HISTORY - 2 {
            goal::invalidate_revision(&mut goal, &"a".repeat(40)).unwrap();
        }
    }
    assert_eq!(goal.state, "active");
    goal::control(&mut goal.clone(), "complete", Some("Done")).unwrap();
    goal::invalidate_revision(&mut goal, &"a".repeat(40)).unwrap();
    assert_eq!(goal.state, "exhausted");
    assert_eq!(goal.attempts.len(), goal::MAX_HISTORY);
}

fn queue(f: &Fixture, task: &str, bot: &str) {
    let item: BotQueueItem = serde_json::from_value(serde_json::json!({
        "task_id": task, "thread_id": f.thread, "project_id": f.store.thread(&f.thread).unwrap().project_id,
        "bot_id": bot, "prompt": "Run", "cursor": 0, "enqueued_at": crate::util::now()
    })).unwrap();
    f.store.enqueue_crew_bot_queue_item(&item).unwrap();
}

#[test]
fn restart_preserves_a_durable_queue_and_never_replays_an_uncertain_write() {
    let f = fixture();
    let id = start(&f);
    claim(&f, &id, "api", "a").unwrap();
    queue(&f, "a", "api");
    observe(&f, "a", "running").unwrap();
    claim(&f, &id, "ui", "b").unwrap();
    queue(&f, "b", "ui");
    drop(f.store);
    let store = Store::open(&f.path, "epoch-b").unwrap();
    store.recover_crew_goals().unwrap();
    store.recover_crew_goals().unwrap();
    let goal = store.crew_goal(&f.thread).unwrap().unwrap();
    assert_eq!(goal.state, "paused");
    assert_eq!(goal.attempts[0].state, "interrupted");
    assert!(goal.attempts[0].ended_at.is_some());
    assert_eq!(goal.attempts[1].state, "queued");
    let pending = store.list_crew_bot_queue_items().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].task_id, "b");
    assert!(
        store
            .mark_crew_goal_attempt(&f.thread, "a", "running", None)
            .is_err()
    );
    store
        .control_crew_goal(&f.thread, &id, "stop", None)
        .unwrap();
    assert!(store.list_crew_bot_queue_items().unwrap().is_empty());
    store.recover_crew_goals().unwrap();
    assert_eq!(
        store.crew_goal(&f.thread).unwrap().unwrap().state,
        "stopped"
    );
}

#[test]
fn claim_without_enqueue_is_interrupted_and_old_events_cannot_change_a_new_goal() {
    let f = fixture();
    let id = start(&f);
    claim(&f, &id, "api", "orphan").unwrap();
    f.store.recover_crew_goals().unwrap();
    assert_eq!(
        f.store.crew_goal(&f.thread).unwrap().unwrap().state,
        "paused"
    );
    control(&f, &id, "stop").unwrap();
    let new = start(&f);
    assert_ne!(new, id);
    assert!(control(&f, &id, "stop").is_err());
    assert!(observe(&f, "orphan", "running").is_err());
    observe(&f, "orphan", "succeeded").unwrap();
    let other = thread_in(&f.store, &f.store.thread(&f.thread).unwrap().project_id);
    assert!(f.store.crew_goal(&other).unwrap().is_none());
    assert!(
        f.store
            .control_crew_goal(&other, &new, "stop", None)
            .is_err()
    );
    assert_eq!(f.store.crew_goal(&f.thread).unwrap().unwrap().id, new);
    f.store.delete_thread(&f.thread, "test").unwrap();
    assert!(f.store.crew_goal(&f.thread).unwrap().is_none());
}

#[test]
fn restart_pauses_a_stranded_lead_but_preserves_a_scheduled_wake() {
    let f = fixture();
    let id = start(&f);
    let wake = f
        .store
        .enqueue_crew_note(&f.thread, "Continue", &[], &Default::default())
        .unwrap();
    f.store.recover_crew_goals().unwrap();
    assert_eq!(
        f.store.crew_goal(&f.thread).unwrap().unwrap().state,
        "active"
    );
    f.store.remove_queued(&wake.id).unwrap();
    f.store.recover_crew_goals().unwrap();
    let paused = f.store.crew_goal(&f.thread).unwrap().unwrap();
    assert_eq!(paused.state, "paused");
    assert!(paused.summary.unwrap().contains("Resume"));
    assert!(control(&f, &id, "resume").unwrap().summary.is_none());
    let held = f
        .store
        .control_crew_goal(&f.thread, &id, "pause", Some("Choose an invoice rule."))
        .unwrap();
    assert_eq!(held.summary.as_deref(), Some("Choose an invoice rule."));
    assert!(control(&f, &id, "stop").unwrap().summary.is_none());
}

#[test]
fn launch_selection_survives_a_restart_and_wait_reasons_are_snapshot_only() {
    let f = fixture();
    let id = start(&f);
    let mut bot: CrewBotConfig = serde_json::from_value(serde_json::json!({
        "id": "builder", "name":"Builder", "provider":"codex", "model":"default",
        "effort":"medium"
    }))
    .unwrap();
    let mut goal = f
        .store
        .claim_crew_goal_bot(&f.thread, &id, "api", "job", &bot, "Ready")
        .unwrap();
    assert_eq!(goal.attempts[0].model.as_deref(), Some("default"));
    assert_eq!(goal.attempts[0].effort.as_deref(), Some("medium"));
    crate::crew::bot_drain::BotDrainScheduler::new().describe_goal_waits(
        &f.thread,
        &mut goal.attempts,
        None,
    );
    assert_eq!(
        goal.attempts[0].wait_reason.as_deref(),
        Some("Queue reason unavailable.")
    );
    let selected = ModelSelection {
        model: Some("resolved-choice".into()),
        effort: Some("high".into()),
        ..Default::default()
    };
    f.store
        .start_crew_goal_bot(&f.thread, "job", None, "codex", &selected)
        .unwrap();
    bot.provider = "different".into();
    assert!(
        f.store
            .start_crew_goal_bot(&f.thread, "job", None, &bot.provider, &Default::default())
            .is_err()
    );
    observe(&f, "job", "succeeded").unwrap();
    drop(f.store);
    let reopened = Store::open(&f.path, "epoch-b").unwrap();
    let goal = reopened.crew_goal(&f.thread).unwrap().unwrap();
    let attempt = &goal.attempts[0];
    assert_eq!(attempt.provider.as_deref(), Some("codex"));
    assert_eq!(attempt.model.as_deref(), Some("resolved-choice"));
    assert_eq!(attempt.effort.as_deref(), Some("high"));
    assert_eq!(attempt.reason, "Ready");
    assert!(attempt.wait_reason.is_none());
}

#[test]
fn retry_is_atomic_and_cannot_replace_a_newer_goal_or_queued_worker() {
    let f = fixture();
    let mut pending = goal::new(plan(), None).unwrap();
    pending.state = "planning".into();
    pending.plan.steps.clear();
    let start = |goal: &CrewGoal, expected: Option<&str>| {
        let prompt = format!(
            "Run as a Crew goal\nObjective: {}\nAcceptance: {}\nDelivery: {}",
            goal.plan.objective, goal.plan.acceptance, goal.plan.delivery,
        );
        f.store.admit_prepared_run(
            Admission {
                thread_id: &f.thread,
                prompt: &prompt,
                actor: "person:crew_goal",
            },
            &[],
            Some((goal, expected)),
        )
    };
    let run = start(&pending, None).unwrap();
    f.store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    let mut next = pending.clone();
    next.id = crate::util::new_id();
    assert!(start(&next, Some("stale")).is_err());
    next.plan.delivery = "merge".into();
    assert!(start(&next, Some(&pending.id)).is_err());
    assert!(f.store.thread(&f.thread).unwrap().active_run.is_none());
    next.plan.delivery = "patch".into();
    let retry = start(&next, Some(&pending.id)).unwrap();
    f.store
        .finish_run(&retry.id, RunState::Completed, None)
        .unwrap();
    assert!(start(&pending, Some(&pending.id)).is_err());
    pending.id = crate::util::new_id();
    queue(&f, "unrelated", "api");
    assert!(start(&pending, Some(&next.id)).is_err());
    assert_eq!(f.store.crew_goal(&f.thread).unwrap().unwrap().id, next.id);
    assert!(f.store.thread(&f.thread).unwrap().active_run.is_none());
    assert_eq!(f.store.list_crew_bot_queue_items().unwrap().len(), 1);
}

#[test]
fn writer_commit_is_recorded_once_and_never_parsed_from_a_worker_message() {
    let f = fixture();
    let id = start(&f);
    let tip = "a".repeat(40);
    let report = format!("Commit {tip}\nRESULT: DONE");
    for task in ["api", "ui"] {
        claim(&f, &id, task, task).unwrap();
        observe(&f, task, "running").unwrap();
    }
    f.store
        .mark_crew_goal_attempt(&f.thread, "api", "succeeded", Some(&report))
        .unwrap();
    f.store
        .finish_crew_goal_writer(&f.thread, "ui", &tip, &report)
        .unwrap();
    assert!(
        f.store
            .finish_crew_goal_writer(&f.thread, "ui", &"b".repeat(40), &report)
            .is_err()
    );
    let goal = f.store.crew_goal(&f.thread).unwrap().unwrap();
    assert_eq!(goal.attempts[0].writer_head, None);
    assert_eq!(goal.attempts[1].writer_head.as_deref(), Some(tip.as_str()));
    assert_eq!(goal.attempts[1].state, "succeeded");
}

/// Each module has its own check and review: retrying one module supersedes only its own gates
/// and its dependents, so the other module can be verified while the retry is still running.
fn item_plan() -> CrewGoalPlan {
    CrewGoalPlan {
        objective: "Ship two independent modules".into(),
        acceptance: "Each module has its own passing check and review".into(),
        delivery: "patch".into(),
        steps: vec![
            step("api", "work", &[]),
            step("api-check", "check", &["api"]),
            step("api-review", "review", &["api"]),
            step("ui", "work", &[]),
            step("ui-check", "check", &["ui"]),
            step("ui-review", "review", &["ui"]),
        ],
    }
}

fn attempt_named<'a>(goal: &'a CrewGoal, task: &str) -> &'a CrewGoalAttempt {
    goal.attempts
        .iter()
        .find(|a| a.task_id == task)
        .unwrap_or_else(|| panic!("missing attempt {task}"))
}

#[test]
fn retrying_one_item_retires_only_its_writer_commit() {
    let f = fixture();
    let id = f
        .store
        .create_crew_goal(&f.thread, item_plan(), None)
        .unwrap()
        .id;
    let api_tip = "a".repeat(40);
    let ui_tip = "b".repeat(40);
    for (step, task, tip) in [("api", "api-1", &api_tip), ("ui", "ui-1", &ui_tip)] {
        claim(&f, &id, step, task).unwrap();
        observe(&f, task, "running").unwrap();
        let report = format!("Commit {tip}\nRESULT: DONE");
        f.store
            .finish_crew_goal_writer(&f.thread, task, tip, &report)
            .unwrap();
    }
    assert_eq!(
        attempt_named(&f.store.crew_goal(&f.thread).unwrap().unwrap(), "api-1")
            .writer_head
            .as_deref(),
        Some(api_tip.as_str())
    );
    assert_eq!(
        attempt_named(&f.store.crew_goal(&f.thread).unwrap().unwrap(), "ui-1")
            .writer_head
            .as_deref(),
        Some(ui_tip.as_str())
    );

    // ui's check fails and ui is retried. Only ui's old writer attempt is superseded, so a
    // verification of api no longer has to include ui's retired commit.
    claim(&f, &id, "ui-check", "ui-check-1").unwrap();
    observe(&f, "ui-check-1", "running").unwrap();
    observe(&f, "ui-check-1", "failed").unwrap();
    let retried = claim(&f, &id, "ui", "ui-2").unwrap();
    let ui_old = attempt_named(&retried, "ui-1");
    assert!(ui_old.superseded_at.is_some());
    assert_eq!(
        ui_old.writer_head.as_deref(),
        Some(ui_tip.as_str()),
        "the retired commit stays in history, but it is no longer current"
    );
    let api_current = attempt_named(&retried, "api-1");
    assert!(api_current.superseded_at.is_none());
    assert_eq!(api_current.writer_head.as_deref(), Some(api_tip.as_str()));
}

#[test]
fn per_item_verification_continues_while_another_item_retries() {
    let f = fixture();
    let id = f
        .store
        .create_crew_goal(&f.thread, item_plan(), None)
        .unwrap()
        .id;
    pass(&f, &id, "api", "api-1");
    pass(&f, &id, "ui", "ui-1");

    // ui's own check fails; the lead retries ui. Only ui and its own gates are superseded.
    claim(&f, &id, "ui-check", "ui-check-1").unwrap();
    observe(&f, "ui-check-1", "running").unwrap();
    observe(&f, "ui-check-1", "failed").unwrap();
    let retried = claim(&f, &id, "ui", "ui-2").unwrap();
    assert!(attempt_named(&retried, "ui-1").superseded_at.is_some());
    assert!(
        attempt_named(&retried, "ui-check-1")
            .superseded_at
            .is_some()
    );
    assert!(attempt_named(&retried, "api-1").superseded_at.is_none());
    observe(&f, "ui-2", "running").unwrap();

    // While ui retries, api verifies on its own gates. A live retry of another item is not a blocker.
    pass(&f, &id, "api-check", "api-check-1");
    pass(&f, &id, "api-review", "api-review-1");
    let verifying = f.store.crew_goal(&f.thread).unwrap().unwrap();
    assert!(
        attempt_named(&verifying, "api-check-1")
            .superseded_at
            .is_none()
    );
    assert!(
        attempt_named(&verifying, "api-review-1")
            .superseded_at
            .is_none()
    );
    assert_eq!(attempt_named(&verifying, "ui-2").state, "running");

    // Goal status still needs every item verified: api alone cannot complete the goal.
    assert!(control(&f, &id, "complete").is_err());

    // ui's repair lands and its own gates pass; api's evidence stays current and is not re-run.
    observe(&f, "ui-2", "succeeded").unwrap();
    pass(&f, &id, "ui-check", "ui-check-2");
    pass(&f, &id, "ui-review", "ui-review-2");
    assert_eq!(control(&f, &id, "complete").unwrap().state, "completed");

    let finished = f.store.crew_goal(&f.thread).unwrap().unwrap();
    let mut owners: Vec<&str> = finished
        .attempts
        .iter()
        .map(|a| a.task_id.as_str())
        .collect();
    owners.sort_unstable();
    owners.dedup();
    assert_eq!(
        owners.len(),
        finished.attempts.len(),
        "one task ID owns one step attempt; no duplicate ownership"
    );
    for (task, step_id) in [
        ("api-1", "api"),
        ("api-check-1", "api-check"),
        ("api-review-1", "api-review"),
        ("ui-2", "ui"),
        ("ui-check-2", "ui-check"),
        ("ui-review-2", "ui-review"),
    ] {
        let entry = attempt_named(&finished, task);
        assert_eq!(entry.step_id, step_id);
        assert!(entry.superseded_at.is_none(), "{task} is still current");
    }
    for task in ["api-check-1", "api-review-1"] {
        assert!(
            attempt_named(&finished, task)
                .evidence
                .as_deref()
                .is_some_and(|evidence| evidence.starts_with("Verified HEAD ")),
            "{task} keeps its own honest evidence"
        );
    }
}
