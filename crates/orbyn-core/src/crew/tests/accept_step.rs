//! Assignment acceptance is a receipt from the bound worker, never a permission grant.
use std::sync::Arc;

use orbyn_contracts::{
    CrewPlanStepRef, CrewTaskFromBrief, SessionPlan, SessionPlanStep, UpdateSessionPlan,
};
use serde_json::json;

use super::harness::{Turn, World, bind, brief, key, world};

const TOOL: &str = "crew_accept_step";

async fn listed(w: &World, token: &str) -> bool {
    let response = w
        .core
        .mcp
        .handle(
            token,
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        )
        .await
        .unwrap()
        .unwrap();
    response["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == TOOL)
}

#[tokio::test]
async fn crew_step_acceptance_is_absent_for_leads_and_ordinary_workers() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (started, error) = w.start(brief(json!({})), key()).await;
    assert!(!error);
    let task = started["task"].as_str().unwrap();
    let thread = w.worker(task);
    w.until("ordinary worker starts", |w| !w.sent_to(&thread).is_empty())
        .await;
    let run = w.core.store.thread(&thread).unwrap().active_run.unwrap().id;
    let ordinary = bind(&w.core, &thread, &run);
    for token in [&w.lead_token, &ordinary] {
        assert!(!listed(&w, token).await);
        assert!(w.raw(token, TOOL, json!({})).await.1);
    }
}

#[tokio::test]
async fn crew_step_acceptance_only_accepts_empty_arguments_on_the_bound_worker_run() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let store = &w.core.store;
    let project = store.thread(&w.lead).unwrap().project_id;
    let state = store
        .update_session_plan(
            &w.lead,
            &UpdateSessionPlan {
                expected_revision: 0,
                plan: Some(SessionPlan {
                    id: String::new(),
                    title: "Invoice export".into(),
                    markdown: "Private document".into(),
                    constraints: "Read only".into(),
                    steps: vec![SessionPlanStep {
                        id: "dates".into(),
                        title: "Check invoice dates".into(),
                        completed: false,
                        depends_on: None,
                        acceptance: None,
                        evidence: Some("Private observation".into()),
                    }],
                }),
            },
        )
        .unwrap();
    let request = CrewTaskFromBrief {
        project,
        goal: "Check invoice exports".into(),
        brief: "Review the selected date field.".into(),
        plan_step: Some(CrewPlanStepRef {
            source_thread_id: w.lead.clone(),
            plan_id: state.plan.as_ref().unwrap().id.clone(),
            revision: 1,
            step_id: "dates".into(),
        }),
        evidence: None,
        profile: None,
        ack_grants: Vec::new(),
        seen_revision: None,
    };
    let task = w
        .core
        .crew_start_from_brief(&request, "user")
        .await
        .unwrap()
        .task_id;
    let worker = w.worker(&task);
    let read = || store.session_plan_assignments(&w.lead).unwrap().remove(0);
    w.until("assignment has an engine start", |_| {
        read().started_at.is_some() && w.task(&task).state == "running"
    })
    .await;
    let run = store.thread(&worker).unwrap().active_run.unwrap().id;
    let token = bind(&w.core, &worker, &run);
    let wrong_run = bind(&w.core, &worker, "another-run");
    // Reproduce the interval after the engine starts but before the task advances.
    let db = rusqlite::Connection::open(w._dir.path().join("data/orbyn.sqlite3")).unwrap();
    db.execute("UPDATE crew_tasks SET state='routed' WHERE id=?1", [&task])
        .unwrap();
    drop(db);
    assert!(listed(&w, &token).await);
    let (early, refused) = w.call(&token, TOOL, json!({})).await;
    assert!(refused);
    assert_eq!(early["code"], "invalid_transition");
    assert!(
        early["message"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("retry")
    );
    assert!(read().accepted_at.is_none());
    for other in [&w.lead_token, &wrong_run] {
        assert!(!listed(&w, other).await);
        let (reply, denied) = w.raw(other, TOOL, json!({})).await;
        assert!(denied);
        assert!(!reply.to_lowercase().contains("retry"));
    }
    store.move_crew_task(&task, "running", None).unwrap();
    assert!(listed(&w, &token).await);
    for invalid in [
        json!({"task_id":task}),
        json!({"run_id":run}),
        json!({"accepted":true}),
        json!([]),
    ] {
        assert!(w.raw(&token, TOOL, invalid).await.1);
        assert!(read().accepted_at.is_none());
    }
    let before = w.task(&task);
    let leases = store.crew_leases(&task).unwrap();
    let (answer, failed) = w.call(&token, TOOL, json!({})).await;
    assert!(!failed, "{answer}");
    let accepted_at = read().accepted_at.unwrap();
    assert_eq!(answer, json!({"accepted_at":accepted_at}));
    assert_eq!(w.call(&token, TOOL, json!({})).await, (answer, false));
    assert_eq!(store.session_plan(&w.lead).unwrap(), state);
    assert_eq!(w.task(&task), before);
    assert_eq!(store.crew_leases(&task).unwrap(), leases);
    assert!(store.list_queue(&worker).unwrap().is_empty());
}
