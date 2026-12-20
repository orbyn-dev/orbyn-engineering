use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_harness::{StepReceiptKey, StepReceiptState};
use serde_json::json;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::tests::{
    CancellableWorker, CountingExecutor, base_policy, job_status, proposal, setup_store,
    unwrap_delegated,
};
use super::*;
use crate::agents::driver::harness::receipts::StepReceiptCoordinator;

struct PanickingExecutor;

#[async_trait]
impl CrewWorkerExecutor for PanickingExecutor {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        if ctx.proposal.task_id == "task-panic" {
            panic!("simulated worker panic");
        }
        CrewJobOutcome::Completed {
            observed_revision: "sha-ok".into(),
            verified_result: "ok".into(),
            spend_usd: 0.5,
        }
    }
}

#[tokio::test]
async fn worker_panic_settles_without_deadlock_and_finalizes_failed_receipt() {
    let (_dir, _db_path, store, run_id) = setup_store();
    let receipts = StepReceiptCoordinator::new(Arc::clone(&store));

    let p_panic = proposal("task-panic", "builder", &["crates/a"]);
    let mut p_dep = proposal("task-dep", "reviewer", &[]);
    p_dep.depends_on = vec!["task-panic".into()];

    let report = unwrap_delegated(
        tokio::time::timeout(
            Duration::from_secs(5),
            CrewDelegationCoordinator::new(base_policy())
                .with_receipts(receipts.clone())
                .execute(
                    &run_id,
                    vec![p_panic, p_dep],
                    Arc::new(PanickingExecutor),
                    CancellationToken::new(),
                ),
        )
        .await
        .expect("worker panic must never deadlock coordinator")
        .unwrap(),
    );

    assert_eq!(
        job_status(&report, "task-panic"),
        &CrewJobStatus::Failed("worker panicked".into())
    );
    assert_eq!(
        job_status(&report, "task-dep"),
        &CrewJobStatus::BlockedByDependency("task-panic".into())
    );
    assert!(report.unresolved_tasks.contains(&"task-panic".to_owned()));
    assert!(report.unresolved_tasks.contains(&"task-dep".to_owned()));

    let stored = receipts.list_receipts(&run_id).unwrap();
    let panic_row = stored
        .iter()
        .find(|r| r.key.call_id == "task-panic")
        .unwrap();
    assert_eq!(panic_row.state, StepReceiptState::Failed);
}

struct FailingTaskAExecutor;

#[async_trait]
impl CrewWorkerExecutor for FailingTaskAExecutor {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        if ctx.proposal.task_id == "task-a" {
            return CrewJobOutcome::Failed("compile failed".into());
        }
        CrewJobOutcome::Completed {
            observed_revision: "sha-ok".into(),
            verified_result: "ok".into(),
            spend_usd: 0.5,
        }
    }
}

#[tokio::test]
async fn reverse_ordered_multi_hop_dependency_failure_does_not_deadlock() {
    let mut task_c = proposal("task-c", "reviewer", &[]);
    task_c.depends_on = vec!["task-b".into()];
    let mut task_b = proposal("task-b", "builder", &["crates/b"]);
    task_b.depends_on = vec!["task-a".into()];
    let task_a = proposal("task-a", "builder", &["crates/a"]);

    let report = unwrap_delegated(
        tokio::time::timeout(
            Duration::from_secs(5),
            CrewDelegationCoordinator::new(base_policy()).execute(
                "run-reverse-chain",
                vec![task_c, task_b, task_a],
                Arc::new(FailingTaskAExecutor),
                CancellationToken::new(),
            ),
        )
        .await
        .expect("reverse-ordered blocked dependents must settle without deadlock")
        .unwrap(),
    );

    assert_eq!(
        job_status(&report, "task-a"),
        &CrewJobStatus::Failed("compile failed".into())
    );
    assert_eq!(
        job_status(&report, "task-b"),
        &CrewJobStatus::BlockedByDependency("task-a".into())
    );
    assert_eq!(
        job_status(&report, "task-c"),
        &CrewJobStatus::BlockedByDependency("task-b".into())
    );
    assert_eq!(report.workers_spawned, 1);
}

#[tokio::test]
async fn zero_max_concurrent_workers_fails_closed() {
    let mut policy = base_policy();
    policy.max_concurrent_workers = 0;
    let calls = Arc::new(AtomicUsize::new(0));
    let exec = Arc::new(CountingExecutor {
        calls: Arc::clone(&calls),
    });

    let err = CrewDelegationCoordinator::new(policy)
        .execute(
            "run-zero-workers",
            vec![proposal("task-a", "builder", &["crates/a"])],
            exec,
            CancellationToken::new(),
        )
        .await
        .unwrap_err();

    assert_eq!(err, CrewDelegationError::InvalidConcurrencyLimit);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn mid_flight_access_revocation_cancels_active_worker_and_records_denied_receipt() {
    let (_dir, _db_path, store, run_id) = setup_store();
    let receipts = StepReceiptCoordinator::new(Arc::clone(&store));
    let started = Arc::new(Notify::new());
    let cancelled_observed = Arc::new(AtomicUsize::new(0));
    let exec = Arc::new(CancellableWorker {
        started: Arc::clone(&started),
        cancelled_observed: Arc::clone(&cancelled_observed),
    });

    let revocation = AccessRevocationHandle::new();
    let trigger_revoke = revocation.clone();
    let wait_started = Arc::clone(&started);
    tokio::spawn(async move {
        wait_started.notified().await;
        trigger_revoke.revoke();
    });

    let task_a = proposal("task-a", "builder", &["crates/a"]);
    let mut task_b = proposal("task-b", "builder", &["crates/b"]);
    task_b.depends_on = vec!["task-a".into()];

    let report = unwrap_delegated(
        tokio::time::timeout(
            Duration::from_secs(5),
            CrewDelegationCoordinator::new(base_policy())
                .with_receipts(receipts.clone())
                .with_revocation(revocation)
                .execute(
                    &run_id,
                    vec![task_a, task_b],
                    exec,
                    CancellationToken::new(),
                ),
        )
        .await
        .expect("mid-flight revocation must settle cleanly")
        .unwrap(),
    );

    assert_eq!(cancelled_observed.load(Ordering::SeqCst), 1);
    assert_eq!(job_status(&report, "task-a"), &CrewJobStatus::AccessRevoked);
    assert_eq!(job_status(&report, "task-b"), &CrewJobStatus::AccessRevoked);

    let stored = receipts.list_receipts(&run_id).unwrap();
    let row_a = stored.iter().find(|r| r.key.call_id == "task-a").unwrap();
    assert_eq!(row_a.state, StepReceiptState::Denied);
}

struct OverspendingExecutor;

#[async_trait]
impl CrewWorkerExecutor for OverspendingExecutor {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        CrewJobOutcome::Completed {
            observed_revision: format!("sha-{}", ctx.proposal.task_id),
            verified_result: "ok".into(),
            spend_usd: 15.0,
        }
    }
}

#[tokio::test]
async fn runtime_spend_overrun_stops_dispatching_remaining_pending_workers() {
    let task_a = proposal("task-a", "builder", &["crates/a"]);
    let mut task_b = proposal("task-b", "builder", &["crates/b"]);
    task_b.depends_on = vec!["task-a".into()];

    let report = unwrap_delegated(
        CrewDelegationCoordinator::new(base_policy())
            .execute(
                "run-runtime-spend",
                vec![task_a, task_b],
                Arc::new(OverspendingExecutor),
                CancellationToken::new(),
            )
            .await
            .unwrap(),
    );

    assert_eq!(report.workers_spawned, 1);
    assert_eq!(job_status(&report, "task-a"), &CrewJobStatus::Completed);
    assert_eq!(
        job_status(&report, "task-b"),
        &CrewJobStatus::Failed("runtime cost ceiling exceeded".into())
    );
    assert!(report.unresolved_tasks.contains(&"task-b".to_owned()));
}

#[tokio::test]
async fn reconcile_ignores_non_crew_delegate_tool_receipts() {
    let (_dir, _db_path, store, run_id) = setup_store();
    let receipts = StepReceiptCoordinator::new(Arc::clone(&store));

    // Record an unrelated tool receipt whose call_id collides with a task_id.
    let unrelated_key = StepReceiptKey {
        run_id: run_id.clone(),
        step_index: 99,
        call_id: "task-a".into(),
    };
    let rec = receipts
        .persist_intent(
            unrelated_key.clone(),
            "write_file",
            &json!({"path": "foo.rs"}),
            1,
            None,
        )
        .unwrap();
    receipts
        .mark_dispatched(&unrelated_key, &rec.request_digest)
        .unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let exec = Arc::new(CountingExecutor {
        calls: Arc::clone(&calls),
    });

    let report = unwrap_delegated(
        CrewDelegationCoordinator::new(base_policy())
            .with_receipts(receipts)
            .execute(
                &run_id,
                vec![proposal("task-a", "builder", &["crates/a"])],
                exec,
                CancellationToken::new(),
            )
            .await
            .unwrap(),
    );

    // Because the prior receipt had tool_name "write_file" (not "crew_delegate"),
    // task-a must execute normally rather than being held as Unknown.
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(job_status(&report, "task-a"), &CrewJobStatus::Completed);
}
