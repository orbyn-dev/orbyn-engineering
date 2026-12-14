//! High-signal story tests for Parallel Reality Testing (Phase 5) and Migration 129 -> 130.

use std::collections::BTreeMap;

use orbyn_contracts::{
    RealityCandidateSpec, RealityCandidateStatus, RealityEvaluationCriteria, RealityRunStatus,
    RecordCandidateEvaluationRequest, StartRealityRunRequest,
};

use crate::app::{Core, CoreConfig};
use crate::error::CoreError;
use crate::store::{MIGRATIONS, NewProject, Store};
use crate::testing::TempDir;

fn core_with_project(trusted: bool) -> (TempDir, Core, String) {
    let dir = TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    let core = Core::open(cfg).unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: &dir.path().to_string_lossy(),
            name: "RealityTest",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    if trusted {
        core.store.trust_project(&project.id, "tester").unwrap();
    }
    (dir, core, project.id)
}

fn sample_run_request(criteria: RealityEvaluationCriteria) -> StartRealityRunRequest {
    StartRealityRunRequest {
        title: "Compare cache backends".into(),
        requirement: "Reduce p95 latency under 60ms without breaking offline sync".into(),
        base_revision: "rev-frozen-abc123".into(),
        fixture_digest: "sha256:fixture-999".into(),
        criteria,
        time_budget_secs: 900,
        spend_budget_cents: 500,
        candidates: vec![
            RealityCandidateSpec {
                label: "Candidate A".into(),
                worktree_branch: "reality/cache-a".into(),
                worktree_path: Some("/tmp/wt/cache-a".into()),
            },
            RealityCandidateSpec {
                label: "Candidate B".into(),
                worktree_branch: "reality/cache-b".into(),
                worktree_path: Some("/tmp/wt/cache-b".into()),
            },
        ],
    }
}

fn passing_eval(
    candidate_id: &str,
    latency: Option<u32>,
    memory: Option<u32>,
) -> RecordCandidateEvaluationRequest {
    RecordCandidateEvaluationRequest {
        candidate_id: candidate_id.into(),
        base_revision: "rev-frozen-abc123".into(),
        fixture_digest: "sha256:fixture-999".into(),
        status: RealityCandidateStatus::Passed,
        functional_passed: true,
        existing_tests_passed: true,
        latency_p95_ms: latency,
        memory_peak_mb: memory,
        migration_compatible: true,
        offline_compatible: true,
        accessibility_passed: true,
        security_passed: true,
        evidence_uri: Some("artifact://evidence/ok.json".into()),
        metrics: BTreeMap::new(),
    }
}

#[test]
fn comparable_two_candidate_run_selects_strictly_dominant_winner_with_deltas() {
    let (_dir, core, project_id) = core_with_project(true);
    let run = core
        .create_reality_run(
            &project_id,
            sample_run_request(RealityEvaluationCriteria::default()),
            "person",
        )
        .unwrap();
    assert_eq!(run.status, RealityRunStatus::Proposed);
    assert_eq!(run.candidates.len(), 2);

    let a_id = run
        .candidates
        .iter()
        .find(|c| c.label == "Candidate A")
        .unwrap()
        .id
        .clone();
    let b_id = run
        .candidates
        .iter()
        .find(|c| c.label == "Candidate B")
        .unwrap()
        .id
        .clone();

    // First candidate recorded -> run transitions to Running while awaiting second candidate.
    let mid = core
        .record_candidate_evaluation(
            &project_id,
            &run.id,
            passing_eval(&a_id, Some(42), Some(120)),
            "person",
        )
        .unwrap();
    assert_eq!(mid.status, RealityRunStatus::Running);
    assert!(mid.winning_candidate_id.is_none());

    // Second candidate recorded -> both terminal -> automatic deterministic comparison.
    let done = core
        .record_candidate_evaluation(
            &project_id,
            &run.id,
            passing_eval(&b_id, Some(85), Some(180)),
            "person",
        )
        .unwrap();
    assert_eq!(done.status, RealityRunStatus::Compared);
    assert_eq!(done.winning_candidate_id.as_deref(), Some(a_id.as_str()));
    assert!(done.trade_off_summary.contains("rev-frozen-abc123"));
    assert!(done.trade_off_summary.contains("sha256:fixture-999"));
    assert!(done.trade_off_summary.contains("-43ms"));
    assert!(done.trade_off_summary.contains("-60MB"));
    assert!(!done.trade_off_summary.to_lowercase().contains("ai prefer"));

    // Verify audit rows were recorded.
    let actions: Vec<String> = core
        .store
        .reader()
        .prepare("SELECT action FROM audit_events WHERE target = ?1 ORDER BY rowid ASC")
        .unwrap()
        .query_map([&project_id], |r| r.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(actions.contains(&"crew.reality.run_created".to_string()));
    assert!(actions.contains(&"crew.reality.candidate_evaluated".to_string()));
    assert!(actions.contains(&"crew.reality.run_compared".to_string()));
}

#[test]
fn tied_or_tradeoff_candidates_leave_winner_none_for_human_selection() {
    let (_dir, core, project_id) = core_with_project(true);
    let run = core
        .create_reality_run(
            &project_id,
            sample_run_request(RealityEvaluationCriteria::default()),
            "person",
        )
        .unwrap();
    let a_id = run
        .candidates
        .iter()
        .find(|c| c.label == "Candidate A")
        .unwrap()
        .id
        .clone();
    let b_id = run
        .candidates
        .iter()
        .find(|c| c.label == "Candidate B")
        .unwrap()
        .id
        .clone();

    // A has better latency (40ms vs 80ms), B has better memory (90MB vs 210MB) -> genuine trade-off.
    core.record_candidate_evaluation(
        &project_id,
        &run.id,
        passing_eval(&a_id, Some(40), Some(210)),
        "person",
    )
    .unwrap();
    let compared = core
        .record_candidate_evaluation(
            &project_id,
            &run.id,
            passing_eval(&b_id, Some(80), Some(90)),
            "person",
        )
        .unwrap();

    assert_eq!(compared.status, RealityRunStatus::Compared);
    assert!(compared.winning_candidate_id.is_none());
    assert!(
        compared
            .trade_off_summary
            .contains("human selection required")
    );
    assert!(compared.trade_off_summary.contains("-40ms"));
    assert!(compared.trade_off_summary.contains("+120MB"));
}

#[test]
fn failing_candidate_never_selected_and_neither_passing_produces_no_winner() {
    let (_dir, core, project_id) = core_with_project(true);
    let criteria = RealityEvaluationCriteria {
        require_offline_compatible: true,
        require_accessibility_passed: true,
        max_latency_p95_ms: Some(100),
        max_memory_peak_mb: None,
        primary_metric: None,
    };
    let run = core
        .create_reality_run(&project_id, sample_run_request(criteria), "person")
        .unwrap();
    let a_id = run
        .candidates
        .iter()
        .find(|c| c.label == "Candidate A")
        .unwrap()
        .id
        .clone();
    let b_id = run
        .candidates
        .iter()
        .find(|c| c.label == "Candidate B")
        .unwrap()
        .id
        .clone();

    // Candidate A fails security gate even with great latency.
    let mut eval_a = passing_eval(&a_id, Some(10), Some(50));
    eval_a.security_passed = false;
    core.record_candidate_evaluation(&project_id, &run.id, eval_a, "person")
        .unwrap();

    // Candidate B fails accessibility gate.
    let mut eval_b = passing_eval(&b_id, Some(20), Some(60));
    eval_b.accessibility_passed = false;
    let res = core
        .record_candidate_evaluation(&project_id, &run.id, eval_b, "person")
        .unwrap();

    assert_eq!(res.status, RealityRunStatus::NoWinner);
    assert!(res.winning_candidate_id.is_none());
    assert!(res.trade_off_summary.contains("security"));
    assert!(res.trade_off_summary.contains("accessibility"));
}

#[test]
fn timed_out_candidate_produces_inconclusive_with_no_winner() {
    let (_dir, core, project_id) = core_with_project(true);
    let run = core
        .create_reality_run(
            &project_id,
            sample_run_request(RealityEvaluationCriteria::default()),
            "person",
        )
        .unwrap();
    let a_id = run
        .candidates
        .iter()
        .find(|c| c.label == "Candidate A")
        .unwrap()
        .id
        .clone();
    let b_id = run
        .candidates
        .iter()
        .find(|c| c.label == "Candidate B")
        .unwrap()
        .id
        .clone();

    core.record_candidate_evaluation(
        &project_id,
        &run.id,
        passing_eval(&a_id, Some(30), Some(100)),
        "person",
    )
    .unwrap();

    let mut eval_b = passing_eval(&b_id, None, None);
    eval_b.status = RealityCandidateStatus::TimedOut;
    let res = core
        .record_candidate_evaluation(&project_id, &run.id, eval_b, "person")
        .unwrap();

    assert_eq!(res.status, RealityRunStatus::Inconclusive);
    assert!(res.winning_candidate_id.is_none());
    assert!(res.trade_off_summary.contains("timed_out"));
}

#[test]
fn mismatched_base_revision_or_fixture_digest_is_rejected() {
    let (_dir, core, project_id) = core_with_project(true);
    let run = core
        .create_reality_run(
            &project_id,
            sample_run_request(RealityEvaluationCriteria::default()),
            "person",
        )
        .unwrap();
    let a_id = run.candidates[0].id.clone();

    let mut bad_rev = passing_eval(&a_id, Some(30), Some(100));
    bad_rev.base_revision = "rev-different-999".into();
    let err = core
        .record_candidate_evaluation(&project_id, &run.id, bad_rev, "person")
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));

    let mut bad_fixture = passing_eval(&a_id, Some(30), Some(100));
    bad_fixture.fixture_digest = "sha256:different-fixture".into();
    let err = core
        .record_candidate_evaluation(&project_id, &run.id, bad_fixture, "person")
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));
}

#[test]
fn cancel_preserves_isolated_branches_and_blocks_further_evaluation() {
    let (_dir, core, project_id) = core_with_project(true);
    let run = core
        .create_reality_run(
            &project_id,
            sample_run_request(RealityEvaluationCriteria::default()),
            "person",
        )
        .unwrap();
    let a_id = run.candidates[0].id.clone();

    let cancelled = core
        .cancel_reality_run(&project_id, &run.id, "person")
        .unwrap();
    assert_eq!(cancelled.status, RealityRunStatus::Cancelled);
    assert!(cancelled.winning_candidate_id.is_none());
    let branches: std::collections::BTreeSet<&str> = cancelled
        .candidates
        .iter()
        .map(|c| c.worktree_branch.as_str())
        .collect();
    assert_eq!(
        branches,
        std::collections::BTreeSet::from(["reality/cache-a", "reality/cache-b"])
    );
    assert!(
        cancelled
            .candidates
            .iter()
            .all(|c| c.status == RealityCandidateStatus::Cancelled)
    );

    // Further evaluation on cancelled run is rejected.
    let err = core
        .record_candidate_evaluation(
            &project_id,
            &run.id,
            passing_eval(&a_id, Some(30), Some(100)),
            "person",
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));
}

#[test]
fn secret_screening_and_untrusted_project_gate_fail_closed() {
    let (_dir, untrusted_core, untrusted_pid) = core_with_project(false);
    let err = untrusted_core
        .create_reality_run(
            &untrusted_pid,
            sample_run_request(RealityEvaluationCriteria::default()),
            "person",
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::FolderUntrusted));

    let (_dir2, core, project_id) = core_with_project(true);
    let mut secret_req = sample_run_request(RealityEvaluationCriteria::default());
    secret_req.requirement = "Use key sk-ant-api03-abcdefghijklmnopqrstuvwxyz1234567890".into();
    let err = core
        .create_reality_run(&project_id, secret_req, "person")
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));
}

#[test]
fn migration_129_to_130_creates_crew_reality_tables() {
    let dir = TempDir::new();
    let db_path = dir.path().join("mig130.sqlite3");

    // Apply migrations 1..=129 manually.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        for (version, sql) in MIGRATIONS {
            if *version >= 130 {
                break;
            }
            conn.execute_batch(sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, '2026-01-01T00:00:00Z')",
                [version],
            )
            .unwrap();
        }
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('crew_reality_runs', 'crew_reality_candidates')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 0);
    }

    // Reopen through Store to apply Migration 130.
    let store = Store::open(&db_path, "epoch-130").unwrap();
    let exists: i64 = store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('crew_reality_runs', 'crew_reality_candidates')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(exists, 2);
}
