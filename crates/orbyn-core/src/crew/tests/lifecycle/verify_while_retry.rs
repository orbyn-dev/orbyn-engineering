//! Shared Crew tasks verify independently: one task's verification claim and result do not
//! wait for, block, or get released by another task's retry.

use serde_json::json;

use crate::crew::tests::fake::stamper;
use crate::crew::tests::lifecycle::could_not_start::refused_after_routing;
use crate::crew::tests::review::support::{arc, crew};
use crate::crew::tests::support::harness::{Turn, World, brief};

/// A task with one durable attempt in `verifying`: its own checks have not run yet.
async fn verifying_task(w: &World, label: &str) -> String {
    let s = stamper();
    let draft = brief(json!({ "outcome": format!("Work {label}."), "files": [] }));
    let brief = s.brief(&draft).unwrap();
    let failing = json!({
        "checks": [{ "id": "chk-run", "kind": "command", "params": { "run": "exit 3" },
                     "proves": "It exits 0." }],
        "protected_paths": []
    });
    let key = s.answer_key(&failing, &brief.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&brief, &key, &crate::util::new_id())
        .unwrap();
    // Each task owns its own worker thread; one thread cannot be bound to two runs.
    let parent = w.core.store.thread(&w.lead).unwrap();
    let worker = w
        .core
        .store
        .create_thread(crate::store::NewThread {
            project_id: parent.project_id.clone(),
            title: format!("worker-{label}"),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap()
        .id;
    w.core
        .store
        .add_crew_run(&task.id, &w.lead, &format!("worker-{label}"))
        .unwrap();
    w.core
        .store
        .set_crew_worker(&task.id, &worker, &parent.cwd, None)
        .unwrap();
    for step in ["routed", "running"] {
        w.core.store.move_crew_task(&task.id, step, None).unwrap();
    }
    w.core
        .store
        .begin_crew_verification(&task.id, "run-x", None)
        .unwrap();
    task.id
}

#[tokio::test]
async fn verification_claims_are_per_task_and_survive_another_tasks_retry() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let a = verifying_task(&w, "a").await;
    let b = verifying_task(&w, "b").await;

    // Both tasks can claim their own verification at once: there is no crew-wide lock.
    assert!(w.core.store.claim_crew_verification(&a).unwrap());
    assert!(
        w.core.store.claim_crew_verification(&b).unwrap(),
        "a second task's verification claim is not blocked by the first"
    );

    // Retrying B cancels B and asks the lead to start it again; A's claim is untouched.
    let retried = w.core.crew_reassign(&b, "beta", "user").await.unwrap();
    assert_eq!(retried.task, b);
    assert!(retried.lead_told);
    assert_eq!(w.task(&b).state, "cancelled");
    assert_eq!(w.task(&a).state, "verifying");
    assert!(
        w.core
            .store
            .crew_run(&a)
            .unwrap()
            .unwrap()
            .verifying_since
            .is_some(),
        "A still owns its verification claim after B's retry"
    );
    assert!(
        !w.core.store.claim_crew_verification(&a).unwrap(),
        "B's retry neither stole nor released A's claim"
    );
}

#[tokio::test]
async fn a_verifies_on_its_own_checks_while_another_task_is_retried() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let a = verifying_task(&w, "a").await;
    let b = refused_after_routing(&w, "Could not start; retry.").await;

    let ((), retried) = tokio::join!(
        w.core.verify_crew_task(&a),
        w.core.crew_reassign(&b, "beta", "user")
    );
    let retried = retried.unwrap();
    assert_eq!(retried.task, b);
    assert_eq!(w.task(&b).state, "cancelled");
    w.until("B's retry asks the lead to start it again", |w| {
        w.sent_to(&w.lead)
            .iter()
            .any(|prompt| prompt.contains(&b) && prompt.contains("crew_start"))
    })
    .await;

    // A's verification ran to its own result while B was retried.
    let run = w.core.store.crew_run(&a).unwrap().unwrap();
    assert_eq!(run.failures, 1, "A's own failing check was counted once");
    assert!(run.verifying_since.is_none(), "A released its own claim");
    assert_ne!(w.task(&a).state, "verifying", "A settled on its own result");
    assert_eq!(w.core.store.crew_evidence(&a).unwrap().len(), 1);
    assert!(
        w.core
            .store
            .crew_run(&b)
            .unwrap()
            .unwrap()
            .verifying_since
            .is_none(),
        "the retried task did not inherit A's verification claim"
    );
}
