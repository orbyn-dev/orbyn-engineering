use orbyn_contracts::{
    AutonomousJobStatus, AutonomousMaintenanceJob, AutonomousMaintenanceMode,
    AutonomousMaintenancePolicy, AutonomousWorkflow,
};

use crate::error::CoreError;
use crate::testing::TempDir;
use crate::{NewProject, Store};

fn add_project(store: &Store, path: &str, name: &str, trusted: bool) -> String {
    let p = store
        .add_project(NewProject {
            path,
            name,
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    if trusted {
        store.trust_project(&p.id, "tester").unwrap();
    }
    p.id
}

fn open_trusted_store(dir: &TempDir, epoch: &str) -> (Store, String) {
    let store = Store::open(&dir.path().join("maintenance.sqlite3"), epoch).unwrap();
    let id = add_project(&store, "/repo", "repo", true);
    (store, id)
}

fn sample_policy(project_id: &str, mode: AutonomousMaintenanceMode) -> AutonomousMaintenancePolicy {
    AutonomousMaintenancePolicy {
        project_id: project_id.to_owned(),
        mode,
        enabled_workflows: vec![AutonomousWorkflow::Counterexamples],
        allowed_paths: vec!["crates/".into()],
        allowed_tools: vec!["cargo_test".into()],
        allowed_roles: vec!["verifier".into()],
        approved_runner_digest: Some("sha256:runner".into()),
        max_concurrency: 1,
        time_budget_secs: 300,
        cost_budget_cents: 100,
        quiet_hours_start: Some(1),
        quiet_hours_end: Some(5),
        continuous_interval_secs: None,
        paused: false,
        revoked: false,
        policy_version: "v1".into(),
        updated_at: "2026-12-29T00:00:00Z".into(),
    }
}

fn sample_job(
    project_id: &str,
    job_key: &str,
    status: AutonomousJobStatus,
    feature_key: Option<&str>,
) -> AutonomousMaintenanceJob {
    AutonomousMaintenanceJob {
        job_key: job_key.to_owned(),
        project_id: project_id.to_owned(),
        workflow: AutonomousWorkflow::BugImmunity,
        source_revision: "rev-1".into(),
        trigger_origin: "reproducible_regression".into(),
        parent_job_key: None,
        feature_key: feature_key.map(str::to_owned),
        status,
        provisional_only: false,
        had_external_side_effect: false,
        receipt_confirmed: false,
        spent_time_secs: 0,
        spent_cost_cents: 0,
        summary: "initial".into(),
        escalation_reason: None,
        created_at: "2026-12-29T00:00:00Z".into(),
        updated_at: "2026-12-29T00:00:00Z".into(),
    }
}

#[test]
fn policy_absent_by_default_and_round_trips_on_upsert() {
    let dir = TempDir::new();
    let (store, project_id) = open_trusted_store(&dir, "e1");
    assert_eq!(store.get_maintenance_policy(&project_id).unwrap(), None);

    let first = sample_policy(&project_id, AutonomousMaintenanceMode::Observe);
    store
        .upsert_maintenance_policy(&project_id, &first, "person")
        .unwrap();
    assert_eq!(
        store.get_maintenance_policy(&project_id).unwrap(),
        Some(first)
    );

    let mut updated = sample_policy(&project_id, AutonomousMaintenanceMode::Autonomous);
    updated.policy_version = "v2".into();
    updated.paused = true;
    store
        .upsert_maintenance_policy(&project_id, &updated, "person")
        .unwrap();
    assert_eq!(
        store.get_maintenance_policy(&project_id).unwrap(),
        Some(updated)
    );

    let untrusted_id = add_project(&store, "/untrusted", "untrusted", false);
    assert!(matches!(
        store.get_maintenance_policy(&untrusted_id),
        Err(CoreError::FolderUntrusted)
    ));
}

#[test]
fn insert_or_coalesce_job_deduplicates_atomically() {
    let dir = TempDir::new();
    let (store, project_id) = open_trusted_store(&dir, "e1");
    let job = sample_job(&project_id, "key-1", AutonomousJobStatus::Queued, None);

    let (inserted, created) = store.insert_or_coalesce_maintenance_job(&job).unwrap();
    assert!(created);
    assert_eq!(inserted, job);

    let mut dup = job.clone();
    dup.summary = "duplicate-should-not-overwrite".into();
    dup.status = AutonomousJobStatus::Running;
    let (existing, created_again) = store.insert_or_coalesce_maintenance_job(&dup).unwrap();
    assert!(!created_again);
    assert_eq!(existing, job);
    assert_eq!(store.list_maintenance_jobs(&project_id).unwrap().len(), 1);

    let other_id = add_project(&store, "/repo-b", "repo-b", true);
    let cross = sample_job(&other_id, "key-1", AutonomousJobStatus::Queued, None);
    assert!(matches!(
        store.insert_or_coalesce_maintenance_job(&cross),
        Err(CoreError::Invalid(_))
    ));
}

#[test]
fn cancel_active_jobs_cancels_only_active_rows() {
    let dir = TempDir::new();
    let (store, project_id) = open_trusted_store(&dir, "e1");
    for (key, status) in [
        ("q", AutonomousJobStatus::Queued),
        ("r", AutonomousJobStatus::Running),
        ("d", AutonomousJobStatus::Deferred),
        ("c", AutonomousJobStatus::Completed),
        ("p", AutonomousJobStatus::PausedUncertainEffect),
    ] {
        let job = sample_job(&project_id, key, status, None);
        store.insert_or_coalesce_maintenance_job(&job).unwrap();
    }

    let other_id = add_project(&store, "/repo-other", "repo-other", true);
    let other_job = sample_job(&other_id, "other-q", AutonomousJobStatus::Queued, None);
    store
        .insert_or_coalesce_maintenance_job(&other_job)
        .unwrap();

    let cancelled = store
        .cancel_active_maintenance_jobs(&project_id, "emergency pause", "2026-12-29T01:00:00Z")
        .unwrap();
    assert_eq!(cancelled, 3);
    assert_eq!(
        store.list_maintenance_jobs(&other_id).unwrap()[0].status,
        AutonomousJobStatus::Queued
    );

    let jobs = store.list_maintenance_jobs(&project_id).unwrap();
    let by_key = |k: &str| jobs.iter().find(|j| j.job_key == k).unwrap().clone();
    assert_eq!(by_key("q").status, AutonomousJobStatus::Cancelled);
    assert_eq!(
        by_key("q").escalation_reason.as_deref(),
        Some("emergency pause")
    );
    assert_eq!(by_key("r").status, AutonomousJobStatus::Cancelled);
    assert_eq!(by_key("d").status, AutonomousJobStatus::Cancelled);
    assert_eq!(by_key("c").status, AutonomousJobStatus::Completed);
    assert_eq!(
        by_key("p").status,
        AutonomousJobStatus::PausedUncertainEffect
    );
}

#[test]
fn startup_reconciliation_pauses_uncertain_effects_and_requeues_safe_jobs() {
    let dir = TempDir::new();
    let (store, project_id) = open_trusted_store(&dir, "e1");

    let uncertain = sample_job(&project_id, "uncertain", AutonomousJobStatus::Running, None);
    let safe = sample_job(&project_id, "safe", AutonomousJobStatus::Running, None);
    let settled_ext = sample_job(
        &project_id,
        "settled-ext",
        AutonomousJobStatus::Running,
        None,
    );
    let settled_no_ext = sample_job(
        &project_id,
        "settled-no-ext",
        AutonomousJobStatus::Running,
        None,
    );
    for j in [&uncertain, &safe, &settled_ext, &settled_no_ext] {
        store.insert_or_coalesce_maintenance_job(j).unwrap();
    }
    store
        .update_maintenance_job_state(
            &project_id,
            "uncertain",
            AutonomousJobStatus::Running,
            true,
            false,
            12,
            5,
            "pushed branch, receipt missing",
            None,
            "2026-12-29T00:05:00Z",
        )
        .unwrap();
    store
        .update_maintenance_job_state(
            &project_id,
            "settled-ext",
            AutonomousJobStatus::Running,
            true,
            true,
            15,
            6,
            "receipt confirmed with external effect",
            None,
            "2026-12-29T00:05:00Z",
        )
        .unwrap();
    store
        .update_maintenance_job_state(
            &project_id,
            "settled-no-ext",
            AutonomousJobStatus::Running,
            false,
            true,
            8,
            2,
            "receipt confirmed without external effect",
            None,
            "2026-12-29T00:05:00Z",
        )
        .unwrap();

    let changed = store
        .reconcile_maintenance_jobs_on_startup("2026-12-29T00:10:00Z")
        .unwrap();
    assert_eq!(changed, 4);

    let jobs = store.list_maintenance_jobs(&project_id).unwrap();
    let by_key = |k: &str| jobs.iter().find(|j| j.job_key == k).unwrap().clone();
    assert_eq!(
        by_key("uncertain").status,
        AutonomousJobStatus::PausedUncertainEffect
    );
    assert!(by_key("uncertain").escalation_reason.is_some());
    assert_eq!(by_key("safe").status, AutonomousJobStatus::Queued);
    assert_eq!(by_key("settled-ext").status, AutonomousJobStatus::Completed);
    assert_eq!(
        by_key("settled-no-ext").status,
        AutonomousJobStatus::Completed
    );
}

#[test]
fn count_repairs_for_feature_rev_persists_across_reopen() {
    let dir = TempDir::new();
    let path = dir.path().join("maintenance.sqlite3");
    let (store, project_id) = open_trusted_store(&dir, "e1");

    for (key, status, provisional, rev) in [
        ("r1", AutonomousJobStatus::Completed, false, "rev-1"),
        ("r2", AutonomousJobStatus::Running, false, "rev-1"),
        ("blk", AutonomousJobStatus::Blocked, false, "rev-1"),
        ("esc", AutonomousJobStatus::Escalated, false, "rev-1"),
        ("prov", AutonomousJobStatus::Completed, true, "rev-1"),
        ("other-rev", AutonomousJobStatus::Completed, false, "rev-2"),
    ] {
        let mut job = sample_job(&project_id, key, status, Some("auth"));
        job.provisional_only = provisional;
        job.source_revision = rev.into();
        store.insert_or_coalesce_maintenance_job(&job).unwrap();
    }
    assert_eq!(
        store
            .count_autonomous_repairs_for_feature_rev(
                &project_id,
                AutonomousWorkflow::BugImmunity,
                "auth",
                "rev-1"
            )
            .unwrap(),
        2
    );
    assert_eq!(
        store
            .count_autonomous_repairs_for_feature_rev(
                &project_id,
                AutonomousWorkflow::Counterexamples,
                "auth",
                "rev-1"
            )
            .unwrap(),
        0
    );
    drop(store);

    let reopened = Store::open(&path, "e2").unwrap();
    assert_eq!(
        reopened
            .count_autonomous_repairs_for_feature_rev(
                &project_id,
                AutonomousWorkflow::BugImmunity,
                "auth",
                "rev-1"
            )
            .unwrap(),
        2
    );
    assert_eq!(
        reopened
            .count_autonomous_repairs_for_feature_rev(
                &project_id,
                AutonomousWorkflow::BugImmunity,
                "auth",
                "rev-2"
            )
            .unwrap(),
        1
    );

    reopened
        .upsert_maintenance_policy(
            &project_id,
            &sample_policy(&project_id, AutonomousMaintenanceMode::Observe),
            "person",
        )
        .unwrap();
    reopened.delete_project(&project_id).unwrap();
    let policies: i64 = reopened
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM crew_maintenance_policies WHERE project_id = ?1",
            [&project_id],
            |r| r.get(0),
        )
        .unwrap();
    let jobs: i64 = reopened
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM crew_maintenance_jobs WHERE project_id = ?1",
            [&project_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!((policies, jobs), (0, 0));
}

#[test]
fn pending_claim_rechecks_version_revocation_capacity_and_snapshot_atomically() {
    use AutonomousJobStatus as Status;
    let dir = TempDir::new();
    let (store, id) = open_trusted_store(&dir, "claim");
    let mut policy = sample_policy(&id, AutonomousMaintenanceMode::Autonomous);
    policy.enabled_workflows = vec![AutonomousWorkflow::BugImmunity];
    let first = sample_job(&id, "claim-1", Status::Queued, None);
    let second = sample_job(&id, "claim-2", Status::Deferred, None);
    for job in [&first, &second] {
        store.insert_or_coalesce_maintenance_job(job).unwrap();
    }
    let claim = |job, version| {
        store
            .transition_pending_maintenance_job(
                job,
                version,
                Status::Running,
                "claim",
                None,
                12 * 3600,
            )
            .unwrap()
    };
    assert!(!claim(&first, "v1"));
    store
        .upsert_maintenance_policy(&id, &policy, "person")
        .unwrap();
    assert!(!claim(&first, "obsolete"));
    policy.revoked = true;
    store
        .upsert_maintenance_policy(&id, &policy, "person")
        .unwrap();
    assert!(!claim(&first, "v1"));
    policy.revoked = false;
    store
        .upsert_maintenance_policy(&id, &policy, "person")
        .unwrap();
    assert!(claim(&first, "v1"));
    assert!(!claim(&first, "v1"));
    assert!(!claim(&second, "v1"));
    store
        .settle_maintenance_job(
            &id,
            &first.job_key,
            Status::Blocked,
            false,
            policy.time_budget_secs,
            0,
            "failed",
            None,
            "2026-12-29T12:05:00Z",
        )
        .unwrap();
    assert!(!claim(&second, "v1"));
    policy.time_budget_secs += 1;
    policy.policy_version = "v2".into();
    store
        .upsert_maintenance_policy(&id, &policy, "person")
        .unwrap();
    assert!(!claim(&second, "v1"));
    assert!(claim(&second, "v2"));
    store
        .cancel_active_maintenance_jobs(&id, "cancelled", "2026-12-29T12:06:00Z")
        .unwrap();
    assert!(!claim(&second, "v2"));
    assert!(
        store
            .list_maintenance_jobs(&id)
            .unwrap()
            .iter()
            .any(|j| j.job_key == second.job_key && j.status == Status::Cancelled)
    );
}

#[test]
fn repair_claim_requires_mutation_permission_and_charges_only_the_winner() {
    use AutonomousJobStatus as Status;
    let dir = TempDir::new();
    let (store, id) = open_trusted_store(&dir, "repair-claim");
    let mut policy = sample_policy(&id, AutonomousMaintenanceMode::Observe);
    let mut job = sample_job(&id, "repair", Status::Queued, Some("scenario"));
    job.workflow = AutonomousWorkflow::Counterexamples;
    store.insert_or_coalesce_maintenance_job(&job).unwrap();
    let claim = || {
        store
            .transition_pending_maintenance_job(
                &job,
                "v1",
                Status::Running,
                "dispatch",
                None,
                12 * 3600,
            )
            .unwrap()
    };
    store
        .upsert_maintenance_policy(&id, &policy, "person")
        .unwrap();
    assert!(!claim());
    policy.mode = AutonomousMaintenanceMode::Autonomous;
    store
        .upsert_maintenance_policy(&id, &policy, "person")
        .unwrap();
    assert!(claim());
    assert!(!claim());
    let running = store.list_maintenance_jobs(&id).unwrap().pop().unwrap();
    assert!(running.had_external_side_effect);
    assert_eq!((running.spent_time_secs, running.spent_cost_cents), (1, 1));
    store
        .cancel_active_maintenance_jobs(&id, "stop", "2026-12-29T12:05:00Z")
        .unwrap();
    assert!(!claim());
    assert_eq!(
        store.list_maintenance_jobs(&id).unwrap()[0].status,
        Status::Cancelled
    );
}

#[test]
fn resolve_interrupted_effect_is_exact_atomic_and_never_verifies_or_replays() {
    use AutonomousJobStatus as Status;
    let dir = TempDir::new();
    let (store, id) = open_trusted_store(&dir, "e1");
    let other = add_project(&store, "/other", "other", true);
    let mut policy = sample_policy(&id, AutonomousMaintenanceMode::Continuous);
    policy.paused = true;
    store
        .upsert_maintenance_policy(&id, &policy, "person")
        .unwrap();
    for (project, key, status) in [
        (&id, "confirm", Status::PausedUncertainEffect),
        (&id, "discard", Status::PausedUncertainEffect),
        (&id, "unrelated", Status::PausedUncertainEffect),
        (&other, "foreign", Status::PausedUncertainEffect),
        (&id, "running", Status::Running),
    ] {
        let mut job = sample_job(project, key, status, None);
        job.had_external_side_effect = true;
        job.spent_cost_cents = 7;
        store.insert_or_coalesce_maintenance_job(&job).unwrap();
    }
    let read = |key: &str| {
        store
            .list_maintenance_jobs(&id)
            .unwrap()
            .into_iter()
            .find(|j| j.job_key == key)
            .unwrap()
    };
    let untouched = read("unrelated");
    assert!(
        store
            .settle_maintenance_job(
                &id,
                "unrelated",
                Status::Completed,
                true,
                0,
                0,
                "late",
                None,
                "now"
            )
            .is_err()
    );
    let audit_count = || {
        store
            .list_audit_by_action("crew.maintenance.resolve_interrupted_effect", None, 10)
            .unwrap()
            .len()
    };
    let reject = |snapshot, key: &str, discard| {
        assert!(
            store
                .resolve_maintenance_effect(snapshot, key, discard, "bad", "now")
                .is_err()
        );
    };
    let current = || store.get_maintenance_policy(&id).unwrap().unwrap();
    for key in ["foreign", "running", "missing"] {
        reject(&policy, key, false);
        assert_eq!(current(), policy);
        assert_eq!(audit_count(), 0);
    }
    let resumed = store
        .resolve_maintenance_effect(&policy, "confirm", false, "v2", "now")
        .unwrap();
    assert_eq!(audit_count(), 1);
    assert!(!resumed.paused);
    let confirmed = read("confirm");
    assert_eq!(confirmed.status, Status::Cancelled);
    assert!(confirmed.receipt_confirmed);
    assert_eq!(confirmed.spent_cost_cents, 7);
    assert!(confirmed.summary.ends_with("initial"));
    assert!(
        store
            .update_maintenance_job_state(
                &id,
                "confirm",
                Status::Queued,
                false,
                false,
                0,
                0,
                "late",
                None,
                "now"
            )
            .is_err()
    );
    assert_eq!(read("running").status, Status::Running);
    assert_eq!(read("unrelated"), untouched);
    reject(&resumed, "confirm", true);
    reject(&policy, "discard", true);
    assert_eq!(current(), resumed);
    assert_eq!(audit_count(), 1);
    let revoked = store
        .resolve_maintenance_effect(&resumed, "discard", true, "v3", "later")
        .unwrap();
    assert_eq!(audit_count(), 2);
    assert!(revoked.revoked);
    assert_eq!(read("discard").status, Status::Cancelled);
    assert!(!read("discard").receipt_confirmed);
    assert_eq!(read("running").status, Status::Cancelled);
    assert_eq!(read("unrelated"), untouched);
    assert_eq!(
        store
            .reconcile_maintenance_jobs_on_startup("again")
            .unwrap(),
        0
    );
    assert_eq!(read("confirm"), confirmed);
}
