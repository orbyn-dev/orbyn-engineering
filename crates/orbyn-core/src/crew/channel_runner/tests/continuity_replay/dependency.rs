//! Trace (c): two workers with a dependency; batch wakes, early release and no duplicates.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{BotSessionState, RunState};
use serde_json::json;
use tokio::sync::Notify;

use super::super::wait_until;
use super::support::{
    ReplayPlan, bot_results, consecutive_wakes, has_pending_batches, lead_binding, ledger_total,
    setup, start_goal, wake_batch_run_id, wake_prompts, worker_thread,
};
use crate::store::Admission;

// Trace (c): two-worker dependency.
#[tokio::test]
async fn two_workers_with_a_dependency_batch_wakes_release_early_and_never_duplicate() {
    let api_gate = Arc::new(Notify::new());
    let docs_gate = Arc::new(Notify::new());
    let ui_gate = Arc::new(Notify::new());
    let (api, docs, ui) = (api_gate.clone(), docs_gate.clone(), ui_gate.clone());
    let plan: Arc<dyn Fn(&str) -> ReplayPlan + Send + Sync> = Arc::new(move |prompt| {
        if prompt.contains("REPLAY-API") {
            ReplayPlan::HoldText {
                gate: api.clone(),
                text: "API contract updated.\nRESULT: DONE".into(),
            }
        } else if prompt.contains("REPLAY-DOCS") {
            ReplayPlan::HoldText {
                gate: docs.clone(),
                text: "Release docs updated.\nRESULT: DONE".into(),
            }
        } else if prompt.contains("REPLAY-UI") {
            ReplayPlan::HoldText {
                gate: ui.clone(),
                text: "UI wired to the new API.\nRESULT: DONE".into(),
            }
        } else {
            ReplayPlan::Text("ok".into())
        }
    });
    let s = setup(plan, true, true, 20, 5 * 60, 15 * 60).await;
    let steps = json!([
        { "id": "api", "title": "Change the API contract", "kind": "work", "depends_on": [] },
        { "id": "docs", "title": "Update the release docs", "kind": "work", "depends_on": [] },
        { "id": "ui", "title": "Wire the UI to the new API", "kind": "work", "depends_on": ["api"] },
        { "id": "check", "title": "Run the release checks", "kind": "check", "depends_on": ["docs", "ui"] },
        { "id": "review", "title": "Review the integrated change", "kind": "review", "depends_on": ["docs", "ui"] }
    ]);
    let (goal_id, planning_run) = start_goal(&s, steps).await;
    let planning = lead_binding(&s, &planning_run);
    let api_task = s
        .core
        .crew_delegate_tool(
            &planning,
            &json!({
                "bot": "backend",
                "prompt": "REPLAY-API change the contract",
                "goal_id": goal_id,
                "step_id": "api",
                "reason": "Backend owns the API contract."
            }),
        )
        .await
        .unwrap()["task_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let docs_task = s
        .core
        .crew_delegate_tool(
            &planning,
            &json!({
                "bot": "frontend",
                "prompt": "REPLAY-DOCS update the release docs",
                "goal_id": goal_id,
                "step_id": "docs",
                "reason": "Frontend owns the docs while waiting for the API."
            }),
        )
        .await
        .unwrap()["task_id"]
        .as_str()
        .unwrap()
        .to_owned();
    s.core.drain_project_queues(&s.project_id).await;
    let _backend_worker = wait_until(2400, Duration::from_millis(10), || {
        worker_thread(&s, "backend")
    })
    .await
    .expect("backend executing");
    let _frontend_worker = wait_until(2400, Duration::from_millis(10), || {
        worker_thread(&s, "frontend")
    })
    .await
    .expect("frontend executing");

    // The Chief's planning turn ends; the two-bot batch stays open while both run.
    s.core
        .store
        .finish_run(&planning_run, RunState::Completed, None)
        .unwrap();
    s.core.crew_parent_run_ended(&s.lead_id, &planning_run);
    // A Chief turn stays open so wake notes queue instead of auto-starting another model run.
    let held_run = s
        .core
        .store
        .admit_run(Admission {
            thread_id: &s.lead_id,
            prompt: "Chief next turn",
            actor: "user",
        })
        .unwrap();
    let held = lead_binding(&s, &held_run.id);

    // `api` settles first: it unlocks `ui`, while sibling `docs` is still running. The dependency
    // wakes the Chief early (partial release) with `api` only.
    api_gate.notify_one();
    let first_wakes = wait_until(2400, Duration::from_millis(10), || {
        (consecutive_wakes(&s.core, &s.lead_id) == 1).then(|| wake_prompts(&s.core, &s.lead_id))
    })
    .await
    .expect("early dependency wake");
    assert_eq!(first_wakes.len(), 1);
    let early_wake = first_wakes
        .iter()
        .find(|prompt| prompt.contains(&api_task))
        .unwrap_or_else(|| panic!("early wake does not carry the api task: {first_wakes:?}"));
    assert!(early_wake.contains("<crew-goal-wake"), "{early_wake}");
    assert!(early_wake.contains("count=\"1\""), "{early_wake}");
    assert!(early_wake.contains(&api_task), "{early_wake}");
    assert!(
        !early_wake.contains(&docs_task),
        "the running sibling is not delivered early"
    );
    assert!(has_pending_batches(&s.core, &s.lead_id));
    let goal = s.core.store.crew_goal(&s.lead_id).unwrap().unwrap();
    let api_attempt = goal
        .attempts
        .iter()
        .find(|a| a.task_id == api_task)
        .unwrap();
    assert_eq!(api_attempt.state, "succeeded");
    assert_eq!(
        api_attempt
            .evidence
            .as_deref()
            .map(|e| e.contains("RESULT: DONE")),
        Some(true)
    );
    let docs_attempt = goal
        .attempts
        .iter()
        .find(|a| a.task_id == docs_task)
        .unwrap();
    assert_eq!(docs_attempt.state, "running");
    let states = s.core.crew_thread_bots(&s.lead_id).unwrap().bots;
    assert_eq!(
        states
            .iter()
            .find(|bot| bot.bot_id == "backend")
            .unwrap()
            .state,
        BotSessionState::Dormant
    );
    assert_eq!(
        states
            .iter()
            .find(|bot| bot.bot_id == "frontend")
            .unwrap()
            .state,
        BotSessionState::Executing
    );
    println!(
        "TRACE_C early_wake wakes=1 count=1 tasks=api pending_batches=true sibling=docs_running"
    );

    // `docs` settles next: the remaining batch flushes as one wake with `docs` only; `api` is not
    // replayed, so each task has exactly one wake.
    docs_gate.notify_one();
    let two_wakes = wait_until(2400, Duration::from_millis(10), || {
        (consecutive_wakes(&s.core, &s.lead_id) == 2).then(|| wake_prompts(&s.core, &s.lead_id))
    })
    .await
    .expect("second wake after the sibling settled");
    assert_eq!(two_wakes.len(), 2);
    let docs_wake = two_wakes
        .iter()
        .find(|prompt| prompt.contains(&docs_task))
        .unwrap_or_else(|| panic!("second wake does not carry the docs task: {two_wakes:?}"));
    assert!(docs_wake.contains(&docs_task), "{docs_wake}");
    assert!(!docs_wake.contains(&api_task), "{docs_wake}");
    assert!(docs_wake.contains("count=\"1\""), "{docs_wake}");
    assert!(!has_pending_batches(&s.core, &s.lead_id));
    println!(
        "TRACE_C sibling_wake wakes=2 count=1 tasks=docs pending_batches=false api_not_replayed"
    );

    // Acting on the early wake, the Chief claims the now-ready dependent step `ui` for `frontend`.
    let ui_reply = s
        .core
        .crew_delegate_tool(
            &held,
            &json!({
                "bot": "frontend",
                "prompt": "REPLAY-UI wire the UI to the new API",
                "goal_id": goal_id,
                "step_id": "ui",
                "reason": "The API prerequisite passed; frontend owns the UI."
            }),
        )
        .await
        .unwrap();
    let ui_task = ui_reply["task_id"].as_str().unwrap().to_owned();
    assert_ne!(ui_task, api_task);
    assert_ne!(ui_task, docs_task);
    s.core.drain_project_queues(&s.project_id).await;
    wait_until(2400, Duration::from_millis(10), || {
        s.core
            .store
            .crew_goal(&s.lead_id)
            .unwrap()
            .and_then(|goal| {
                goal.attempts
                    .iter()
                    .find(|a| a.task_id == ui_task && a.state == "running")
                    .map(|_| ())
            })
    })
    .await
    .expect("ui attempt running");
    ui_gate.notify_one();
    wait_until(2400, Duration::from_millis(10), || {
        s.core
            .store
            .crew_goal(&s.lead_id)
            .unwrap()
            .and_then(|goal| {
                goal.attempts
                    .iter()
                    .find(|a| a.task_id == ui_task && a.state == "succeeded")
                    .map(|_| ())
            })
    })
    .await
    .expect("ui attempt succeeded");
    // While the Chief's turn is still open, the `ui` result stays in the batch (no third wake yet).
    assert_eq!(consecutive_wakes(&s.core, &s.lead_id), 2);
    assert!(has_pending_batches(&s.core, &s.lead_id));
    println!("TRACE_C ui_settled wakes=2 pending_batches=true held_until_chief_turn_ends");

    // The Chief's turn ends: the `ui` batch flushes as the third wake. The cap equals the profile's
    // turn budget at this base revision (shipped overlap).
    //
    // M2 — Order 1 compatibility: at base `max_consecutive_wakes_for_project` derives the Chief
    // ceiling from `profile.turn_budget` (wake.rs:36-43), so a 20-step bot window and a 20-wake
    // ceiling share one value. After Order 1 the ceiling comes from `chief_wake_ceiling` (new-
    // profile default 20) and this fixture's `turn_budget` is 20, so these two numeric assertions
    // stay green; a non-20 `turn_budget` would need the new field. Whichever Order 1 change lands
    // first should update this block to assert the new ceiling source (or set a non-20 budget to
    // show separation). Do not read this as a permanent contract for `cap == turn_budget`.
    let cap = s.core.max_consecutive_wakes_for_project(&s.project_id);
    assert_eq!(cap, s.turn_budget);
    assert_eq!(cap, 20);
    let transition = {
        let mut reg = s.core.crew.channel_runs.lock().unwrap();
        reg.wake
            .on_parent_run_ended(&s.lead_id, &held_run.id, RunState::Completed, cap)
    };
    assert!(transition.ready.is_some());
    s.core.enqueue_cos_wake_if_ready(&s.lead_id, transition);
    s.core
        .store
        .finish_run(&held_run.id, RunState::Completed, None)
        .unwrap();
    let three_wakes = wake_prompts(&s.core, &s.lead_id);
    assert_eq!(three_wakes.len(), 3);
    assert_eq!(consecutive_wakes(&s.core, &s.lead_id), 3);
    assert!(!has_pending_batches(&s.core, &s.lead_id));
    let ui_wake = three_wakes
        .iter()
        .find(|prompt| prompt.contains(&ui_task))
        .unwrap_or_else(|| panic!("third wake does not carry the ui task: {three_wakes:?}"));
    assert!(ui_wake.contains(&ui_task), "{ui_wake}");
    assert!(ui_wake.contains("count=\"1\""), "{ui_wake}");
    // Two Chief batches: the planning run delegated api+docs (two wakes, one early and one
    // sibling flush), and the held run delegated the dependent ui (one wake).
    assert_eq!(wake_batch_run_id(early_wake), planning_run);
    assert_eq!(wake_batch_run_id(docs_wake), planning_run);
    assert_eq!(wake_batch_run_id(ui_wake), held_run.id);
    assert_ne!(planning_run, held_run.id);
    let batches = three_wakes
        .iter()
        .filter(|prompt| wake_batch_run_id(prompt) == planning_run)
        .count();
    assert_eq!(batches, 2, "planning batch releases two wakes");
    for task in [&api_task, &docs_task, &ui_task] {
        assert_eq!(
            three_wakes
                .iter()
                .filter(|prompt| prompt.contains(task.as_str()))
                .count(),
            1,
            "task {task} must be delivered by exactly one wake"
        );
    }
    assert!(
        three_wakes.iter().all(|prompt| prompt.contains(&goal_id)),
        "each wake names its goal"
    );
    let goal = s.core.store.crew_goal(&s.lead_id).unwrap().unwrap();
    assert_eq!(goal.state, "active");
    assert_eq!(goal.attempts.len(), 3);
    for attempt in &goal.attempts {
        assert_eq!(attempt.state, "succeeded", "{attempt:?}");
        assert!(attempt.writer_head.is_none());
        assert!(
            attempt
                .evidence
                .as_deref()
                .is_some_and(|e| e.contains("RESULT: DONE")),
            "goal attempt keeps its recorded worker evidence: {attempt:?}"
        );
        assert!(
            attempt
                .evidence
                .as_deref()
                .is_none_or(|e| !e.contains("Verified HEAD")),
            "work-only steps carry no verification receipt"
        );
    }
    assert!(
        goal.attempts
            .iter()
            .all(|attempt| attempt.step_id != "check" && attempt.step_id != "review"),
        "check/review verification steps were not dispatched in this work-only replay"
    );
    let results = bot_results(&s.core, &s.lead_id);
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(results.iter().all(|result| result["status"] == "Done"));
    assert!(results.iter().all(|result| result["error"].is_null()));
    let states = s.core.crew_thread_bots(&s.lead_id).unwrap().bots;
    assert!(
        states
            .iter()
            .all(|bot| bot.state == BotSessionState::Dormant)
    );
    assert!(states.iter().all(|bot| bot.status_label == "Done"));
    let worker_runs = s
        .runs
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, _, prompt)| {
            prompt.contains("REPLAY-API")
                || prompt.contains("REPLAY-DOCS")
                || prompt.contains("REPLAY-UI")
        })
        .count();
    assert_eq!(
        worker_runs, 3,
        "one run per delegated task, no duplicate dispatch"
    );
    // These replay turns emit no usage events (`ReplayPlan::HoldText` sends text only), so the
    // request ledger must be empty for the whole fixture.
    let ledger_rows = ledger_total(&s.core);
    assert_eq!(ledger_rows, 0, "no usage events in trace (c)");
    println!(
        "TRACE_C final wakes=3 cap=20(equals turn_budget at base; Order-1 ceiling is chief_wake_ceiling) batches=2 ledger_rows=0 pending_batches=false duplicates=0 attempts=3 all_succeeded verified_head_receipts=0 stop_causes=none"
    );
    s.core.runs.shutdown().await;
}
