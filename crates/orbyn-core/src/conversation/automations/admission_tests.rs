use std::collections::BTreeSet;
use std::sync::{Arc, Barrier};

use orbyn_contracts::{
    AlwaysOnObservationKind, CrewBotConfig, CrewBotRole, CrewWorkflow, CrewWorkflowBinding,
    CrewWorkflowCheck, CrewWorkflowRole, CrewWorkflowStep, CrewWorkflowStepKind,
    ProjectCrewProfile, ProjectCrewProfileState, RecordObservationRequest, ScheduledTask,
    TaskSchedule, UpsertTask, WorkspaceSetup,
};

use super::admission::{
    AdmittedTriggerFire, TriggerSourceKind, WorkflowAdmissionOutcome, WorkflowAdmissionRequest,
    canonical_dedupe_key,
};
use super::schedule::next_after_fire;
use crate::app::{Core, CoreConfig};
use crate::crew::always_on::ObservationSink;
use crate::store::{NewProject, crew_workflow_revision};
use crate::testing::{TempDir, library};
use crate::util::parse_time;

fn open_core(dir: &TempDir) -> Core {
    let mut cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    cfg.engines.lookup_latest = false;
    Core::open(cfg).unwrap()
}

async fn open_core_with_workspace(dir: &TempDir) -> Core {
    let root = library(&dir.path().join("library"));
    let core = open_core(dir);
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    core
}

fn add_trusted_project(core: &Core, dir: &TempDir, name: &str) -> String {
    let repo = dir.path().join(name);
    std::fs::create_dir_all(&repo).unwrap();
    let repo_str = repo.to_string_lossy();
    let project = core
        .store
        .add_project(NewProject {
            name,
            path: &repo_str,
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    project.id
}

fn save_interval_task(core: &Core, project_id: &str, name: &str) -> ScheduledTask {
    core.save_task(
        UpsertTask {
            id: None,
            project_id: project_id.to_owned(),
            thread_id: None,
            name: name.to_owned(),
            prompt: "Run deterministic workflow check".into(),
            engine: "claude".into(),
            model: None,
            permission_mode: None,
            schedule: TaskSchedule {
                kind: "interval".into(),
                every_minutes: Some(15),
                time: None,
                weekdays: Vec::new(),
                utc_offset_minutes: 0,
                after_thread: None,
                only_on_success: false,
            },
            prerequisite: None,
            crew_workflow: None,
            signature: None,
            secret: None,
            filters: Vec::new(),
            dedupe: None,
            max_age_seconds: None,
            timestamp_path: None,
        },
        "user",
    )
    .unwrap()
}

fn save_workflow_and_roster(core: &Core, project_id: &str) -> CrewWorkflowBinding {
    let bot = |id: &str, role: CrewBotRole| CrewBotConfig {
        id: id.into(),
        name: id.into(),
        role,
        provider: "claude".into(),
        enabled: true,
        ..Default::default()
    };
    let mut profile = ProjectCrewProfile::unconfigured(project_id);
    profile.state = ProjectCrewProfileState::Ready;
    profile.roster = vec![
        bot("builder-1", CrewBotRole::Builder),
        bot("tester-1", CrewBotRole::Tester),
        bot("reviewer-1", CrewBotRole::Reviewer),
    ];
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();

    let steps = vec![
        CrewWorkflowStep {
            id: "fix".into(),
            label: "Fix".into(),
            kind: CrewWorkflowStepKind::Work,
            role: CrewWorkflowRole::Builder,
            depends_on: Vec::new(),
            review: false,
            review_kind: None,
            check: None,
            prompt_template: Some("For {objective}: fix".into()),
        },
        CrewWorkflowStep {
            id: "check".into(),
            label: "Check".into(),
            kind: CrewWorkflowStepKind::Check,
            role: CrewWorkflowRole::Tester,
            depends_on: vec!["fix".into()],
            review: false,
            review_kind: None,
            check: Some(CrewWorkflowCheck {
                kind: "project".into(),
                commands: vec!["cargo test".into()],
            }),
            prompt_template: Some("For {objective}: check".into()),
        },
        CrewWorkflowStep {
            id: "review".into(),
            label: "Review".into(),
            kind: CrewWorkflowStepKind::Review,
            role: CrewWorkflowRole::Reviewer,
            depends_on: vec!["fix".into(), "check".into()],
            review: true,
            review_kind: Some("independent".into()),
            check: None,
            prompt_template: Some("For {objective}: review".into()),
        },
    ];
    let name = "CI Triage";
    let revision = crew_workflow_revision(name, &steps);
    let workflow = CrewWorkflow {
        id: "wf-ci-triage".into(),
        project_id: project_id.to_owned(),
        name: name.into(),
        version: 1,
        revision: revision.clone(),
        steps,
        created_at: "2026-12-20T00:00:00Z".into(),
        updated_at: "2026-12-20T00:00:00Z".into(),
    };
    core.store.insert_crew_workflow(&workflow).unwrap();
    CrewWorkflowBinding {
        workflow_id: workflow.id,
        workflow_version: workflow.version,
        workflow_revision: revision,
        objective_template: None,
    }
}

fn base_request(
    project_id: &str,
    task_id: &str,
    source_kind: TriggerSourceKind,
    occurrence_key: &str,
    workflow_binding: Option<CrewWorkflowBinding>,
) -> WorkflowAdmissionRequest {
    WorkflowAdmissionRequest {
        project_id: project_id.to_owned(),
        task_id: task_id.to_owned(),
        source_kind,
        occurrence_key: occurrence_key.to_owned(),
        workflow_binding,
        trust_verified: true,
        prerequisite_met: true,
        now_ms: 1_797_800_000_000,
    }
}

#[tokio::test]
async fn all_five_trigger_kinds_route_through_single_admission_path_and_dedupe() {
    let dir = TempDir::new();
    let core = open_core_with_workspace(&dir).await;
    let project_id = add_trusted_project(&core, &dir, "admission-all-kinds");
    let binding = save_workflow_and_roster(&core, &project_id);
    let task = save_interval_task(&core, &project_id, "All Kinds Task");

    let kinds = [
        (TriggerSourceKind::Manual, "manual-req-1"),
        (TriggerSourceKind::Issue, "issue-4442-opened"),
        (TriggerSourceKind::FailedThread, "thread-9:run-3"),
        (TriggerSourceKind::Webhook, "gh-delivery-abc"),
        (TriggerSourceKind::Timed, "slot:1797800000"),
    ];

    let mut seen_keys = BTreeSet::new();
    for (idx, (kind, occurrence)) in kinds.iter().enumerate() {
        let req = base_request(
            &project_id,
            &task.id,
            *kind,
            occurrence,
            Some(binding.clone()),
        );
        let first = core
            .admit_and_fire_workflow_trigger(&req, &task, "Run check")
            .await
            .unwrap();
        let dedupe_key = match first {
            AdmittedTriggerFire::Started { dedupe_key, .. } => dedupe_key,
            other => panic!("expected Started for {kind:?}, got {other:?}"),
        };
        assert_eq!(dedupe_key, canonical_dedupe_key(&req));
        assert!(seen_keys.insert(dedupe_key.clone()));

        // Duplicate delivery for the same occurrence must be skipped with 0 extra threads/runs.
        let second = core
            .admit_and_fire_workflow_trigger(&req, &task, "Run check")
            .await
            .unwrap();
        assert_eq!(
            second,
            AdmittedTriggerFire::NotAdmitted(WorkflowAdmissionOutcome::DuplicateSkipped {
                dedupe_key,
            })
        );
        assert_eq!(
            core.store.list_all_threads(&project_id).unwrap().len(),
            idx + 1,
            "duplicate delivery for {kind:?} must not create an extra thread"
        );
    }

    assert_eq!(seen_keys.len(), 5);
    assert_eq!(core.task_runs(&task.id).unwrap().len(), 5);
}

#[tokio::test]
async fn crash_and_restart_recovery_does_not_readmit_same_occurrence() {
    let dir = TempDir::new();
    let (project_id, task, req, first_key) = {
        let core = open_core_with_workspace(&dir).await;
        let project_id = add_trusted_project(&core, &dir, "restart-safe");
        let binding = save_workflow_and_roster(&core, &project_id);
        let task = save_interval_task(&core, &project_id, "Restart Task");
        let req = base_request(
            &project_id,
            &task.id,
            TriggerSourceKind::Webhook,
            "delivery-restart-1",
            Some(binding),
        );
        let first = core
            .admit_and_fire_workflow_trigger(&req, &task, "Run once")
            .await
            .unwrap();
        let key = match first {
            AdmittedTriggerFire::Started { dedupe_key, .. } => dedupe_key,
            other => panic!("expected Started, got {other:?}"),
        };
        assert!(core.workflow_trigger_admitted(&req).unwrap());
        assert_eq!(core.store.list_all_threads(&project_id).unwrap().len(), 1);
        (project_id, task, req, key)
    };

    // Reopen Core from the same SQLite database (simulating daemon restart).
    let reopened = open_core(&dir);
    assert!(reopened.workflow_trigger_admitted(&req).unwrap());
    let after_restart = reopened
        .admit_and_fire_workflow_trigger(&req, &task, "Run once")
        .await
        .unwrap();
    assert_eq!(
        after_restart,
        AdmittedTriggerFire::NotAdmitted(WorkflowAdmissionOutcome::DuplicateSkipped {
            dedupe_key: first_key,
        })
    );
    assert_eq!(
        reopened.store.list_all_threads(&project_id).unwrap().len(),
        1,
        "restarted daemon must not create a second thread"
    );
    assert_eq!(reopened.task_runs(&task.id).unwrap().len(), 1);

    // Timed slot recovery: even if a timed task's due slot is replayed after restart,
    // durable admission blocks a second thread creation.
    let slot = crate::util::unix_now() - 60;
    reopened.store.save_task(&task, Some(slot), None).unwrap();
    reopened.run_due_tasks().await;
    assert_eq!(
        reopened.store.list_all_threads(&project_id).unwrap().len(),
        2
    );

    drop(reopened);
    let reopened_again = open_core(&dir);
    reopened_again
        .store
        .save_task(&task, Some(slot), None)
        .unwrap();
    reopened_again.run_due_tasks().await;
    assert_eq!(
        reopened_again
            .store
            .list_all_threads(&project_id)
            .unwrap()
            .len(),
        2,
        "replayed timed slot after restart must not create a third thread"
    );
}

#[test]
fn concurrent_starts_racing_same_occurrence_admit_exactly_once() {
    let dir = TempDir::new();
    let core = Arc::new(open_core(&dir));
    let project_id = add_trusted_project(&core, &dir, "concurrent-race");
    let binding = save_workflow_and_roster(&core, &project_id);
    let req = base_request(
        &project_id,
        "task-race-1",
        TriggerSourceKind::Issue,
        "issue-4442-race",
        Some(binding),
    );
    let expected_key = canonical_dedupe_key(&req);
    let barrier = Arc::new(Barrier::new(2));

    let outcomes: Vec<WorkflowAdmissionOutcome> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(2);
        for _ in 0..2 {
            let core = Arc::clone(&core);
            let barrier = Arc::clone(&barrier);
            let req = req.clone();
            handles.push(scope.spawn(move || {
                barrier.wait();
                core.admit_workflow_trigger(&req).unwrap()
            }));
        }
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let admitted = outcomes
        .iter()
        .filter(|o| matches!(o, WorkflowAdmissionOutcome::Admitted { dedupe_key } if dedupe_key == &expected_key))
        .count();
    let duplicates = outcomes
        .iter()
        .filter(|o| matches!(o, WorkflowAdmissionOutcome::DuplicateSkipped { dedupe_key } if dedupe_key == &expected_key))
        .count();
    assert_eq!(admitted, 1, "expected exactly 1 Admitted, got {outcomes:?}");
    assert_eq!(
        duplicates, 1,
        "expected exactly 1 DuplicateSkipped, got {outcomes:?}"
    );
}

#[test]
fn dst_transitions_and_missed_windows_admit_each_slot_once() {
    let dir = TempDir::new();
    let core = open_core(&dir);
    let project_id = add_trusted_project(&core, &dir, "dst-windows");

    // 1. DST fall-back repeated hour (US 2026-11-01): 01:30 EDT (-240) -> 01:00 EST (-300).
    let fixed_est = TaskSchedule {
        kind: "fixed_time".into(),
        every_minutes: None,
        time: Some("01:30".into()),
        weekdays: Vec::new(),
        utc_offset_minutes: -300,
        after_thread: None,
        only_on_success: false,
    };
    let slot_edt = parse_time("2026-11-01T01:30:00-04:00").unwrap();
    let now_est = parse_time("2026-11-01T01:00:00-05:00").unwrap();
    let next_slot = next_after_fire(&fixed_est, slot_edt, now_est)
        .unwrap()
        .unwrap();
    // Next slot is 2026-11-02T01:30:00-05:00 (25 hours later, not 1 hour later).
    assert_eq!(next_slot - slot_edt, 25 * 3600);

    // 2. DST spring-forward skipped hour (US 2026-03-08): 02:30 EST (-300) -> EDT (-240).
    let fixed_edt = TaskSchedule {
        kind: "fixed_time".into(),
        every_minutes: None,
        time: Some("02:30".into()),
        weekdays: Vec::new(),
        utc_offset_minutes: -240,
        after_thread: None,
        only_on_success: false,
    };
    let slot_spring = parse_time("2026-03-08T02:30:00-05:00").unwrap();
    let next_spring = next_after_fire(&fixed_edt, slot_spring, slot_spring)
        .unwrap()
        .unwrap();
    assert_eq!(next_spring - slot_spring, 23 * 3600);

    // 3. Missed interval windows collapse to one catch-up admission and advance on-grid.
    let interval = TaskSchedule {
        kind: "interval".into(),
        every_minutes: Some(15),
        time: None,
        weekdays: Vec::new(),
        utc_offset_minutes: 0,
        after_thread: None,
        only_on_success: false,
    };
    let missed_due = 1_800_000_000i64;
    let wake_now = missed_due + 5 * 900 + 42;
    let next_grid = next_after_fire(&interval, missed_due, wake_now)
        .unwrap()
        .unwrap();
    assert_eq!(next_grid, missed_due + 6 * 900);

    // Route the missed slot through durable admission twice: admitted once, then skipped.
    let req = base_request(
        &project_id,
        "task-dst",
        TriggerSourceKind::Timed,
        &format!("slot:{missed_due}"),
        None,
    );
    assert!(matches!(
        core.admit_workflow_trigger(&req).unwrap(),
        WorkflowAdmissionOutcome::Admitted { .. }
    ));
    assert!(matches!(
        core.admit_workflow_trigger(&req).unwrap(),
        WorkflowAdmissionOutcome::DuplicateSkipped { .. }
    ));
}

#[tokio::test]
async fn revoked_trust_workflow_drift_and_unmet_condition_create_zero_threads_and_runs() {
    let dir = TempDir::new();
    let core = open_core_with_workspace(&dir).await;
    let project_id = add_trusted_project(&core, &dir, "refusal-checks");
    let binding = save_workflow_and_roster(&core, &project_id);
    let task = save_interval_task(&core, &project_id, "Guarded Task");

    // 1. trust_verified = false -> RefusedTrustRevoked, 0 threads, 0 runs.
    let mut untrusted_req = base_request(
        &project_id,
        &task.id,
        TriggerSourceKind::Manual,
        "occ-untrusted-flag",
        Some(binding.clone()),
    );
    untrusted_req.trust_verified = false;
    assert_eq!(
        core.admit_and_fire_workflow_trigger(&untrusted_req, &task, "Should not run")
            .await
            .unwrap(),
        AdmittedTriggerFire::NotAdmitted(WorkflowAdmissionOutcome::RefusedTrustRevoked)
    );

    // 2. Unmet prerequisite/condition -> SkippedCondition, 0 threads, 0 runs.
    let mut skipped_req = base_request(
        &project_id,
        &task.id,
        TriggerSourceKind::Timed,
        "occ-unmet-prereq",
        Some(binding.clone()),
    );
    skipped_req.prerequisite_met = false;
    assert!(matches!(
        core.admit_and_fire_workflow_trigger(&skipped_req, &task, "Should not run")
            .await
            .unwrap(),
        AdmittedTriggerFire::NotAdmitted(WorkflowAdmissionOutcome::SkippedCondition { .. })
    ));

    // 3. Workflow binding drift (stale revision) -> RefusedWorkflowDrift, 0 threads, 0 runs.
    let mut drifted_binding = binding.clone();
    drifted_binding.workflow_revision = "stale-revision-sha".into();
    let drifted_req = base_request(
        &project_id,
        &task.id,
        TriggerSourceKind::Issue,
        "occ-workflow-drift",
        Some(drifted_binding),
    );
    assert!(matches!(
        core.admit_and_fire_workflow_trigger(&drifted_req, &task, "Should not run")
            .await
            .unwrap(),
        AdmittedTriggerFire::NotAdmitted(WorkflowAdmissionOutcome::RefusedWorkflowDrift { .. })
    ));

    // 4. Live project trust revoked in DB (even when caller passed trust_verified = true) -> RefusedTrustRevoked.
    core.store.untrust_project_for_test(&project_id);
    let live_revoked_req = base_request(
        &project_id,
        &task.id,
        TriggerSourceKind::Webhook,
        "occ-live-revoked",
        Some(binding.clone()),
    );
    assert_eq!(
        core.admit_and_fire_workflow_trigger(&live_revoked_req, &task, "Should not run")
            .await
            .unwrap(),
        AdmittedTriggerFire::NotAdmitted(WorkflowAdmissionOutcome::RefusedTrustRevoked)
    );

    // Verify ZERO threads created, ZERO task runs recorded, and none of the refused/skipped
    // keys were durably claimed.
    assert!(core.store.list_all_threads(&project_id).unwrap().is_empty());
    assert!(core.task_runs(&task.id).unwrap().is_empty());
    assert!(!core.workflow_trigger_admitted(&live_revoked_req).unwrap());
    assert!(!core.workflow_trigger_admitted(&skipped_req).unwrap());

    // Restoring trust allows the previously refused occurrence to be admitted cleanly.
    core.store.trust_project(&project_id, "test").unwrap();
    assert!(matches!(
        core.admit_workflow_trigger(&live_revoked_req).unwrap(),
        WorkflowAdmissionOutcome::Admitted { .. }
    ));
}

#[test]
fn always_on_observation_remains_strictly_read_only_and_never_dispatches() {
    let dir = TempDir::new();
    let core = open_core(&dir);
    let project_id = add_trusted_project(&core, &dir, "always-on-readonly");
    let task = save_interval_task(&core, &project_id, "Never Dispatched By AlwaysOn");

    let req = RecordObservationRequest {
        kind: AlwaysOnObservationKind::CiFailure,
        source_key: "github:ci/rust-test".into(),
        revision: "deadbeef".into(),
        dedup_key: "ci:rust-test:main".into(),
        summary: "CI test failed".into(),
        owned_paths: vec!["crates/orbyn-core/src/lib.rs".into()],
        evidence_uri: None,
        status: None,
    };

    let obs = core
        .record_observation(&project_id, req.clone(), Some("2026-12-20T01:00:00Z"))
        .unwrap();
    let obs_dup = core
        .record_observation(&project_id, req, Some("2026-12-20T01:05:00Z"))
        .unwrap();
    assert_eq!(obs.id, obs_dup.id);
    core.resolve_observation(
        &project_id,
        "ci:rust-test:main",
        Some("2026-12-20T01:10:00Z"),
    )
    .unwrap();

    // Always-on observation must never create threads, enqueue runs, or claim workflow admissions.
    assert!(core.store.list_all_threads(&project_id).unwrap().is_empty());
    assert!(core.task_runs(&task.id).unwrap().is_empty());
    let admission_probe = base_request(
        &project_id,
        &task.id,
        TriggerSourceKind::Issue,
        "ci:rust-test:main",
        None,
    );
    assert!(!core.workflow_trigger_admitted(&admission_probe).unwrap());
}
