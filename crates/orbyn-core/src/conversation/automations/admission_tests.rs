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
use super::prerequisites::ScheduledPrerequisiteFixture;
use crate::app::{Core, CoreConfig};
use crate::crew::always_on::ObservationSink;
use crate::error::CoreError;
use crate::store::{NewProject, crew_workflow_revision};
use crate::testing::{TempDir, library};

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

fn save_interval_task(
    core: &Core,
    project_id: &str,
    name: &str,
    crew_workflow: Option<CrewWorkflowBinding>,
) -> ScheduledTask {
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
            crew_workflow,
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

    let step = |id: &str, kind: CrewWorkflowStepKind, role: CrewWorkflowRole, deps: &[&str]| {
        CrewWorkflowStep {
            id: id.into(),
            label: id.into(),
            kind,
            role,
            depends_on: deps.iter().map(|d| (*d).to_owned()).collect(),
            review: kind == CrewWorkflowStepKind::Review,
            review_kind: (kind == CrewWorkflowStepKind::Review).then(|| "independent".into()),
            check: (kind == CrewWorkflowStepKind::Check).then(|| CrewWorkflowCheck {
                kind: "project".into(),
                commands: vec!["cargo test".into()],
            }),
            prompt_template: Some(format!("For {{objective}}: {id}")),
        }
    };
    let steps = vec![
        step(
            "fix",
            CrewWorkflowStepKind::Work,
            CrewWorkflowRole::Builder,
            &[],
        ),
        step(
            "check",
            CrewWorkflowStepKind::Check,
            CrewWorkflowRole::Tester,
            &["fix"],
        ),
        step(
            "review",
            CrewWorkflowStepKind::Review,
            CrewWorkflowRole::Reviewer,
            &["fix", "check"],
        ),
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
    let task = save_interval_task(&core, &project_id, "All Kinds Task", Some(binding.clone()));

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
        let task = save_interval_task(&core, &project_id, "Restart Task", Some(binding.clone()));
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

#[tokio::test]
async fn revoked_trust_workflow_drift_and_unmet_condition_create_zero_threads_and_runs() {
    let dir = TempDir::new();
    let core = open_core_with_workspace(&dir).await;
    let project_id = add_trusted_project(&core, &dir, "refusal-checks");
    let binding = save_workflow_and_roster(&core, &project_id);
    let task = save_interval_task(&core, &project_id, "Guarded Task", Some(binding.clone()));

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
    let mut drifted_task = task.clone();
    drifted_task.crew_workflow = Some(drifted_binding.clone());
    let drifted_req = base_request(
        &project_id,
        &task.id,
        TriggerSourceKind::Issue,
        "occ-workflow-drift",
        Some(drifted_binding),
    );
    assert!(matches!(
        core.admit_and_fire_workflow_trigger(&drifted_req, &drifted_task, "Should not run")
            .await
            .unwrap(),
        AdmittedTriggerFire::NotAdmitted(WorkflowAdmissionOutcome::RefusedWorkflowDrift { .. })
    ));

    // 3b. Request/task mismatch (project_id, task_id, or workflow_binding) -> fail-closed Invalid.
    assert!(matches!(
        core.admit_and_fire_workflow_trigger(&drifted_req, &task, "Should not run")
            .await,
        Err(CoreError::Invalid(_))
    ));
    let wrong_task_req = base_request(
        &project_id,
        "other-task-id",
        TriggerSourceKind::Manual,
        "occ-wrong-task",
        Some(binding.clone()),
    );
    assert!(matches!(
        core.admit_and_fire_workflow_trigger(&wrong_task_req, &task, "Should not run")
            .await,
        Err(CoreError::Invalid(_))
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
    let task = save_interval_task(&core, &project_id, "Never Dispatched By AlwaysOn", None);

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

#[tokio::test]
async fn branch_changed_moved_head_replay_does_not_readmit_same_slot() {
    let dir = TempDir::new();
    let core = open_core_with_workspace(&dir).await;
    let repo_dir = dir.path().join("branch-replay-repo");
    ScheduledPrerequisiteFixture::seed_git_repo(&repo_dir, "main")
        .await
        .unwrap();
    let repo_str = repo_dir.to_string_lossy();
    let project = core
        .store
        .add_project(NewProject {
            name: "branch-replay",
            path: &repo_str,
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();

    let task = core
        .save_task(
            ScheduledPrerequisiteFixture::branch_changed_task(
                &project.id,
                None,
                Some("main".into()),
                5,
            ),
            "user",
        )
        .unwrap();
    let slot = crate::util::unix_now() - 120;
    core.store.save_task(&task, Some(slot), None).unwrap();
    core.run_due_tasks().await;
    assert_eq!(core.store.list_all_threads(&project.id).unwrap().len(), 1);

    // Move HEAD on `main`, then replay the exact same due slot: must NOT re-admit.
    ScheduledPrerequisiteFixture::commit_file(&repo_dir, "next.txt", "v2\n", "move head")
        .await
        .unwrap();
    core.store.save_task(&task, Some(slot), None).unwrap();
    core.run_due_tasks().await;
    assert_eq!(
        core.store.list_all_threads(&project.id).unwrap().len(),
        1,
        "moving branch HEAD must not allow replaying the same logical slot"
    );
}
