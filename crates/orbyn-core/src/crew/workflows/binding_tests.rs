use orbyn_contracts::{
    CrewBotConfig, CrewBotRole, CrewWorkflow, CrewWorkflowBinding, CrewWorkflowCheck,
    CrewWorkflowRole, CrewWorkflowStep, CrewWorkflowStepKind, ProjectCrewProfile,
    ProjectCrewProfileState, TaskSchedule, UpsertTask,
};

use crate::CoreConfig;
use crate::app::Core;
use crate::error::CoreError;
use crate::store::{NewProject, crew_workflow_revision};
use crate::testing::TempDir;

fn test_core(dir: &TempDir) -> Core {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.engines.lookup_latest = false;
    Core::open(config).unwrap()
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

fn bot(id: &str, role: CrewBotRole, enabled: bool) -> CrewBotConfig {
    CrewBotConfig {
        id: id.to_owned(),
        name: id.to_owned(),
        role,
        provider: "claude".to_owned(),
        enabled,
        ..Default::default()
    }
}

fn save_roster(core: &Core, project_id: &str, bots: Vec<CrewBotConfig>) {
    let mut profile = ProjectCrewProfile::unconfigured(project_id);
    profile.state = ProjectCrewProfileState::Ready;
    profile.roster = bots;
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
}

fn full_roster(core: &Core, project_id: &str) {
    save_roster(
        core,
        project_id,
        vec![
            bot("builder-1", CrewBotRole::Builder, true),
            bot("tester-1", CrewBotRole::Tester, true),
            bot("reviewer-1", CrewBotRole::Reviewer, true),
        ],
    );
}

fn step(
    id: &str,
    kind: CrewWorkflowStepKind,
    role: CrewWorkflowRole,
    deps: &[&str],
) -> CrewWorkflowStep {
    CrewWorkflowStep {
        id: id.into(),
        label: format!("Step {id}"),
        kind,
        role,
        depends_on: deps.iter().map(|dep| (*dep).to_owned()).collect(),
        review: kind == CrewWorkflowStepKind::Review,
        review_kind: (kind == CrewWorkflowStepKind::Review).then(|| "independent".into()),
        check: (kind == CrewWorkflowStepKind::Check).then(|| CrewWorkflowCheck {
            kind: "project".into(),
            commands: vec!["cargo test".into()],
        }),
        prompt_template: Some(format!("For {{objective}}: {id}")),
    }
}

fn valid_steps() -> Vec<CrewWorkflowStep> {
    vec![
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
    ]
}

fn insert_valid_workflow(core: &Core, project_id: &str, id: &str, name: &str) -> CrewWorkflow {
    let steps = valid_steps();
    let revision = crew_workflow_revision(name, &steps);
    let workflow = CrewWorkflow {
        id: id.into(),
        project_id: project_id.into(),
        name: name.into(),
        version: 1,
        revision,
        steps,
        created_at: "2026-12-21T00:00:00Z".into(),
        updated_at: "2026-12-21T00:00:00Z".into(),
    };
    core.store.insert_crew_workflow(&workflow).unwrap();
    workflow
}

fn count_rows(core: &Core, table: &str) -> i64 {
    core.store
        .writer_for_test()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn task_with_binding(project_id: &str, binding: CrewWorkflowBinding) -> UpsertTask {
    UpsertTask {
        id: None,
        project_id: project_id.to_owned(),
        thread_id: None,
        name: "Nightly Crew Workflow".into(),
        prompt: "Run nightly checks".into(),
        engine: "claude".into(),
        model: None,
        permission_mode: None,
        schedule: TaskSchedule {
            kind: "interval".into(),
            every_minutes: Some(60),
            time: None,
            weekdays: Vec::new(),
            utc_offset_minutes: 0,
            after_thread: None,
            only_on_success: false,
        },
        prerequisite: None,
        crew_workflow: Some(binding),
        signature: None,
        secret: None,
        filters: Vec::new(),
        dedupe: None,
        max_age_seconds: None,
        timestamp_path: None,
    }
}

#[test]
fn legacy_unversioned_template_rows_open_cleanly_with_computed_revision() {
    let dir = TempDir::new();
    let core = test_core(&dir);
    let project_id = add_trusted_project(&core, &dir, "legacy-proj");
    let steps = valid_steps();
    let steps_json = serde_json::to_string(&steps).unwrap();

    // Seed a legacy row with default version=1 and empty revision=''.
    core.store
        .writer_for_test()
        .execute(
            "INSERT INTO crew_workflows (id, project_id, name, steps, created_at, updated_at, version, revision)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, '')",
            rusqlite::params![
                "wf-legacy",
                &project_id,
                "Legacy Bugfix",
                &steps_json,
                "2026-12-01T00:00:00Z",
                "2026-12-01T00:00:00Z"
            ],
        )
        .unwrap();

    let expected_revision = crew_workflow_revision("Legacy Bugfix", &steps);
    assert_eq!(expected_revision.len(), 64);

    let loaded = core.store.crew_workflow(&project_id, "wf-legacy").unwrap();
    assert_eq!(loaded.version, 1);
    assert_eq!(loaded.revision, expected_revision);

    let listed = core.crew_project_workflows(&project_id).unwrap();
    assert_eq!(listed.workflows.len(), 1);
    assert_eq!(listed.workflows[0].version, 1);
    assert_eq!(listed.workflows[0].revision, expected_revision);
}

#[test]
fn valid_binding_saves_and_dry_runs_with_zero_side_effects() {
    let dir = TempDir::new();
    let core = test_core(&dir);
    let project_id = add_trusted_project(&core, &dir, "valid-proj");
    full_roster(&core, &project_id);
    let workflow = insert_valid_workflow(&core, &project_id, "wf-1", "Nightly Fix");

    let binding = CrewWorkflowBinding {
        workflow_id: workflow.id.clone(),
        workflow_version: workflow.version,
        workflow_revision: workflow.revision.clone(),
        objective_template: Some("Stabilize nightly build".into()),
    };

    let preview = core.crew_workflow_dry_run(&project_id, &binding).unwrap();
    assert!(preview.valid, "errors: {:?}", preview.errors);
    assert!(preview.errors.is_empty());
    assert_eq!(preview.workflow_id, "wf-1");
    assert_eq!(preview.workflow_version, 1);
    assert_eq!(preview.workflow_revision, workflow.revision);
    assert_eq!(preview.project_id, project_id);
    assert_eq!(preview.step_count, 3);
    assert_eq!(
        preview.dependencies,
        vec!["check <- fix", "review <- fix", "review <- check"]
    );
    assert_eq!(preview.roles, vec!["builder", "tester", "reviewer"]);
    assert_eq!(preview.checks, vec!["check: cargo test (project)"]);
    assert!(preview.scope_summary.contains(&project_id));
    assert!(preview.scope_summary.contains("Nightly Fix"));
    assert!(preview.scope_summary.contains("Stabilize nightly build"));

    // Dry-run created zero threads, runs, or tasks.
    assert_eq!(count_rows(&core, "threads"), 0);
    assert_eq!(count_rows(&core, "runs"), 0);
    assert!(core.store.tasks().unwrap().is_empty());

    // Saving a scheduled task with this valid binding succeeds and persists it.
    let saved = core
        .save_task(task_with_binding(&project_id, binding.clone()), "user")
        .unwrap();
    assert_eq!(saved.crew_workflow.as_ref(), Some(&binding));
    let reloaded = core.store.task(&saved.id).unwrap();
    assert_eq!(reloaded.crew_workflow.as_ref(), Some(&binding));
}

#[tokio::test]
async fn malformed_cycle_fails_safely_on_dry_run_save_and_fire() {
    let dir = TempDir::new();
    let core = test_core(&dir);
    let project_id = add_trusted_project(&core, &dir, "cycle-proj");
    full_roster(&core, &project_id);

    let cyclic_steps = vec![
        step(
            "fix",
            CrewWorkflowStepKind::Work,
            CrewWorkflowRole::Builder,
            &["review"],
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
    let cyclic_rev = crew_workflow_revision("Cyclic", &cyclic_steps);
    core.store
        .insert_crew_workflow(&CrewWorkflow {
            id: "wf-cycle".into(),
            project_id: project_id.clone(),
            name: "Cyclic".into(),
            version: 1,
            revision: cyclic_rev.clone(),
            steps: cyclic_steps.clone(),
            created_at: "2026-12-21T00:00:00Z".into(),
            updated_at: "2026-12-21T00:00:00Z".into(),
        })
        .unwrap();

    let cyclic_binding = CrewWorkflowBinding {
        workflow_id: "wf-cycle".into(),
        workflow_version: 1,
        workflow_revision: cyclic_rev,
        objective_template: None,
    };

    let preview = core
        .crew_workflow_dry_run(&project_id, &cyclic_binding)
        .unwrap();
    assert!(!preview.valid);
    assert!(
        preview
            .errors
            .iter()
            .any(|msg| msg.contains("circular dependency")),
        "errors: {:?}",
        preview.errors
    );
    assert_eq!(count_rows(&core, "threads"), 0);

    let save_err = core
        .save_task(task_with_binding(&project_id, cyclic_binding), "user")
        .unwrap_err();
    assert!(matches!(save_err, CoreError::Invalid(_)));
    assert!(core.store.tasks().unwrap().is_empty());

    // Now test fire-time refusal when a previously valid workflow becomes cyclic in storage.
    let valid_wf = insert_valid_workflow(&core, &project_id, "wf-valid", "Clean");
    let binding = CrewWorkflowBinding {
        workflow_id: valid_wf.id.clone(),
        workflow_version: valid_wf.version,
        workflow_revision: valid_wf.revision.clone(),
        objective_template: None,
    };
    let saved = core
        .save_task(task_with_binding(&project_id, binding), "user")
        .unwrap();
    let cyclic_json = serde_json::to_string(&cyclic_steps).unwrap();
    core.store
        .writer_for_test()
        .execute(
            "UPDATE crew_workflows SET steps = ?2 WHERE id = ?1",
            rusqlite::params![&valid_wf.id, &cyclic_json],
        )
        .unwrap();

    let fire_err = core.run_task(&saved.id).await.unwrap_err();
    assert!(matches!(fire_err, CoreError::Invalid(_)));
    assert_eq!(count_rows(&core, "threads"), 0);
    assert_eq!(count_rows(&core, "runs"), 0);
    let runs = core.store.task_runs(&saved.id).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, "refused");
}

#[tokio::test]
async fn changed_project_version_revision_drift_and_missing_roles_fail_safely() {
    let dir = TempDir::new();
    let core = test_core(&dir);
    let project_a = add_trusted_project(&core, &dir, "proj-a");
    let project_b = add_trusted_project(&core, &dir, "proj-b");
    full_roster(&core, &project_a);
    full_roster(&core, &project_b);

    let wf = insert_valid_workflow(&core, &project_a, "wf-a", "Release Flow");
    let good_binding = CrewWorkflowBinding {
        workflow_id: wf.id.clone(),
        workflow_version: wf.version,
        workflow_revision: wf.revision.clone(),
        objective_template: None,
    };

    // 1. Changed project: workflow from project A evaluated/saved in project B fails safely.
    let wrong_proj = core
        .crew_workflow_dry_run(&project_b, &good_binding)
        .unwrap();
    assert!(!wrong_proj.valid);
    assert!(
        wrong_proj
            .errors
            .iter()
            .any(|msg| msg.contains("was not found in this project"))
    );
    assert!(matches!(
        core.save_task(task_with_binding(&project_b, good_binding.clone()), "user"),
        Err(CoreError::Invalid(_))
    ));

    // 2. Version drift fails on dry-run and save.
    let bad_version = CrewWorkflowBinding {
        workflow_version: 2,
        ..good_binding.clone()
    };
    let preview = core
        .crew_workflow_dry_run(&project_a, &bad_version)
        .unwrap();
    assert!(!preview.valid);
    assert!(
        preview
            .errors
            .iter()
            .any(|msg| msg.contains("version mismatch"))
    );
    assert!(matches!(
        core.save_task(task_with_binding(&project_a, bad_version), "user"),
        Err(CoreError::Invalid(_))
    ));

    // 3. Revision drift fails on dry-run and save.
    let bad_rev = CrewWorkflowBinding {
        workflow_revision: "0".repeat(64),
        ..good_binding.clone()
    };
    let preview = core.crew_workflow_dry_run(&project_a, &bad_rev).unwrap();
    assert!(!preview.valid);
    assert!(
        preview
            .errors
            .iter()
            .any(|msg| msg.contains("revision mismatch"))
    );
    assert!(matches!(
        core.save_task(task_with_binding(&project_a, bad_rev), "user"),
        Err(CoreError::Invalid(_))
    ));

    // 4. Save valid task, then test fire-time refusal for missing roles, revision drift, and deletion.
    let saved = core
        .save_task(task_with_binding(&project_a, good_binding.clone()), "user")
        .unwrap();

    // Disable reviewer role -> dry-run and fire both fail safely with 0 threads created.
    save_roster(
        &core,
        &project_a,
        vec![
            bot("builder-1", CrewBotRole::Builder, true),
            bot("tester-1", CrewBotRole::Tester, true),
            bot("reviewer-1", CrewBotRole::Reviewer, false),
        ],
    );
    let missing_role = core
        .crew_workflow_dry_run(&project_a, &good_binding)
        .unwrap();
    assert!(!missing_role.valid);
    assert!(
        missing_role
            .errors
            .iter()
            .any(|msg| msg.contains("Missing enabled Crew role \"reviewer\""))
    );
    assert!(matches!(
        core.run_task(&saved.id).await,
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(count_rows(&core, "threads"), 0);

    // Restore roster, then bump version in storage -> fire refuses safely.
    full_roster(&core, &project_a);
    core.store
        .writer_for_test()
        .execute(
            "UPDATE crew_workflows SET version = 2 WHERE id = ?1",
            rusqlite::params![&wf.id],
        )
        .unwrap();
    assert!(matches!(
        core.run_task(&saved.id).await,
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(count_rows(&core, "threads"), 0);

    // Delete workflow -> fire refuses safely.
    core.store.delete_crew_workflow(&project_a, &wf.id).unwrap();
    assert!(matches!(
        core.run_task(&saved.id).await,
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(count_rows(&core, "threads"), 0);
}

#[test]
fn rejected_secret_objective_is_never_echoed_and_trimmed_objective_persists() {
    let dir = TempDir::new();
    let core = test_core(&dir);
    let project_id = add_trusted_project(&core, &dir, "secret-proj");
    full_roster(&core, &project_id);
    let wf = insert_valid_workflow(&core, &project_id, "wf-sec", "Secret Check");

    let secret = "ghp_123456789012345678901234567890123456";
    let secret_binding = CrewWorkflowBinding {
        workflow_id: wf.id.clone(),
        workflow_version: wf.version,
        workflow_revision: wf.revision.clone(),
        objective_template: Some(format!("Deploy using {secret}")),
    };
    let preview = core
        .crew_workflow_dry_run(&project_id, &secret_binding)
        .unwrap();
    assert!(!preview.valid);
    assert!(!preview.scope_summary.contains(secret));
    assert!(preview.errors.iter().all(|msg| !msg.contains(secret)));

    // Untrimmed valid objective is trimmed on save.
    let padded_binding = CrewWorkflowBinding {
        objective_template: Some("  Stabilize build  ".into()),
        ..secret_binding
    };
    let saved = core
        .save_task(task_with_binding(&project_id, padded_binding), "user")
        .unwrap();
    assert_eq!(
        saved
            .crew_workflow
            .as_ref()
            .and_then(|b| b.objective_template.as_deref()),
        Some("Stabilize build")
    );
}

#[tokio::test]
async fn non_ready_crew_profile_fails_dry_run_save_and_fire_even_with_enabled_bots() {
    let dir = TempDir::new();
    let core = test_core(&dir);
    let project_id = add_trusted_project(&core, &dir, "stale-proj");
    full_roster(&core, &project_id);
    let wf = insert_valid_workflow(&core, &project_id, "wf-stale", "Stale Flow");
    let binding = CrewWorkflowBinding {
        workflow_id: wf.id.clone(),
        workflow_version: wf.version,
        workflow_revision: wf.revision.clone(),
        objective_template: None,
    };

    // Save while Ready, then mark profile Stale while keeping all bots enabled.
    let saved = core
        .save_task(task_with_binding(&project_id, binding.clone()), "user")
        .unwrap();
    for state in [
        ProjectCrewProfileState::Stale,
        ProjectCrewProfileState::Proposed,
    ] {
        let mut profile = ProjectCrewProfile::unconfigured(&project_id);
        profile.state = state;
        profile.roster = vec![
            bot("builder-1", CrewBotRole::Builder, true),
            bot("tester-1", CrewBotRole::Tester, true),
            bot("reviewer-1", CrewBotRole::Reviewer, true),
        ];
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();

        let preview = core.crew_workflow_dry_run(&project_id, &binding).unwrap();
        assert!(!preview.valid);
        assert!(
            preview
                .errors
                .iter()
                .any(|msg| msg.contains("Crew profile is not ready")),
            "errors: {:?}",
            preview.errors
        );
        assert!(matches!(
            core.save_task(task_with_binding(&project_id, binding.clone()), "user"),
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            core.run_task(&saved.id).await,
            Err(CoreError::Invalid(_))
        ));
        assert_eq!(count_rows(&core, "threads"), 0);
        assert_eq!(count_rows(&core, "runs"), 0);
    }
}
