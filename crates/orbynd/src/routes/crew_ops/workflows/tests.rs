//! Reusable Crew workflows over HTTP: the project-scoped Local list, Person local-only delete,
//! `404` for unknown/other-project ids, `403` for remote/no-person deletes, and preview gating.

use orbyn_contracts::{
    CrewBotConfig, CrewBotRole, CrewWorkflow, CrewWorkflowBinding, CrewWorkflowCheck,
    CrewWorkflowCounts, CrewWorkflowDryRunPreview, CrewWorkflowRole, CrewWorkflowStep,
    CrewWorkflowStepKind, CrewWorkflowsResponse, ProjectCrewProfile, ProjectCrewProfileState,
};
use orbyn_core::crew::fixtures;
use serde_json::Value;

use super::crew_tasks_tests::{Served, serve_with};
use super::fixture;

const KEY: &str = "person-key";

async fn call(app: &Served, method: &str, path: &str, person: Option<&str>) -> (u16, Value) {
    app.call_as(method, path, None, Some("token"), person).await
}

fn workflow(id: &str, project: &str, name: &str) -> CrewWorkflow {
    let work = CrewWorkflowStep {
        id: "fix".into(),
        label: "Fix dates".into(),
        kind: CrewWorkflowStepKind::Work,
        role: CrewWorkflowRole::Builder,
        depends_on: Vec::new(),
        review: false,
        review_kind: None,
        check: None,
        prompt_template: Some("Fix {objective}.".into()),
    };
    let check = CrewWorkflowStep {
        id: "verify".into(),
        label: "Run tests".into(),
        kind: CrewWorkflowStepKind::Check,
        role: CrewWorkflowRole::Tester,
        depends_on: vec!["fix".into()],
        review: false,
        review_kind: None,
        check: Some(CrewWorkflowCheck {
            kind: "project".into(),
            commands: vec!["cargo test".into()],
        }),
        prompt_template: Some("Verify {objective}.".into()),
    };
    let review = CrewWorkflowStep {
        id: "review".into(),
        label: "Review changes".into(),
        kind: CrewWorkflowStepKind::Review,
        role: CrewWorkflowRole::Reviewer,
        depends_on: vec!["fix".into(), "verify".into()],
        review: true,
        review_kind: Some("independent".into()),
        check: None,
        prompt_template: Some("Review {objective}.".into()),
    };
    CrewWorkflow {
        id: id.into(),
        project_id: project.into(),
        name: name.into(),
        version: 1,
        revision: String::new(),
        steps: vec![work, check, review],
        created_at: "2026-12-17T00:00:00Z".into(),
        updated_at: "2026-12-17T00:00:00Z".into(),
    }
}

fn project_and_seed(app: &Served) -> String {
    let repo = app.dir().join("workflows-repo");
    std::fs::create_dir_all(&repo).unwrap();
    let project = fixtures::project(&app.core, &repo.to_string_lossy(), "workflows", false);
    app.core.store.trust_project(&project.id, "test").unwrap();
    app.core
        .store
        .insert_crew_workflow(&workflow("wf-release", &project.id, "Release"))
        .unwrap();
    app.core
        .store
        .insert_crew_workflow(&workflow("wf-bug", &project.id, "Bug fix"))
        .unwrap();
    project.id
}

#[tokio::test]
async fn list_returns_sorted_summaries_with_inline_steps_and_counts() {
    let app = serve_with("workflows-list", true, false, fixture::person_access(KEY)).await;
    let project = project_and_seed(&app);
    let (status, body) = call(
        &app,
        "GET",
        &format!("/api/crew/projects/{project}/workflows"),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let read: CrewWorkflowsResponse = serde_json::from_value(body.clone()).unwrap();
    assert_eq!(read.project_id, project);
    let names: Vec<&str> = read.workflows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, vec!["Bug fix", "Release"]);
    let bug = &read.workflows[0];
    assert_eq!(bug.id, "wf-bug");
    assert_eq!(bug.step_count, 3);
    assert_eq!(
        bug.counts,
        CrewWorkflowCounts {
            work: 1,
            check: 1,
            review: 1,
            delivery: 0,
        }
    );
    assert_eq!(bug.steps[0].label, "Fix dates");
    assert_eq!(bug.steps[0].role, CrewWorkflowRole::Builder);
    assert_eq!(
        bug.steps[1].check.as_ref().unwrap().commands,
        vec!["cargo test"]
    );
    assert!(bug.steps[2].review);
    assert_eq!(bug.steps[2].review_kind.as_deref(), Some("independent"));
    assert!(body.to_string().contains("{objective}"));

    // Unknown project 404s; a project with no workflows answers an empty list.
    let (status, body) = call(&app, "GET", "/api/crew/projects/missing/workflows", None).await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let empty_repo = app.dir().join("empty-repo");
    std::fs::create_dir_all(&empty_repo).unwrap();
    let empty = fixtures::project(&app.core, &empty_repo.to_string_lossy(), "empty", false);
    let (status, body) = call(
        &app,
        "GET",
        &format!("/api/crew/projects/{}/workflows", empty.id),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let read: CrewWorkflowsResponse = serde_json::from_value(body).unwrap();
    assert!(read.workflows.is_empty());

    // With the Preview flag off the route is absent.
    let off = serve_with("workflows-off", false, false, fixture::person_access(KEY)).await;
    let (status, _) = call(
        &off,
        "GET",
        &format!("/api/crew/projects/{project}/workflows"),
        None,
    )
    .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn a_remote_viewer_reads_and_only_the_local_person_deletes() {
    let app = serve_with("workflows-delete", true, false, fixture::person_access(KEY)).await;
    let project = project_and_seed(&app);
    let bug_url = format!("/api/crew/projects/{project}/workflows/wf-bug");

    // No person key on a local service: refused with the person sentence.
    let (status, body) = call(&app, "DELETE", &bug_url, None).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "person_required");
    assert_eq!(
        body["message"],
        "This action needs the person at the desktop app."
    );

    // Another project's workflow is not found through this project.
    let other = {
        let repo = app.dir().join("other-repo");
        std::fs::create_dir_all(&repo).unwrap();
        fixtures::project(&app.core, &repo.to_string_lossy(), "other", false)
    };
    let (status, body) = call(
        &app,
        "DELETE",
        &format!("/api/crew/projects/{}/workflows/wf-bug", other.id),
        Some(KEY),
    )
    .await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    assert_eq!(body["message"], "workflow wf-bug not found");

    // The person deletes once; the same id is then unknown.
    let (status, body) = call(&app, "DELETE", &bug_url, Some(KEY)).await;
    assert_eq!(status, 200, "{body}");
    assert!(body.is_null());
    let (status, body) = call(&app, "DELETE", &bug_url, Some(KEY)).await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let (status, body) = call(
        &app,
        "GET",
        &format!("/api/crew/projects/{project}/workflows"),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let read: CrewWorkflowsResponse = serde_json::from_value(body).unwrap();
    let names: Vec<&str> = read.workflows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, vec!["Release"]);

    // A remote viewer can read the list but cannot delete.
    let remote = serve_with("workflows-remote", true, true, fixture::person_access(KEY)).await;
    let remote_project = project_and_seed(&remote);
    let (status, body) = call(
        &remote,
        "GET",
        &format!("/api/crew/projects/{remote_project}/workflows"),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    // Without the person key the Person check answers first; even with it, local_only refuses a
    // remote delete.
    let (status, body) = call(
        &remote,
        "DELETE",
        &format!("/api/crew/projects/{remote_project}/workflows/wf-bug"),
        None,
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "person_required");
    assert_eq!(
        body["message"],
        "This action needs the person at the desktop app."
    );
    let (status, body) = call(
        &remote,
        "DELETE",
        &format!("/api/crew/projects/{remote_project}/workflows/wf-bug"),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "local_only");
    assert_eq!(
        body["message"],
        "Do this from the computer the app runs on."
    );
}

#[tokio::test]
async fn dry_run_route_previews_valid_and_invalid_bindings_with_zero_side_effects() {
    let app = serve_with(
        "workflows-dry-run",
        true,
        false,
        fixture::person_access(KEY),
    )
    .await;
    let project = project_and_seed(&app);

    let mut profile = ProjectCrewProfile::unconfigured(&project);
    profile.state = ProjectCrewProfileState::Ready;
    profile.roster = vec![
        CrewBotConfig {
            id: "b".into(),
            name: "Builder".into(),
            role: CrewBotRole::Builder,
            provider: "claude".into(),
            enabled: true,
            ..Default::default()
        },
        CrewBotConfig {
            id: "t".into(),
            name: "Tester".into(),
            role: CrewBotRole::Tester,
            provider: "claude".into(),
            enabled: true,
            ..Default::default()
        },
        CrewBotConfig {
            id: "r".into(),
            name: "Reviewer".into(),
            role: CrewBotRole::Reviewer,
            provider: "claude".into(),
            enabled: true,
            ..Default::default()
        },
    ];
    app.core
        .store
        .save_project_crew_profile(&profile, "test")
        .unwrap();

    let saved = app.core.store.crew_workflow(&project, "wf-bug").unwrap();
    let binding = CrewWorkflowBinding {
        workflow_id: saved.id.clone(),
        workflow_version: saved.version,
        workflow_revision: saved.revision.clone(),
        objective_template: Some("Fix CSV midnight".into()),
    };

    let (status, body) = app
        .call_as(
            "POST",
            &format!("/api/crew/projects/{project}/workflows/dry-run"),
            Some(serde_json::to_value(&binding).unwrap()),
            Some("token"),
            None,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let preview: CrewWorkflowDryRunPreview = serde_json::from_value(body).unwrap();
    assert!(preview.valid, "errors: {:?}", preview.errors);
    assert_eq!(preview.step_count, 3);
    assert_eq!(preview.roles, vec!["builder", "tester", "reviewer"]);
    assert_eq!(preview.checks, vec!["verify: cargo test (project)"]);

    // Drifted revision reports invalid safely.
    let drifted = CrewWorkflowBinding {
        workflow_revision: "bad-revision".into(),
        ..binding
    };
    let (status, body) = app
        .call_as(
            "POST",
            &format!("/api/crew/projects/{project}/workflows/dry-run"),
            Some(serde_json::to_value(&drifted).unwrap()),
            Some("token"),
            None,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let preview: CrewWorkflowDryRunPreview = serde_json::from_value(body).unwrap();
    assert!(!preview.valid);
    assert!(
        preview
            .errors
            .iter()
            .any(|msg| msg.contains("revision mismatch"))
    );

    // Dry-run created zero threads, runs, or scheduled tasks.
    let conn = app.core.store.writer_for_test();
    for table in ["threads", "runs", "scheduled_tasks"] {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0, "dry-run must not write to {table}");
    }
}
