//! Counterexamples retention: table caps auto-prune terminal rows instead of wedging the
//! project, and explicit person-owned deletion routes remove records with an audit row.
use orbyn_contracts::{
    ComparisonState, CounterexampleFinding, CounterexampleRetentionRequest, CounterexampleRun,
    CounterexampleScenario, FindingState,
};
use rusqlite::params;
use serde_json::json;

use super::comparison_tests::comparison;
use super::{CoreError, NewProject, Store};
use crate::testing::TempDir;

fn open() -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    (dir, store)
}

fn add_project(store: &Store, dir: &TempDir) -> String {
    let project = store
        .add_project(NewProject {
            path: &dir.path().join("repo").to_string_lossy(),
            name: "Retention",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "test").unwrap();
    project.id
}

pub(super) fn at(offset: u32) -> String {
    format!("2026-12-16T01:{:02}:{:02}Z", offset / 60, offset % 60)
}

fn scenario(
    project: &str,
    id: &str,
    version: u32,
    status: &str,
    offset: u32,
) -> CounterexampleScenario {
    serde_json::from_value(json!({
        "id": id,
        "projectId": project,
        "version": version,
        "title": "Switching reviews keeps the detail",
        "spec": {
            "fixture": "reviewsSwitchIdentity",
            "items": [
                { "key": "old", "label": "#41", "title": "First layer" },
                { "key": "new", "label": "#42", "title": "Second layer" }
            ],
            "rule": "identity",
            "steps": [
                { "kind": "open" },
                { "kind": "select", "item": "old" },
                { "kind": "select", "item": "new" }
            ],
            "cache": "cold"
        },
        "digest": format!("{id}-{version}-digest"),
        "fixtureDigest": "f".repeat(64),
        "status": status,
        "source": { "kind": "manual" },
        "createdAt": at(offset),
        "updatedAt": at(offset)
    }))
    .unwrap()
}

pub(super) fn run(project: &str, id: &str, status: &str, offset: u32) -> CounterexampleRun {
    serde_json::from_value(json!({
        "id": id,
        "projectId": project,
        "scenarioId": "scenario-1",
        "scenarioVersion": 1,
        "digest": "a".repeat(64),
        "fixture": "reviewsSwitchIdentity",
        "fixtureDigest": "f".repeat(64),
        "revision": "runner",
        "status": status,
        "createdAt": at(offset),
        "updatedAt": at(offset)
    }))
    .unwrap()
}

pub(super) fn finding_in(
    project: &str,
    id: &str,
    run_id: &str,
    state: &str,
    offset: u32,
) -> CounterexampleFinding {
    serde_json::from_value(json!({
        "id": id,
        "projectId": project,
        "scenarioId": "scenario-1",
        "scenarioVersion": 1,
        "scenarioDigest": "a".repeat(64),
        "runId": run_id,
        "digest": format!("digest-{id}"),
        "title": "Switching reviews keeps the detail",
        "state": state,
        "confidence": "repeatable",
        "violation": "bodyMismatch",
        "summary": "The detail header named #42 while the visible body belonged to #41.",
        "attempts": 0,
        "sourceRevision": "runner",
        "createdAt": at(offset),
        "updatedAt": at(offset)
    }))
    .unwrap()
}

fn finding(project: &str, id: &str, state: &str, offset: u32) -> CounterexampleFinding {
    finding_in(project, id, &format!("run-{id}"), state, offset)
}

fn insert_record(store: &Store, sql: &str, params: impl rusqlite::Params) {
    store.writer().execute(sql, params).unwrap();
}

fn count(store: &Store, table: &str, project: &str) -> i64 {
    store
        .reader()
        .query_row(
            &format!("SELECT count(*) FROM {table} WHERE project_id=?1"),
            [project],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn table_caps_prune_terminal_rows_and_keep_the_newest_records() {
    let (dir, store) = open();
    let project = add_project(&store, &dir);
    for index in 0..200u32 {
        let record = serde_json::to_string(&scenario(
            &project,
            &format!("scn-{index}"),
            1,
            "superseded",
            index,
        ))
        .unwrap();
        insert_record(
            &store,
            "INSERT INTO crew_counterexample_scenarios
             (id, project_id, version, record, digest, status, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                format!("scn-{index}"),
                project,
                1i64,
                record,
                format!("scn-{index}-digest"),
                "superseded",
                at(index),
            ],
        );
    }
    for index in 0..200u32 {
        let record =
            serde_json::to_string(&run(&project, &format!("run-{index}"), "passed", index))
                .unwrap();
        insert_record(
            &store,
            "INSERT INTO crew_counterexample_runs
             (id, project_id, scenario_id, scenario_version, record, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                format!("run-{index}"),
                project,
                "scenario-1",
                1i64,
                record,
                at(index),
            ],
        );
    }
    let mut protected = finding(&project, "find-protected", "open", 5);
    protected.scenario_id = "scn-0".into();
    store.counterexample_insert_finding(&protected).unwrap();
    for index in 0..100u32 {
        let record = serde_json::to_string(&finding(
            &project,
            &format!("find-{index}"),
            "dismissed",
            index,
        ))
        .unwrap();
        insert_record(
            &store,
            "INSERT INTO crew_counterexample_findings
             (id, project_id, run_id, record, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                format!("find-{index}"),
                project,
                format!("run-find-{index}"),
                record,
                at(index),
            ],
        );
    }
    store
        .counterexample_add_scenario(&scenario(&project, "fresh", 1, "active", 999), None)
        .unwrap();
    store
        .counterexample_insert_run(&run(&project, "run-fresh", "passed", 999))
        .unwrap();
    store
        .counterexample_insert_finding(&finding(&project, "find-fresh", "open", 999))
        .unwrap();
    assert_eq!(
        count(&store, "crew_counterexample_scenarios", &project),
        200
    );
    assert_eq!(count(&store, "crew_counterexample_runs", &project), 200);
    assert_eq!(count(&store, "crew_counterexample_findings", &project), 100);
    assert!(
        store
            .counterexample_scenario(&project, "fresh", None)
            .is_ok()
    );
    assert!(
        store
            .counterexample_scenario(&project, "scn-0", None)
            .is_ok()
    );
    assert!(
        store
            .counterexample_scenario(&project, "scn-1", None)
            .is_err()
    );
    assert!(store.counterexample_run(&project, "run-fresh").is_ok());
    assert!(store.counterexample_finding(&project, "find-fresh").is_ok());
    assert!(store.counterexample_run(&project, "run-0").is_err());
    assert!(store.counterexample_finding(&project, "find-0").is_err());
    let audit = store.list_audit(None, 300).unwrap();
    for action in [
        "crew.counterexamples.scenario.prune",
        "crew.counterexamples.run.prune",
        "crew.counterexamples.finding.prune",
    ] {
        assert!(audit.iter().any(|row| row.action == action), "{action}");
    }
}

#[test]
fn explicit_deletes_refuse_live_or_active_rows_and_audit_removal() {
    let (dir, store) = open();
    let project = add_project(&store, &dir);
    store
        .counterexample_add_scenario(&scenario(&project, "scn-a", 1, "active", 1), None)
        .unwrap();
    store
        .counterexample_add_scenario(
            &scenario(&project, "scn-a", 2, "active", 2),
            Some((1, "scn-a-1-digest")),
        )
        .unwrap();
    let mut open = finding(&project, "find-open", "open", 3);
    open.scenario_id = "scn-a".into();
    store.counterexample_insert_finding(&open).unwrap();
    assert!(matches!(
        store.counterexample_delete_finding(&project, "find-open"),
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        store.counterexample_delete_scenario(&project, "scn-a"),
        Err(CoreError::Invalid(_))
    ));
    store
        .counterexample_transition_finding(&project, "find-open", "dismiss", |row| {
            row.state = FindingState::Dismissed;
            Ok(())
        })
        .unwrap();
    store
        .counterexample_delete_scenario(&project, "scn-a")
        .unwrap();
    assert!(matches!(
        store.counterexample_scenario(&project, "scn-a", None),
        Err(CoreError::NotFound(_))
    ));
    store
        .counterexample_delete_finding(&project, "find-open")
        .unwrap();
    store
        .counterexample_insert_finding(&finding(&project, "find-dismissed", "dismissed", 4))
        .unwrap();
    store
        .counterexample_delete_finding(&project, "find-dismissed")
        .unwrap();
    store
        .counterexample_insert_run(&run(&project, "run-live", "running", 5))
        .unwrap();
    assert!(matches!(
        store.counterexample_delete_run(&project, "run-live"),
        Err(CoreError::Invalid(_))
    ));
    store
        .counterexample_transition_run(&project, "run-live", "cancel", |row| {
            row.status = orbyn_contracts::RunStatus::Cancelled;
            Ok(())
        })
        .unwrap();
    store
        .counterexample_delete_run(&project, "run-live")
        .unwrap();
    let audit = store.list_audit(None, 200).unwrap();
    for action in [
        "crew.counterexamples.scenario.delete",
        "crew.counterexamples.finding.delete",
        "crew.counterexamples.run.delete",
    ] {
        assert!(audit.iter().any(|row| row.action == action), "{action}");
    }
}

fn seed_scenario(store: &Store, project: &str, id: &str, status: &str, offset: u32) {
    let record = serde_json::to_string(&scenario(project, id, 1, status, offset)).unwrap();
    insert_record(
        store,
        "INSERT INTO crew_counterexample_scenarios (id, project_id, version, record, digest, status, updated_at) VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6)",
        params![
            id,
            project,
            record,
            format!("{id}-digest"),
            status,
            at(offset)
        ],
    );
}

fn seed_run(store: &Store, project: &str, id: &str, status: &str, offset: u32) {
    let record = serde_json::to_string(&run(project, id, status, offset)).unwrap();
    insert_record(
        store,
        "INSERT INTO crew_counterexample_runs (id, project_id, scenario_id, scenario_version, record, created_at) VALUES (?1, ?2, 'scenario-1', 1, ?3, ?4)",
        params![id, project, record, at(offset)],
    );
}

fn seed_finding(store: &Store, project: &str, id: &str, state: &str, run: &str, offset: u32) {
    let record = serde_json::to_string(&finding(project, id, state, offset)).unwrap();
    insert_record(
        store,
        "INSERT INTO crew_counterexample_findings (id, project_id, run_id, record, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, project, run, record, at(offset)],
    );
}

fn seed_comparison(store: &Store, project: &str, id: &str, state: ComparisonState) {
    let mut record = comparison(project, id);
    record.state = state;
    store.counterexample_insert_comparison(&record).unwrap();
}

fn bind_reality(store: &Store, project: &str, comparison_id: &str) {
    insert_record(
        store,
        "INSERT INTO crew_reality_runs (id, project_id, title, requirement, base_revision, fixture_digest, criteria_json, time_budget_secs, spend_budget_cents, status, winning_candidate_id, trade_off_summary, created_by, created_at, updated_at) VALUES ('reality-1', ?1, 'Reality', 'Keep identity', 'base', 'fixture', '{}', 60, 100, 'proposed', NULL, '', 'person', ?2, ?2)",
        params![project, at(1)],
    );
    insert_record(
        store,
        "INSERT INTO crew_counterexample_reality_bindings (comparison_id, project_id, reality_run_id, state, binding_digest, record, created_at, updated_at) VALUES (?1, ?2, 'reality-1', 'bound', 'digest', '{}', ?3, ?3)",
        params![comparison_id, project, at(1)],
    );
}

#[test]
fn retention_sweep_clears_findings_before_runs_and_cascades_gate_receipts() {
    let (dir, store) = open();
    let project = add_project(&store, &dir);
    seed_scenario(&store, &project, "scn-old", "superseded", 1);
    seed_scenario(&store, &project, "scn-live", "active", 2);
    seed_run(&store, &project, "run-a", "passed", 1);
    seed_run(&store, &project, "run-b", "passed", 2);
    seed_finding(&store, &project, "find-a", "dismissed", "run-a", 1);
    seed_finding(&store, &project, "find-b", "dismissed", "run-b", 2);
    seed_comparison(&store, &project, "cmp-free", ComparisonState::NoQuestion);
    insert_record(
        &store,
        "INSERT INTO crew_counterexample_gate_receipts (project_id, comparison_id, candidate_id, digest, record, created_at) VALUES (?1, 'cmp-free', 'a', 'd', '{}', ?2)",
        params![project, at(1)],
    );
    let request = |dry_run| CounterexampleRetentionRequest {
        scenarios: Some(1),
        runs: Some(0),
        findings: Some(0),
        comparisons: Some(0),
        dry_run,
    };
    let audit_before = store.list_audit(None, 200).unwrap().len();
    let report = store
        .counterexample_retention(&project, &request(true))
        .unwrap();
    assert!(report.dry_run);
    assert_eq!(report.removed_scenarios, 1);
    assert_eq!(report.removed_findings, 2);
    assert_eq!(report.removed_runs, 2);
    assert_eq!(report.removed_comparisons, 1);
    assert_eq!(count(&store, "crew_counterexample_scenarios", &project), 2);
    assert_eq!(count(&store, "crew_counterexample_findings", &project), 2);
    assert_eq!(count(&store, "crew_counterexample_runs", &project), 2);
    assert_eq!(
        count(&store, "crew_counterexample_comparisons", &project),
        1
    );
    assert_eq!(
        count(&store, "crew_counterexample_gate_receipts", &project),
        1
    );
    assert_eq!(store.list_audit(None, 200).unwrap().len(), audit_before);
    let report = store
        .counterexample_retention(&project, &request(false))
        .unwrap();
    assert!(!report.dry_run);
    assert_eq!(report.removed_scenarios, 1);
    assert_eq!(report.removed_findings, 2);
    assert_eq!(report.removed_runs, 2);
    assert_eq!(report.removed_comparisons, 1);
    assert_eq!(count(&store, "crew_counterexample_scenarios", &project), 1);
    assert_eq!(count(&store, "crew_counterexample_findings", &project), 0);
    assert_eq!(count(&store, "crew_counterexample_runs", &project), 0);
    assert_eq!(
        count(&store, "crew_counterexample_comparisons", &project),
        0
    );
    assert_eq!(
        count(&store, "crew_counterexample_gate_receipts", &project),
        0
    );
    assert!(
        store
            .counterexample_scenario(&project, "scn-live", None)
            .is_ok()
    );
    assert!(
        store
            .counterexample_scenario(&project, "scn-old", None)
            .is_err()
    );
    let audit = store.list_audit(None, 200).unwrap();
    for action in [
        "crew.counterexamples.scenario.retention",
        "crew.counterexamples.finding.retention",
        "crew.counterexamples.run.retention",
        "crew.counterexamples.comparison.retention",
    ] {
        assert!(audit.iter().any(|row| row.action == action), "{action}");
    }
}

#[test]
fn retention_sweep_refuses_protected_rows_and_keeps_them() {
    let (dir, store) = open();
    let project = add_project(&store, &dir);
    seed_scenario(&store, &project, "scenario-1", "superseded", 1);
    seed_scenario(&store, &project, "scn-free", "retired", 3);
    seed_run(&store, &project, "run-protected-a", "passed", 1);
    seed_run(&store, &project, "run-protected-b", "passed", 2);
    seed_run(&store, &project, "run-free", "passed", 3);
    seed_finding(
        &store,
        &project,
        "find-active",
        "open",
        "run-protected-a",
        1,
    );
    seed_finding(
        &store,
        &project,
        "find-a",
        "dismissed",
        "run-protected-a",
        2,
    );
    seed_finding(
        &store,
        &project,
        "find-b",
        "dismissed",
        "run-protected-b",
        3,
    );
    seed_comparison(&store, &project, "cmp-bound", ComparisonState::NoQuestion);
    bind_reality(&store, &project, "cmp-bound");
    let request = |scenarios, runs, comparisons| CounterexampleRetentionRequest {
        scenarios,
        runs,
        findings: None,
        comparisons,
        dry_run: false,
    };
    // Terminal scenario referenced by an active finding is never trimmed.
    assert!(matches!(
        store.counterexample_retention(&project, &request(Some(0), None, None)),
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(count(&store, "crew_counterexample_scenarios", &project), 2);
    assert_eq!(count(&store, "crew_counterexample_findings", &project), 3);
    // Findings still referencing runs protect them; keep=1 cannot trim around two protected runs.
    assert!(matches!(
        store.counterexample_retention(&project, &request(None, Some(1), None)),
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(count(&store, "crew_counterexample_runs", &project), 3);
    // A Reality-bound comparison is protected evidence and keeps its binding.
    assert!(matches!(
        store.counterexample_retention(&project, &request(None, None, Some(0))),
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(
        count(&store, "crew_counterexample_comparisons", &project),
        1
    );
    assert_eq!(
        count(&store, "crew_counterexample_reality_bindings", &project),
        1
    );
}
