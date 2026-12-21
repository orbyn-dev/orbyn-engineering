//! Producer contract tests for #4434 (Shared Worker Event Contracts & Recovery):
//! 1. Two overlapping workers with real `started_at`/`ended_at` intervals and distinct workspace leases.
//! 2. One serialized conflict (`depends_on` / `blocked_by` waiting on an upstream writer).
//! 3. One worker with unknown/missing timestamps (`started_at: None`, `ended_at: None`) — never fabricated.
//! 4. Reconnect recovery (`revision` / `seq` advance monotonically and idempotent re-reads match).

use orbyn_contracts::{
    AgUiEvent, CrewGoalAttempt, CrewGoalPlan, CrewGoalStep, SessionWorkspaceMode, Worktree,
};
use serde_json::json;

use super::super::replay::{arc, lighthouse};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::support::harness::{Turn, World, brief, key};

fn canonical_plan() -> CrewGoalPlan {
    CrewGoalPlan {
        objective: "Ship parallel worker contracts cleanly".into(),
        acceptance: "Overlapping workers, serialized conflict, and unknown timestamps stay honest"
            .into(),
        delivery: "patch".into(),
        steps: vec![
            CrewGoalStep {
                id: "step-a".into(),
                title: "Build contract types".into(),
                kind: "work".into(),
                depends_on: Vec::new(),
                ..Default::default()
            },
            CrewGoalStep {
                id: "step-b".into(),
                title: "Build projection layer".into(),
                kind: "work".into(),
                depends_on: Vec::new(),
                ..Default::default()
            },
            CrewGoalStep {
                id: "step-c".into(),
                title: "Run serialized conflict step".into(),
                kind: "work".into(),
                depends_on: vec!["step-a".into()],
                ..Default::default()
            },
            CrewGoalStep {
                id: "step-u".into(),
                title: "Queued worker without timestamps".into(),
                kind: "work".into(),
                depends_on: Vec::new(),
                ..Default::default()
            },
            CrewGoalStep {
                id: "step-check".into(),
                title: "Run acceptance checks".into(),
                kind: "check".into(),
                depends_on: vec![
                    "step-a".into(),
                    "step-b".into(),
                    "step-c".into(),
                    "step-u".into(),
                ],
                ..Default::default()
            },
            CrewGoalStep {
                id: "step-review".into(),
                title: "Independent review".into(),
                kind: "review".into(),
                depends_on: vec![
                    "step-a".into(),
                    "step-b".into(),
                    "step-c".into(),
                    "step-u".into(),
                ],
                ..Default::default()
            },
        ],
    }
}

fn create_worker_thread(w: &World, title: &str, worktree: Option<Worktree>) -> String {
    let parent = w.core.store.thread(&w.lead).unwrap();
    w.core
        .store
        .create_thread(crate::store::NewThread {
            project_id: parent.project_id,
            title: title.to_owned(),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd,
            worktree,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap()
        .id
}

fn link_task_worker(
    w: &World,
    member: &str,
    worker_thread_id: &str,
    checkout: Option<&str>,
) -> String {
    let s = crate::crew::tests::fake::stamper();
    let draft = s
        .brief(&brief(
            json!({ "outcome": format!("Own work for {member}") }),
        ))
        .unwrap();
    let answer_key = s.answer_key(&key(), &draft.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&draft, &answer_key, &crate::util::new_id())
        .unwrap();
    w.core
        .store
        .add_crew_run(&task.id, &w.lead, member)
        .unwrap();
    w.core
        .store
        .set_crew_worker(&task.id, worker_thread_id, checkout.unwrap_or(""), None)
        .unwrap();
    task.id
}

#[tokio::test]
async fn canonical_worker_event_contract_preserves_overlap_conflict_unknown_timing_and_recovery() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    w.core
        .store
        .create_crew_goal(&w.lead, canonical_plan(), None)
        .unwrap();

    // 1. Two overlapping workers with distinct isolated code workspace leases.
    let worker_a = create_worker_thread(
        &w,
        "worker-builder-a",
        Some(Worktree {
            path: "/tmp/wt/crew-builder-a".into(),
            branch: "crew-builder-a".into(),
            base: "main".into(),
        }),
    );
    let worker_b = create_worker_thread(
        &w,
        "worker-builder-b",
        Some(Worktree {
            path: "/tmp/wt/crew-builder-b".into(),
            branch: "crew-builder-b".into(),
            base: "main".into(),
        }),
    );
    let task_a = link_task_worker(&w, "builder-a", &worker_a, Some("/tmp/wt/crew-builder-a"));
    let task_b = link_task_worker(&w, "builder-b", &worker_b, Some("/tmp/wt/crew-builder-b"));

    // 3. One worker with unknown/missing timestamps and no worktree lease.
    let worker_u = create_worker_thread(&w, "worker-builder-u", None);
    let task_u = link_task_worker(&w, "builder-u", &worker_u, None);

    w.core
        .store
        .mutate_latest_crew_goal(&w.lead, |goal| {
            goal.attempts = vec![
                CrewGoalAttempt {
                    task_id: task_a.clone(),
                    step_id: "step-a".into(),
                    attempt_number: Some(1),
                    bot_id: "builder-a".into(),
                    bot_name: "Builder A".into(),
                    reason: "Implement contract types".into(),
                    wait_reason: None,
                    provider: Some("alpha".into()),
                    model: Some("alpha-1".into()),
                    effort: None,
                    state: "running".into(),
                    queued_at: "2026-12-21T10:00:00Z".into(),
                    started_at: Some("2026-12-21T10:00:10Z".into()),
                    ended_at: Some("2026-12-21T10:02:10Z".into()),
                    evidence: None,
                    superseded_at: None,
                    writer_head: None,
                },
                CrewGoalAttempt {
                    task_id: task_b.clone(),
                    step_id: "step-b".into(),
                    attempt_number: Some(1),
                    bot_id: "builder-b".into(),
                    bot_name: "Builder B".into(),
                    reason: "Implement projection".into(),
                    wait_reason: None,
                    provider: Some("alpha".into()),
                    model: Some("alpha-1".into()),
                    effort: None,
                    state: "running".into(),
                    queued_at: "2026-12-21T10:00:30Z".into(),
                    started_at: Some("2026-12-21T10:01:00Z".into()),
                    ended_at: Some("2026-12-21T10:03:00Z".into()),
                    evidence: None,
                    superseded_at: None,
                    writer_head: None,
                },
                CrewGoalAttempt {
                    task_id: task_u.clone(),
                    step_id: "step-u".into(),
                    attempt_number: Some(1),
                    bot_id: "builder-u".into(),
                    bot_name: "Builder U".into(),
                    reason: "Awaiting timestamps".into(),
                    wait_reason: None,
                    provider: Some("alpha".into()),
                    model: Some("alpha-1".into()),
                    effort: None,
                    state: "running".into(),
                    queued_at: "2026-12-21T10:00:45Z".into(),
                    started_at: None,
                    ended_at: None,
                    evidence: None,
                    superseded_at: None,
                    writer_head: None,
                },
            ];
            Ok(true)
        })
        .unwrap();

    let view1 = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert!(view1.revision.is_some(), "revision must be populated");

    // Verify overlapping workers + distinct workspace leases.
    let wa = view1
        .workers
        .iter()
        .find(|worker| worker.bot_id == "builder-a")
        .expect("builder-a worker");
    let wb = view1
        .workers
        .iter()
        .find(|worker| worker.bot_id == "builder-b")
        .expect("builder-b worker");
    assert_eq!(wa.attempt_number, Some(1));
    assert_eq!(wa.started_at.as_deref(), Some("2026-12-21T10:00:10Z"));
    assert_eq!(wa.ended_at.as_deref(), Some("2026-12-21T10:02:10Z"));
    assert_eq!(wb.attempt_number, Some(1));
    assert_eq!(wb.started_at.as_deref(), Some("2026-12-21T10:01:00Z"));
    assert_eq!(wb.ended_at.as_deref(), Some("2026-12-21T10:03:00Z"));

    let lease_a = wa.workspace.as_ref().expect("builder-a workspace lease");
    let lease_b = wb.workspace.as_ref().expect("builder-b workspace lease");
    assert_eq!(lease_a.mode, SessionWorkspaceMode::Code);
    assert_eq!(lease_b.mode, SessionWorkspaceMode::Code);
    assert_ne!(lease_a.workspace_id, lease_b.workspace_id);
    assert_eq!(lease_a.checkout.as_deref(), Some("/tmp/wt/crew-builder-a"));
    assert_eq!(lease_b.checkout.as_deref(), Some("/tmp/wt/crew-builder-b"));
    assert_eq!(lease_a.generation, 1);
    assert_eq!(lease_b.generation, 1);

    // Verify serialized conflict on step-c waiting on step-a.
    let step_c = view1
        .shared_tasks
        .iter()
        .find(|task| task.id == "step-c")
        .expect("step-c task");
    assert_eq!(step_c.state, "blocked");
    assert_eq!(step_c.depends_on, vec!["step-a"]);
    assert_eq!(step_c.blocked_by, vec!["step-a"]);

    // Verify SessionAttempt carries 1-based attempt_number and queued_at.
    let step_a = view1
        .shared_tasks
        .iter()
        .find(|task| task.id == "step-a")
        .expect("step-a task");
    assert_eq!(step_a.attempts.len(), 1);
    assert_eq!(step_a.attempts[0].attempt_number, Some(1));
    assert_eq!(
        step_a.attempts[0].queued_at.as_deref(),
        Some("2026-12-21T10:00:00Z")
    );

    // Verify unknown/missing timestamps stay None and are never fabricated.
    let wu = view1
        .workers
        .iter()
        .find(|worker| worker.bot_id == "builder-u")
        .expect("builder-u worker");
    assert_eq!(wu.started_at, None, "missing started_at must stay None");
    assert_eq!(wu.ended_at, None, "missing ended_at must stay None");
    assert_eq!(wu.elapsed_secs, None, "missing elapsed_secs must stay None");
    assert_eq!(
        wu.workspace, None,
        "absent worktree must not fabricate lease"
    );
    let step_u = view1
        .shared_tasks
        .iter()
        .find(|task| task.id == "step-u")
        .expect("step-u task");
    assert_eq!(step_u.attempts[0].started_at, None);
    assert_eq!(step_u.attempts[0].ended_at, None);
    assert_eq!(step_u.attempts[0].attempt_number, Some(1));
    assert_eq!(
        step_u.attempts[0].queued_at.as_deref(),
        Some("2026-12-21T10:00:45Z")
    );

    // 4. Reconnect recovery: idempotent re-read matches exact revision and state.
    let view1_again = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(view1_again.revision, view1.revision);
    assert_eq!(view1_again.workers, view1.workers);
    assert_eq!(view1_again.shared_tasks, view1.shared_tasks);

    // Channel snapshot seq starts at 0 before emissions, then advances monotonically on notify.
    let snap0 = w.core.crew_thread_channel_snapshot(&w.lead).unwrap();
    assert_eq!(snap0.seq, Some(0));
    let mut rx = w.core.crew_subscribe_thread_channel().unwrap();
    w.core.crew.channels.notify_goal(&w.lead);
    let ev1 = rx.recv().await.unwrap();
    assert_eq!(ev1.seq, Some(1));
    let snap1 = w.core.crew_thread_channel_snapshot(&w.lead).unwrap();
    assert_eq!(snap1.seq, Some(1));

    // Appending a real thread event advances ThreadSessionView::revision monotonically.
    w.core
        .store
        .append_thread_event(
            &worker_a,
            &AgUiEvent::RunStarted {
                thread_id: worker_a.clone(),
                run_id: "run-1".into(),
            },
        )
        .unwrap();
    let view2 = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert!(
        view2.revision > view1.revision,
        "revision must advance monotonically: {:?} -> {:?}",
        view1.revision,
        view2.revision
    );
}
