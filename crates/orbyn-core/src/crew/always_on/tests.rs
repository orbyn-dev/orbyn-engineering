use orbyn_contracts::{
    AcquireRunnerLeaseRequest, AlwaysOnObservationKind, AlwaysOnObservationStatus,
    CrewDecisionScopeInput, DecisionScopeKind, RecordDecisionRequest, RecordObservationRequest,
};

use super::ObservationSink;
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;

fn test_core() -> (Core, crate::testing::TempDir, String) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    let core = Core::open(cfg).unwrap();
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "AlwaysOn", false);
    core.store.trust_project(&project.id, "test").unwrap();
    (core, dir, project.id)
}

#[test]
fn duplicate_and_delayed_observations_dedup_link_decisions_and_resolve() {
    let (core, _dir, project_id) = test_core();

    let decision = core
        .crew_record_decision(
            &project_id,
            RecordDecisionRequest {
                domain: "ci".into(),
                setting_key: Some("rust-checks".into()),
                title: "Keep cargo clippy zero-warning".into(),
                rule_summary: "CI clippy failures on crates/orbyn-core block merge".into(),
                choice_kind: "policy".into(),
                rationale: Some("Prevents regressions".into()),
                assumptions: None,
                invalidation_conditions: None,
                source_kind: None,
                source_ref_id: None,
                origin_revision: Some("abc1234".into()),
                scopes: Some(vec![CrewDecisionScopeInput {
                    scope_kind: DecisionScopeKind::RepoPath,
                    scope_value: "crates/orbyn-core/src/".into(),
                }]),
            },
        )
        .unwrap();

    let req = RecordObservationRequest {
        kind: AlwaysOnObservationKind::CiFailure,
        source_key: "github:ci/rust-clippy".into(),
        revision: "abc1234".into(),
        dedup_key: "ci:rust-clippy:main".into(),
        summary: "CI clippy failed in crates/orbyn-core/src/".into(),
        owned_paths: vec!["crates/orbyn-core/src/lib.rs".into()],
        evidence_uri: Some("https://ci.example.test/runs/101".into()),
        status: None,
    };

    let first = core
        .record_observation(&project_id, req.clone(), Some("2026-12-14T01:00:00Z"))
        .unwrap();
    assert_eq!(first.status, AlwaysOnObservationStatus::Open);
    assert_eq!(first.first_seen_at, "2026-12-14T01:00:00Z");
    assert_eq!(first.last_seen_at, "2026-12-14T01:00:00Z");
    assert!(
        first.affected_decision_ids.contains(&decision.id),
        "expected decision {} to be linked via zero-LLM resolve_for_task: {:?}",
        decision.id,
        first.affected_decision_ids
    );

    // Duplicate/delayed event updates last_seen_at on the SAME row, never creating a duplicate.
    let second = core
        .record_observation(&project_id, req.clone(), Some("2026-12-14T01:15:00Z"))
        .unwrap();
    assert_eq!(second.id, first.id);
    assert_eq!(second.first_seen_at, "2026-12-14T01:00:00Z");
    assert_eq!(second.last_seen_at, "2026-12-14T01:15:00Z");

    // Out-of-order older event does NOT move last_seen_at backward.
    let stale = core
        .record_observation(&project_id, req.clone(), Some("2026-12-14T01:05:00Z"))
        .unwrap();
    assert_eq!(stale.id, first.id);
    assert_eq!(stale.last_seen_at, "2026-12-14T01:15:00Z");

    let state = core.crew_always_on_state(&project_id).unwrap();
    assert_eq!(state.observations.len(), 1);

    // Green recovery clears the observation.
    let resolved = core
        .resolve_observation(
            &project_id,
            "ci:rust-clippy:main",
            Some("2026-12-14T01:30:00Z"),
        )
        .unwrap()
        .expect("observation should exist");
    assert_eq!(resolved.status, AlwaysOnObservationStatus::Resolved);
    assert_eq!(
        resolved.resolved_at.as_deref(),
        Some("2026-12-14T01:30:00Z")
    );

    // Dismissed observation is NOT reopened by a later duplicate of the same revision.
    let dismissed = core
        .crew_dismiss_always_on_observation(&project_id, &first.id)
        .unwrap();
    assert_eq!(dismissed.status, AlwaysOnObservationStatus::Dismissed);
    let after_dismiss = core
        .record_observation(&project_id, req.clone(), Some("2026-12-14T02:00:00Z"))
        .unwrap();
    assert_eq!(after_dismiss.status, AlwaysOnObservationStatus::Dismissed);

    // A delayed older revision cannot reopen a dismissed row.
    let mut delayed = req.clone();
    delayed.revision = "old9999".into();
    let still_dismissed = core
        .record_observation(&project_id, delayed, Some("2026-12-14T01:10:00Z"))
        .unwrap();
    assert_eq!(still_dismissed.status, AlwaysOnObservationStatus::Dismissed);

    // A newer revision with a newer timestamp reopens the dismissed row on the same dedup_key.
    let mut newer = req;
    newer.revision = "def5678".into();
    newer.summary = "Unit test failed again".into();
    let reopened = core
        .record_observation(&project_id, newer, Some("2027-01-01T00:00:00Z"))
        .unwrap();
    assert_eq!(reopened.id, first.id);
    assert_eq!(reopened.status, AlwaysOnObservationStatus::Open);
    assert_eq!(reopened.revision, "def5678");
    assert_eq!(reopened.first_seen_at, "2026-12-14T01:00:00Z");
}

#[test]
fn offline_reader_error_marks_unknown_coverage_never_false_recovery() {
    let (core, _dir, project_id) = test_core();

    let req = RecordObservationRequest {
        kind: AlwaysOnObservationKind::StalePr,
        source_key: "github:pulls".into(),
        revision: "main".into(),
        dedup_key: "stale-pr:github".into(),
        summary: "GitHub API offline while polling stale PRs".into(),
        owned_paths: vec![],
        evidence_uri: None,
        status: Some(AlwaysOnObservationStatus::Resolved),
    };

    let obs = core
        .record_offline_error(&project_id, req, Some("2026-12-14T02:00:00Z"))
        .unwrap();
    assert_eq!(obs.status, AlwaysOnObservationStatus::UnknownCoverage);
    assert!(obs.resolved_at.is_none());
}

#[test]
fn runner_lease_prevents_double_owner_and_allows_takeover_after_expiry_or_stuck() {
    let (core, _dir, project_id) = test_core();

    let laptop = core
        .acquire_runner_lease(
            &project_id,
            AcquireRunnerLeaseRequest {
                job_key: "ci-watch".into(),
                owner_host: "laptop-mac".into(),
                ttl_secs: 60,
                stuck_timeout_secs: 180,
            },
            Some("2026-12-14T03:00:00Z"),
        )
        .unwrap()
        .expect("laptop acquires initial lease");

    // Remote runner cannot steal an active lease.
    let blocked = core
        .acquire_runner_lease(
            &project_id,
            AcquireRunnerLeaseRequest {
                job_key: "ci-watch".into(),
                owner_host: "remote-runner-1".into(),
                ttl_secs: 60,
                stuck_timeout_secs: 180,
            },
            Some("2026-12-14T03:00:30Z"),
        )
        .unwrap();
    assert!(blocked.is_none());

    // Laptop renews before expiry.
    let renewed = core
        .renew_runner_lease(
            &project_id,
            "ci-watch",
            &laptop.lease_token,
            60,
            Some("2026-12-14T03:00:45Z"),
        )
        .unwrap()
        .expect("laptop renews lease");
    assert_eq!(renewed.expires_at, "2026-12-14T03:01:45Z");

    // After expires_at passes without renewal, remote runner safely takes over.
    let remote = core
        .acquire_runner_lease(
            &project_id,
            AcquireRunnerLeaseRequest {
                job_key: "ci-watch".into(),
                owner_host: "remote-runner-1".into(),
                ttl_secs: 60,
                stuck_timeout_secs: 120,
            },
            Some("2026-12-14T03:02:00Z"),
        )
        .unwrap()
        .expect("remote runner takes over expired lease");
    assert_eq!(remote.owner_host, "remote-runner-1");
    assert_ne!(remote.lease_token, laptop.lease_token);

    // Even if remote keeps renewing, once stuck_deadline_at (03:04:00Z) is hit,
    // renewal is refused and another host can self-heal takeover.
    let refused_renew = core
        .renew_runner_lease(
            &project_id,
            "ci-watch",
            &remote.lease_token,
            60,
            Some("2026-12-14T03:04:00Z"),
        )
        .unwrap();
    assert!(refused_renew.is_none());

    let self_healed = core
        .acquire_runner_lease(
            &project_id,
            AcquireRunnerLeaseRequest {
                job_key: "ci-watch".into(),
                owner_host: "laptop-mac".into(),
                ttl_secs: 60,
                stuck_timeout_secs: 180,
            },
            Some("2026-12-14T03:04:00Z"),
        )
        .unwrap()
        .expect("self-heal takeover after stuck deadline");
    assert_eq!(self_healed.owner_host, "laptop-mac");

    assert!(
        core.release_runner_lease(&project_id, "ci-watch", &self_healed.lease_token)
            .unwrap()
    );
}

#[test]
fn migration_128_to_129_upgrades_cleanly_and_enforces_constraints() {
    let dir = crate::testing::TempDir::new();
    let db_path = dir.path().join("upgrade.sqlite3");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys=ON; \
         CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
    )
    .unwrap();
    for (version, sql) in crate::store::MIGRATIONS.iter().filter(|(v, _)| *v <= 128) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES(?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    drop(conn);

    // Opening Store applies the rest of the reconciled ledger cleanly.
    let store = crate::store::Store::open(&db_path, "epoch-129").unwrap();
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let max_version: i64 = conn
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(max_version >= 129);
    for table in [
        "crew_always_on_observations",
        "crew_runner_leases",
        "crew_role_grants",
        "crew_role_workspaces",
    ] {
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "expected table {table} after migration 129");
    }
    drop(store);
}
