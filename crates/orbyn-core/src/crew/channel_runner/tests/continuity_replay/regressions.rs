//! Deterministic regressions for the baseline continuity gaps.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use orbyn_contracts::BotSessionState;
use serde_json::json;
use tokio::sync::Notify;

use super::super::wait_until;
use super::support::{
    ReplayPlan, TeamSetup, active_snapshot, bot_results, effective_turns, lead_binding, setup,
    start_goal, worker_thread,
};

async fn ready_builder(
    s: &TeamSetup,
) -> (
    orbyn_contracts::ProjectCrewProfile,
    orbyn_contracts::CrewBotConfig,
) {
    let profile = s.core.crew_project_profile(&s.project_id).await.unwrap();
    let bot = profile
        .roster
        .iter()
        .find(|b| b.id == "builder")
        .unwrap()
        .clone();
    (profile, bot)
}

fn assert_start_refused(s: &TeamSetup, task: &str, prefix: &str) {
    assert_eq!(
        s.runs.lock().unwrap().len(),
        1,
        "refused start sends nothing"
    );
    assert!(s.core.store.crew_run(task).unwrap().is_none());
    assert_refusal_event(s, task, prefix);
}

fn assert_refusal_event(s: &TeamSetup, task: &str, prefix: &str) {
    let results = bot_results(&s.core, &s.lead_id);
    assert!(
        results.iter().any(|result| {
            result["taskId"] == task
                && result["status"] == "Failed"
                && result["error"]
                    .as_str()
                    .is_some_and(|error| error.starts_with(prefix))
        }),
        "{results:?}"
    );
}

async fn expect_one_channel_run(s: &TeamSetup) {
    wait_until(2400, Duration::from_millis(10), || {
        let done = s
            .core
            .crew_thread_bots(&s.lead_id)
            .unwrap()
            .bots
            .into_iter()
            .any(|b| b.bot_id == "builder" && b.state == BotSessionState::Dormant);
        (done && s.runs.lock().unwrap().len() == 1).then_some(())
    })
    .await
    .expect("first channel task completed");
}

#[tokio::test]
async fn channel_launches_record_crew_runs_and_turn_budget_refuses_a_new_task() {
    let plan: Arc<dyn Fn(&str) -> ReplayPlan + Send + Sync> =
        Arc::new(|_| ReplayPlan::Text("done".into()));
    let s = setup(plan, false, false, 20, 300, 900).await;
    s.core
        .set_preferences(
            None,
            &BTreeMap::from([("crew_turn_budget".to_owned(), json!(1))]),
        )
        .unwrap();
    let (profile, bot) = ready_builder(&s).await;
    let (first, _, _) = s
        .core
        .crew
        .channels
        .dispatch_bot_delegation(&s.lead_id, &profile, &bot, "first task", Vec::new(), 0)
        .unwrap();
    s.core.drain_project_queues(&s.project_id).await;
    expect_one_channel_run(&s).await;
    let run = s
        .core
        .store
        .crew_run(&first)
        .unwrap()
        .expect("channel launch records a crew run row");
    assert!(run.channel);
    assert_eq!(run.lead_thread_id, s.lead_id);
    assert_eq!(run.attempts, 1);
    assert_eq!(
        s.core.store.crew_turns_spent_in_crew(&s.lead_id).unwrap(),
        1
    );
    let (second, _, _) = s
        .core
        .crew
        .channels
        .dispatch_bot_delegation(&s.lead_id, &profile, &bot, "second task", Vec::new(), 0)
        .unwrap();
    s.core.drain_project_queues(&s.project_id).await;
    assert_start_refused(
        &s,
        &second,
        "The crew has spent its turn budget. Review it in Settings › Crew & Bots › Advanced.",
    );
    s.core.runs.shutdown().await;
}

#[tokio::test]
async fn checkpoint_resume_rechecks_spent_crew_budget_before_launch() {
    let s = setup(
        Arc::new(|_| ReplayPlan::Text("unexpected".into())),
        false,
        false,
        20,
        300,
        900,
    )
    .await;
    let (profile, bot) = ready_builder(&s).await;
    let task = "task-interrupted";
    s.core
        .set_preferences(
            None,
            &BTreeMap::from([("crew_turn_budget".to_owned(), json!(1))]),
        )
        .unwrap();
    s.core
        .store
        .record_channel_crew_run_turn(task, &s.lead_id, &bot.id)
        .unwrap();
    s.core
        .crew
        .channels
        .record_task_turn_started(&s.lead_id, task);
    s.core
        .crew
        .channels
        .resume_checkpoint_task(
            &s.lead_id,
            &profile,
            &Default::default(),
            &bot.id,
            Some(task),
            "resume",
        )
        .unwrap()
        .expect("checkpoint scheduled");

    s.core.drain_project_queues(&s.project_id).await;
    assert_refusal_event(
        &s,
        task,
        "The crew has spent its turn budget. Review it in Settings › Crew & Bots › Advanced.",
    );
    assert!(s.runs.lock().unwrap().is_empty());
    assert_eq!(
        s.core.store.crew_turns_spent_in_crew(&s.lead_id).unwrap(),
        1
    );
    s.core.runs.shutdown().await;
}

#[tokio::test]
async fn channel_goal_attempt_records_a_crew_run_row() {
    let gate = Arc::new(Notify::new());
    let held = gate.clone();
    let plan: Arc<dyn Fn(&str) -> ReplayPlan + Send + Sync> = Arc::new(move |prompt| {
        if prompt.contains("REPLAY-GOAL") {
            ReplayPlan::HoldText {
                gate: held.clone(),
                text: "Work done.\nRESULT: DONE".into(),
            }
        } else {
            ReplayPlan::Text("ok".into())
        }
    });
    let s = setup(plan, true, true, 20, 300, 900).await;
    let steps = json!([
        { "id": "work-1", "title": "Do the work", "kind": "work", "depends_on": [] },
        { "id": "check-1", "title": "Check it", "kind": "check", "depends_on": ["work-1"] },
        { "id": "review-1", "title": "Review it", "kind": "review", "depends_on": ["work-1"] }
    ]);
    let (goal_id, lead_run) = start_goal(&s, steps).await;
    let binding = lead_binding(&s, &lead_run);
    let reply = s
        .core
        .crew_delegate_tool(
            &binding,
            &json!({
                "bot": "backend",
                "prompt": "REPLAY-GOAL work on the change",
                "goal_id": goal_id,
                "step_id": "work-1",
                "reason": "Backend owns the change."
            }),
        )
        .await
        .unwrap();
    let task_id = reply["task_id"].as_str().unwrap().to_owned();
    s.core.drain_project_queues(&s.project_id).await;
    wait_until(2400, Duration::from_millis(10), || {
        worker_thread(&s, "backend")
    })
    .await
    .expect("goal worker executing");
    let run = s
        .core
        .store
        .crew_run(&task_id)
        .unwrap()
        .expect("goal attempt has a crew run row");
    assert!(run.channel);
    assert_eq!(run.lead_thread_id, s.lead_id);
    assert!(run.attempts >= 1);
    gate.notify_one();
    wait_until(2400, Duration::from_millis(10), || {
        let goal = s.core.store.crew_goal(&s.lead_id).unwrap()?;
        goal.attempts
            .iter()
            .find(|a| a.task_id == task_id && a.state == "succeeded")
            .map(|_| ())
    })
    .await
    .expect("goal attempt proof finished");
    s.core.runs.shutdown().await;
}

#[tokio::test]
async fn channel_background_daily_budget_debits_turn_and_refuses_after_cap() {
    let plan: Arc<dyn Fn(&str) -> ReplayPlan + Send + Sync> =
        Arc::new(|_| ReplayPlan::Text("done".into()));
    let s = setup(plan, false, false, 20, 300, 900).await;
    let request: orbyn_contracts::BackgroundCrewCreate = serde_json::from_value(json!({
        "project_id": s.project_id, "name": "channel-budget", "template": "fix_failing_ci",
        "trigger": {"kind": "ci_failure", "branch": "main"},
        "budget": {"turns": 20, "minutes": 30}, "daily": {"runs": 5, "turns": 1}, "utc_offset_minutes": 0,
    })).unwrap();
    let crew = s.core.background_create(&request).await.unwrap();
    s.core.background_set_enabled(&crew.id, true).unwrap();
    s.core
        .store
        .start_background_run_as(&crew.id, &s.lead_id, "test")
        .unwrap();
    let (profile, bot) = ready_builder(&s).await;
    let dispatch = |prompt: &str| {
        s.core
            .crew
            .channels
            .dispatch_bot_delegation(&s.lead_id, &profile, &bot, prompt, Vec::new(), 0)
            .unwrap()
            .0
    };
    let first = dispatch("first task");
    s.core.drain_project_queues(&s.project_id).await;
    expect_one_channel_run(&s).await;
    assert!(s.core.store.crew_run(&first).unwrap().is_some());
    let (day, _) =
        crate::crew::background_daily::local_day_and_reset(0, crate::util::unix_now()).unwrap();
    assert_eq!(
        s.core
            .store
            .background_daily_spent(&crew.id, &day, "alpha")
            .unwrap(),
        (1, 1),
        "the accepted channel launch debits one background daily turn"
    );
    let second = dispatch("second task");
    s.core.drain_project_queues(&s.project_id).await;
    assert_start_refused(&s, &second, "daily budget spent: alpha");
    s.core.runs.shutdown().await;
}

#[tokio::test]
async fn turn_window_hit_still_finishes_a_completed_goal_proof_handoff() {
    let gate = Arc::new(Notify::new());
    let held = gate.clone();
    let plan: Arc<dyn Fn(&str) -> ReplayPlan + Send + Sync> = Arc::new(move |prompt| {
        if prompt.contains("REPLAY-BOUNDARY") {
            ReplayPlan::UsageBoundaryText {
                before: 20,
                release: held.clone(),
                after: 5,
                text: "Boundary work done.\nRESULT: DONE".into(),
            }
        } else {
            ReplayPlan::Text("ok".into())
        }
    });
    let s = setup(plan, true, true, 20, 300, 900).await;
    let steps = json!([
        { "id": "work-1", "title": "Do the work", "kind": "work", "depends_on": [] },
        { "id": "check-1", "title": "Check it", "kind": "check", "depends_on": ["work-1"] },
        { "id": "review-1", "title": "Review it", "kind": "review", "depends_on": ["work-1"] }
    ]);
    let (goal_id, lead_run) = start_goal(&s, steps).await;
    let binding = lead_binding(&s, &lead_run);
    let reply = s
        .core
        .crew_delegate_tool(
            &binding,
            &json!({
                "bot": "backend",
                "prompt": "REPLAY-BOUNDARY work on the change",
                "goal_id": goal_id,
                "step_id": "work-1",
                "reason": "Backend owns the change."
            }),
        )
        .await
        .unwrap();
    let task_id = reply["task_id"].as_str().unwrap().to_owned();
    s.core.drain_project_queues(&s.project_id).await;
    let worker = wait_until(2400, Duration::from_millis(10), || {
        worker_thread(&s, "backend")
    })
    .await
    .expect("goal worker executing");
    let (step_count_20, turns_20, budget_20) = wait_until(2400, Duration::from_millis(10), || {
        active_snapshot(&s.core, &worker).filter(|snapshot| snapshot.0 == 20)
    })
    .await
    .expect("goal worker hits 20-step turn window");
    assert_eq!(step_count_20, 20);
    assert_eq!(budget_20, 20);
    assert_eq!(effective_turns(turns_20, step_count_20), 20);
    assert_eq!(s.emitted.load(Ordering::SeqCst), 20);

    gate.notify_one();
    wait_until(2400, Duration::from_millis(10), || {
        let goal = s.core.store.crew_goal(&s.lead_id).unwrap()?;
        goal.attempts
            .iter()
            .find(|a| a.task_id == task_id && a.state == "succeeded")
            .map(|_| ())
    })
    .await
    .expect("boundary goal proof handoff still finishes");
    assert_eq!(s.emitted.load(Ordering::SeqCst), 25);
    let goal = s.core.store.crew_goal(&s.lead_id).unwrap().unwrap();
    let attempt = goal.attempts.iter().find(|a| a.task_id == task_id).unwrap();
    assert_eq!(attempt.state, "succeeded");
    assert!(
        attempt
            .evidence
            .as_deref()
            .is_some_and(|evidence| evidence.contains("RESULT: DONE"))
    );
    s.core.runs.shutdown().await;
}
