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
            json!({ "outcome": format!("Own work for {member} ({})", crate::util::new_id()) }),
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

#[allow(clippy::too_many_arguments)]
fn make_attempt(
    task_id: &str,
    step_id: &str,
    attempt_number: u32,
    bot_id: &str,
    bot_name: &str,
    state: &str,
    queued_at: &str,
    started_at: Option<&str>,
    ended_at: Option<&str>,
) -> CrewGoalAttempt {
    CrewGoalAttempt {
        task_id: task_id.into(),
        step_id: step_id.into(),
        attempt_number: Some(attempt_number),
        bot_id: bot_id.into(),
        bot_name: bot_name.into(),
        reason: format!("Work for {step_id}"),
        wait_reason: None,
        provider: Some("alpha".into()),
        model: Some("alpha-1".into()),
        effort: None,
        state: state.into(),
        queued_at: queued_at.into(),
        started_at: started_at.map(str::to_owned),
        ended_at: ended_at.map(str::to_owned),
        evidence: (state == "succeeded").then(|| format!("Verified {step_id}")),
        superseded_at: None,
        writer_head: None,
    }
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
                make_attempt(
                    &task_a,
                    "step-a",
                    1,
                    "builder-a",
                    "Builder A",
                    "succeeded",
                    "2026-12-21T10:00:00Z",
                    Some("2026-12-21T10:00:10Z"),
                    Some("2026-12-21T10:02:10Z"),
                ),
                make_attempt(
                    &task_b,
                    "step-b",
                    1,
                    "builder-b",
                    "Builder B",
                    "succeeded",
                    "2026-12-21T10:00:30Z",
                    Some("2026-12-21T10:01:00Z"),
                    Some("2026-12-21T10:03:00Z"),
                ),
                make_attempt(
                    &task_u,
                    "step-u",
                    1,
                    "builder-u",
                    "Builder U",
                    "running",
                    "2026-12-21T10:00:45Z",
                    None,
                    None,
                ),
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

    // Verify serialized conflict on step-c waiting on step-a (step-c depends on step-a;
    // when step-a is still running or superseded, step-c is blocked; here step-a succeeded so
    // check step-check which waits on unfinished step-c and step-u).
    let step_check = view1
        .shared_tasks
        .iter()
        .find(|task| task.id == "step-check")
        .expect("step-check task");
    assert_eq!(step_check.state, "blocked");
    assert!(step_check.blocked_by.contains(&"step-c".to_owned()));
    assert!(step_check.blocked_by.contains(&"step-u".to_owned()));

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

#[tokio::test]
async fn retry_on_reused_worker_thread_selects_latest_attempt_and_shared_cwd_has_no_workspace_lease()
 {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let parent_cwd = w.core.store.thread(&w.lead).unwrap().cwd;
    w.core
        .store
        .create_crew_goal(&w.lead, canonical_plan(), None)
        .unwrap();

    // Reused persistent channel worker thread (`Crew @builder-a`): attempt 1 owns the
    // historical crew_run row on `reused_worker`, while attempt 2 is the active retry.
    let reused_worker = create_worker_thread(
        &w,
        "Crew @builder-a",
        Some(Worktree {
            path: "/tmp/wt/crew-builder-a".into(),
            branch: "crew-builder-a".into(),
            base: "main".into(),
        }),
    );
    let task_a1 = link_task_worker(
        &w,
        "builder-a",
        &reused_worker,
        Some("/tmp/wt/crew-builder-a"),
    );
    let task_a2 = crate::util::new_id();

    // Non-isolated worker pointing at the shared parent checkout: must NOT project a workspace lease.
    let shared_worker = create_worker_thread(&w, "worker-shared", None);
    let task_shared = link_task_worker(&w, "builder-b", &shared_worker, Some(&parent_cwd));

    w.core
        .store
        .mutate_latest_crew_goal(&w.lead, |goal| {
            let mut failed = make_attempt(
                &task_a1,
                "step-a",
                1,
                "builder-a",
                "Builder A",
                "failed",
                "2026-12-21T10:00:00Z",
                Some("2026-12-21T10:00:10Z"),
                Some("2026-12-21T10:00:40Z"),
            );
            failed.superseded_at = Some("2026-12-21T10:00:45Z".into());
            goal.attempts = vec![
                failed,
                make_attempt(
                    &task_a2,
                    "step-a",
                    2,
                    "builder-a",
                    "Builder A",
                    "running",
                    "2026-12-21T10:01:00Z",
                    Some("2026-12-21T10:01:05Z"),
                    None,
                ),
                make_attempt(
                    &task_shared,
                    "step-b",
                    1,
                    "builder-b",
                    "Builder B",
                    "running",
                    "2026-12-21T10:01:10Z",
                    Some("2026-12-21T10:01:15Z"),
                    None,
                ),
            ];
            Ok(true)
        })
        .unwrap();

    let view1 = w.core.crew_thread_session(&w.lead).await.unwrap();
    let wa = view1
        .workers
        .iter()
        .find(|worker| worker.bot_id == "builder-a")
        .expect("builder-a worker");
    assert_eq!(wa.task_id.as_deref(), Some(task_a2.as_str()));
    assert_eq!(wa.attempt_number, Some(2));
    assert_eq!(wa.started_at.as_deref(), Some("2026-12-21T10:01:05Z"));
    assert_eq!(wa.ended_at, None);
    let lease = wa.workspace.as_ref().expect("builder-a workspace lease");
    assert_eq!(lease.generation, 2);

    let wb = view1
        .workers
        .iter()
        .find(|worker| worker.bot_id == "builder-b")
        .expect("builder-b worker");
    assert_eq!(
        wb.workspace, None,
        "shared parent checkout must not be projected as an isolated workspace lease"
    );

    // Mutating goal state (goal::mark) with no new thread events still advances revision monotonically.
    w.core
        .store
        .mutate_latest_crew_goal(&w.lead, |goal| {
            orbyn_crew::goal::mark(goal, &task_a2, "succeeded", Some("all checks ok"))
        })
        .unwrap();
    let view2 = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert!(
        view2.revision > view1.revision,
        "goal::mark must advance revision monotonically: {:?} -> {:?}",
        view1.revision,
        view2.revision
    );
}
