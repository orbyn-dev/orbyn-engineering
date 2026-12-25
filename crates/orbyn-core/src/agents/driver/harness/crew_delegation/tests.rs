use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_harness::{StepReceiptKey, StepReceiptState};
use orbyn_store::{Admission, NewProject, NewThread, Store};
use orbyn_util::testing::TempDir;
use serde_json::json;
use tokio::sync::{Barrier, Mutex, Notify};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::agents::driver::harness::receipts::StepReceiptCoordinator;

pub(super) fn base_policy() -> CrewDelegationPolicy {
    CrewDelegationPolicy {
        max_concurrent_workers: 4,
        allowed_presets: BTreeSet::from(["builder".to_owned(), "reviewer".to_owned()]),
        allowed_repo_paths: vec!["crates/a".to_owned(), "crates/b".to_owned()],
        max_total_cost_usd: 10.0,
        max_depth: 1,
    }
}

pub(super) fn proposal(task_id: &str, preset: &str, paths: &[&str]) -> CrewJobProposal {
    CrewJobProposal {
        task_id: task_id.to_owned(),
        owner_preset: preset.to_owned(),
        branch: format!("feat/{task_id}"),
        allowed_write_paths: paths.iter().map(|s| (*s).to_owned()).collect(),
        depends_on: Vec::new(),
        expected_revisions: BTreeMap::new(),
        estimated_cost_usd: 1.0,
        is_trivial: false,
        depth: 0,
    }
}

pub(super) fn unwrap_delegated(plan: DelegationPlan) -> CrewDelegationReport {
    match plan {
        DelegationPlan::Delegated(report) => report,
        other => panic!("expected Delegated plan, got {other:?}"),
    }
}

pub(super) fn job_status<'a>(report: &'a CrewDelegationReport, task_id: &str) -> &'a CrewJobStatus {
    &report
        .jobs
        .iter()
        .find(|j| j.task_id == task_id)
        .unwrap()
        .status
}

pub(super) fn setup_store() -> (TempDir, std::path::PathBuf, Arc<Store>, String) {
    let dir = TempDir::new();
    let db_path = dir.path().join("orbyn.sqlite3");
    let store = Arc::new(Store::open(&db_path, "epoch-1").unwrap());
    let project = store
        .add_project(NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "crew-delegation".into(),
            engine: "codex".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "delegate",
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    (dir, db_path, store, run.id)
}

pub(super) struct CountingExecutor {
    pub(super) calls: Arc<AtomicUsize>,
}

#[async_trait]
impl CrewWorkerExecutor for CountingExecutor {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        self.calls.fetch_add(1, Ordering::SeqCst);
        CrewJobOutcome::Completed {
            observed_revision: format!("rev-{}", ctx.proposal.task_id),
            verified_result: format!("ok-{}", ctx.proposal.task_id),
            spend_usd: ctx.proposal.estimated_cost_usd,
        }
    }
}

#[tokio::test]
async fn trivial_task_spawns_zero_workers_inline() {
    let mut trivial = proposal("tiny-fix", "builder", &["crates/a"]);
    trivial.is_trivial = true;
    let calls = Arc::new(AtomicUsize::new(0));
    let exec = Arc::new(CountingExecutor {
        calls: Arc::clone(&calls),
    });

    let plan = CrewDelegationCoordinator::new(base_policy())
        .execute("run-trivial", vec![trivial], exec, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(
        plan,
        DelegationPlan::InlineNoWorker {
            task_ids: vec!["tiny-fix".to_owned()],
        }
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

struct BarrierDisjointExecutor {
    barrier: Arc<Barrier>,
    review_revs: Arc<Mutex<BTreeMap<String, String>>>,
    review_results: Arc<Mutex<BTreeMap<String, String>>>,
}

#[async_trait]
impl CrewWorkerExecutor for BarrierDisjointExecutor {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        if ctx.proposal.task_id == "task-a" || ctx.proposal.task_id == "task-b" {
            self.barrier.wait().await;
            return CrewJobOutcome::Completed {
                observed_revision: format!("sha-{}", ctx.proposal.task_id),
                verified_result: format!("built-{}", ctx.proposal.task_id),
                spend_usd: 1.25,
            };
        }
        *self.review_revs.lock().await = ctx.dependency_revisions.clone();
        *self.review_results.lock().await = ctx.dependency_results.clone();
        CrewJobOutcome::Completed {
            observed_revision: "sha-review".into(),
            verified_result: "review-passed".into(),
            spend_usd: 0.5,
        }
    }
}

#[tokio::test]
async fn disjoint_tasks_overlap_and_dependent_review_receives_both_revisions() {
    let task_a = proposal("task-a", "builder", &["crates/a"]);
    let task_b = proposal("task-b", "builder", &["crates/b"]);
    let mut review = proposal("review", "reviewer", &[]);
    review.depends_on = vec!["task-a".into(), "task-b".into()];
    review.expected_revisions = BTreeMap::from([
        ("task-a".into(), "sha-task-a".into()),
        ("task-b".into(), "sha-task-b".into()),
    ]);

    let review_revs = Arc::new(Mutex::new(BTreeMap::new()));
    let review_results = Arc::new(Mutex::new(BTreeMap::new()));
    let exec = Arc::new(BarrierDisjointExecutor {
        barrier: Arc::new(Barrier::new(2)),
        review_revs: Arc::clone(&review_revs),
        review_results: Arc::clone(&review_results),
    });

    let report = unwrap_delegated(
        tokio::time::timeout(
            Duration::from_secs(5),
            CrewDelegationCoordinator::new(base_policy()).execute(
                "run-disjoint",
                vec![task_a, task_b, review],
                exec,
                CancellationToken::new(),
            ),
        )
        .await
        .expect("disjoint tasks must pass Barrier(2) without deadlock")
        .unwrap(),
    );

    assert_eq!(report.measured_max_concurrent, 2);
    assert_eq!(report.workers_spawned, 3);
    assert!(report.unresolved_tasks.is_empty());
    assert!(
        report
            .jobs
            .iter()
            .all(|j| j.status == CrewJobStatus::Completed)
    );
    assert_eq!(
        review_revs.lock().await.get("task-a").map(String::as_str),
        Some("sha-task-a")
    );
    assert_eq!(
        review_revs.lock().await.get("task-b").map(String::as_str),
        Some("sha-task-b")
    );
    assert_eq!(
        review_results
            .lock()
            .await
            .get("task-a")
            .map(String::as_str),
        Some("built-task-a")
    );
    assert_eq!(
        review_results
            .lock()
            .await
            .get("task-b")
            .map(String::as_str),
        Some("built-task-b")
    );
}

struct YieldingOverlapExecutor {
    active: Arc<AtomicUsize>,
    observed_peak: Arc<AtomicUsize>,
}

#[async_trait]
impl CrewWorkerExecutor for YieldingOverlapExecutor {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.observed_peak.fetch_max(now, Ordering::SeqCst);
        for _ in 0..4 {
            tokio::task::yield_now().await;
        }
        self.active.fetch_sub(1, Ordering::SeqCst);
        CrewJobOutcome::Completed {
            observed_revision: format!("sha-{}", ctx.proposal.task_id),
            verified_result: "ok".into(),
            spend_usd: 1.0,
        }
    }
}

#[tokio::test]
async fn overlapping_write_paths_are_strictly_serialized() {
    let parent_task = proposal("edit-parent", "builder", &["crates/a"]);
    let child_task = proposal("edit-child", "builder", &["crates/a/src/lib.rs"]);
    let observed_peak = Arc::new(AtomicUsize::new(0));
    let exec = Arc::new(YieldingOverlapExecutor {
        active: Arc::new(AtomicUsize::new(0)),
        observed_peak: Arc::clone(&observed_peak),
    });

    let report = unwrap_delegated(
        CrewDelegationCoordinator::new(base_policy())
            .execute(
                "run-overlap",
                vec![parent_task, child_task],
                exec,
                CancellationToken::new(),
            )
            .await
            .unwrap(),
    );

    assert_eq!(report.measured_max_concurrent, 1);
    assert_eq!(observed_peak.load(Ordering::SeqCst), 1);
    assert_eq!(report.workers_spawned, 2);
}

#[tokio::test]
async fn policy_boundaries_deny_escalation_preset_scope_and_cost() {
    let calls = Arc::new(AtomicUsize::new(0));
    let exec: Arc<dyn CrewWorkerExecutor> = Arc::new(CountingExecutor {
        calls: Arc::clone(&calls),
    });

    let coord = CrewDelegationCoordinator::new(base_policy());
    let mut permissive_depth = base_policy();
    permissive_depth.max_depth = 5;
    let mut nested = proposal("nested-child", "builder", &["crates/a"]);
    nested.depth = 1;
    let err = CrewDelegationCoordinator::new(permissive_depth)
        .execute(
            "r1",
            vec![nested],
            Arc::clone(&exec),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        CrewDelegationError::NestedEscalationDenied {
            depth: 1,
            max_depth: 1,
            ..
        }
    ));

    let unknown = proposal("minted", "shadow-admin", &["crates/a"]);
    let err = coord
        .execute(
            "r2",
            vec![unknown],
            Arc::clone(&exec),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        CrewDelegationError::RosterPresetNotAllowed { .. }
    ));

    for bad in ["crates/secret", "../outside", "/etc/passwd", "C:\\Windows"] {
        let widened = proposal("wide", "builder", &[bad]);
        let err = coord
            .execute(
                "r3",
                vec![widened],
                Arc::clone(&exec),
                CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            CrewDelegationError::ScopeWideningDenied { .. }
        ));
    }

    let mut expensive = proposal("expensive", "builder", &["crates/a"]);
    expensive.estimated_cost_usd = 12.5;
    let err = coord
        .execute("r4", vec![expensive], exec, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        CrewDelegationError::CostCeilingExceeded { .. }
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn stale_dependency_revision_fails_dependent_review_closed() {
    let task_a = proposal("task-a", "builder", &["crates/a"]);
    let mut review = proposal("review", "reviewer", &[]);
    review.depends_on = vec!["task-a".into()];
    review
        .expected_revisions
        .insert("task-a".into(), "expected-fresh-sha".into());

    let calls = Arc::new(AtomicUsize::new(0));
    let exec = Arc::new(CountingExecutor {
        calls: Arc::clone(&calls),
    });

    let err = CrewDelegationCoordinator::new(base_policy())
        .execute(
            "run-stale",
            vec![task_a, review],
            exec,
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        CrewDelegationError::StaleDependencyRevision {
            ref task_id,
            ref dependency_id,
            ..
        } if task_id == "review" && dependency_id == "task-a"
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

pub(super) struct CancellableWorker {
    pub(super) started: Arc<Notify>,
    pub(super) cancelled_observed: Arc<AtomicUsize>,
}

#[async_trait]
impl CrewWorkerExecutor for CancellableWorker {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        self.started.notify_one();
        ctx.cancel.cancelled().await;
        self.cancelled_observed.fetch_add(1, Ordering::SeqCst);
        CrewJobOutcome::Cancelled
    }
}

#[tokio::test]
async fn parent_stop_cancels_active_children_and_reports_unresolved() {
    let started = Arc::new(Notify::new());
    let cancelled_observed = Arc::new(AtomicUsize::new(0));
    let exec = Arc::new(CancellableWorker {
        started: Arc::clone(&started),
        cancelled_observed: Arc::clone(&cancelled_observed),
    });
    let task_a = proposal("task-a", "builder", &["crates/a"]);
    let mut task_b = proposal("task-b", "builder", &["crates/b"]);
    task_b.depends_on = vec!["task-a".into()];

    let parent_cancel = CancellationToken::new();
    let trigger = parent_cancel.clone();
    let wait_started = Arc::clone(&started);
    tokio::spawn(async move {
        wait_started.notified().await;
        trigger.cancel();
    });

    let report = unwrap_delegated(
        tokio::time::timeout(
            Duration::from_secs(5),
            CrewDelegationCoordinator::new(base_policy()).execute(
                "run-cancel",
                vec![task_a, task_b],
                exec,
                parent_cancel,
            ),
        )
        .await
        .expect("cancellation must settle cleanly")
        .unwrap(),
    );

    assert_eq!(cancelled_observed.load(Ordering::SeqCst), 1);
    assert_eq!(report.workers_spawned, 1);
    assert!(report.unresolved_tasks.contains(&"task-a".to_owned()));
    assert!(report.unresolved_tasks.contains(&"task-b".to_owned()));
}

fn seed_dispatched_receipt(
    receipts: &StepReceiptCoordinator,
    run_id: &str,
    step_index: u32,
    call_id: &str,
) -> (StepReceiptKey, String) {
    let key = StepReceiptKey {
        run_id: run_id.to_owned(),
        step_index,
        call_id: call_id.to_owned(),
    };
    let rec = receipts
        .persist_intent(
            key.clone(),
            "crew_delegate",
            &json!({"id": call_id}),
            1,
            None,
        )
        .unwrap();
    receipts.mark_dispatched(&key, &rec.request_digest).unwrap();
    (key, rec.request_digest)
}

#[tokio::test]
async fn restart_mid_task_reconciles_receipts_without_rerunning_completed_or_unknown() {
    let (_dir, db_path, store, run_id) = setup_store();
    let receipts = StepReceiptCoordinator::new(Arc::clone(&store));

    let (k_done, d_done) = seed_dispatched_receipt(&receipts, &run_id, 0, "task-completed");
    receipts
        .record_outcome(
            &k_done,
            &d_done,
            StepReceiptState::Completed,
            Some("verified-before-crash"),
            Some("sha-done"),
        )
        .unwrap();
    let _ = seed_dispatched_receipt(&receipts, &run_id, 1, "task-inflight");
    drop((receipts, store));

    let restarted = Arc::new(Store::open(&db_path, "epoch-2").unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let exec = Arc::new(CountingExecutor {
        calls: Arc::clone(&calls),
    });

    let report = unwrap_delegated(
        CrewDelegationCoordinator::new(base_policy())
            .with_receipts(StepReceiptCoordinator::new(restarted))
            .execute(
                &run_id,
                vec![
                    proposal("task-completed", "builder", &["crates/a"]),
                    proposal("task-inflight", "builder", &["crates/b"]),
                    proposal("task-fresh", "reviewer", &[]),
                ],
                exec,
                CancellationToken::new(),
            )
            .await
            .unwrap(),
    );

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(report.workers_spawned, 1);
    assert_eq!(
        job_status(&report, "task-completed"),
        &CrewJobStatus::Completed
    );
    assert_eq!(
        job_status(&report, "task-inflight"),
        &CrewJobStatus::HeldUnknown
    );
    assert!(
        report
            .unresolved_tasks
            .contains(&"task-inflight".to_owned())
    );
}

#[tokio::test]
async fn access_revocation_denies_pending_and_duplicate_completion_is_deduplicated() {
    let revocation = AccessRevocationHandle::new();
    revocation.revoke();
    let calls = Arc::new(AtomicUsize::new(0));
    let exec = Arc::new(CountingExecutor {
        calls: Arc::clone(&calls),
    });

    let report = unwrap_delegated(
        CrewDelegationCoordinator::new(base_policy())
            .with_revocation(revocation)
            .execute(
                "run-revoked",
                vec![proposal("task-a", "builder", &["crates/a"])],
                exec,
                CancellationToken::new(),
            )
            .await
            .unwrap(),
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(report.jobs[0].status, CrewJobStatus::AccessRevoked);

    let mut ledger = CompletionLedger::new();
    let mut first = report_with_status(
        &proposal("task-1", "builder", &[]),
        CrewJobStatus::Completed,
    );
    first.observed_revision = Some("sha-1".into());
    first.spend_usd = 1.5;
    let duplicate = CrewJobReport {
        observed_revision: Some("sha-dup".into()),
        spend_usd: 9.0,
        ..first.clone()
    };
    assert!(ledger.record_once(first));
    assert!(!ledger.record_once(duplicate));
    assert_eq!(ledger.get("task-1").unwrap().spend_usd, 1.5);
}
