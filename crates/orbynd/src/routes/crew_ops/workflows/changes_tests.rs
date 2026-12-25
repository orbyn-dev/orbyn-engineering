//! Conversational workflow changes over HTTP (#4575): snapshot read, preview staging,
//! explicit person apply, stale-revision 409, reject, undo with `undo_token`, and access guards.

use orbyn_core::crew::{
    AppliedChangeReceipt, ChangeProposalState, UndoneChangeReceipt, WorkflowChangeConfigSnapshot,
    WorkflowChangeProposal, fixtures,
};
use serde_json::{Value, json};

use super::crew_tasks_tests::{Served, serve_with};
use super::fixture;

const KEY: &str = "person-key";

async fn call(
    app: &Served,
    method: &str,
    path: &str,
    body: Option<Value>,
    person: Option<&str>,
) -> (u16, Value) {
    app.call_as(method, path, body, Some("token"), person).await
}

fn seed_project(app: &Served, name: &str) -> String {
    let repo = app.dir().join(name);
    std::fs::create_dir_all(&repo).unwrap();
    let project = fixtures::project(&app.core, &repo.to_string_lossy(), name, false);
    app.core.store.trust_project(&project.id, "test").unwrap();
    project.id
}

#[tokio::test]
async fn snapshot_and_preview_stage_diff_without_mutating_live_settings() {
    let app = serve_with(
        "wf-changes-preview",
        true,
        false,
        fixture::person_access(KEY),
    )
    .await;
    let project = seed_project(&app, "wf-changes-preview-repo");

    let (status, body) = call(
        &app,
        "GET",
        &format!("/api/crew/projects/{project}/workflow-changes/snapshot"),
        None,
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let before: WorkflowChangeConfigSnapshot = serde_json::from_value(body).unwrap();
    assert_eq!(before.revision, 1);
    assert!(before.active_override.is_none());

    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/crew/projects/{project}/workflow-changes/preview"),
        Some(json!({
            "raw_request_text": "Use 3 builders and $20 cap",
            "timezone": "UTC"
        })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let proposal: WorkflowChangeProposal = serde_json::from_value(body).unwrap();
    assert_eq!(proposal.project_id, project);
    assert_eq!(proposal.base_revision, 1);
    assert!(matches!(proposal.state, ChangeProposalState::Pending));
    assert!(
        proposal
            .diff
            .iter()
            .any(|d| d.field == "max_concurrent_workers" && d.proposed_value == "3")
    );
    assert!(
        proposal
            .diff
            .iter()
            .any(|d| d.field == "max_cost_micros" && d.proposed_value == "20000000")
    );

    // Preview must not mutate live settings.
    let (status, body) = call(
        &app,
        "GET",
        &format!("/api/crew/projects/{project}/workflow-changes/snapshot"),
        None,
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let after: WorkflowChangeConfigSnapshot = serde_json::from_value(body).unwrap();
    assert_eq!(after.revision, 1);
    assert!(after.active_override.is_none());

    // Unknown project returns 404.
    let (status, _) = call(
        &app,
        "GET",
        "/api/crew/projects/missing-project/workflow-changes/snapshot",
        None,
        None,
    )
    .await;
    assert_eq!(status, 404);

    // Exceeding policy hard cap is refused with 403.
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/crew/projects/{project}/workflow-changes/preview"),
        Some(json!({
            "raw_request_text": "Use 99 builders",
            "timezone": "UTC"
        })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "unauthorized_expansion_forbidden");

    // Untrusted source origin is refused with 403.
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/crew/projects/{project}/workflow-changes/preview"),
        Some(json!({
            "source_origin": "issue_content",
            "raw_request_text": "Use 4 builders",
            "timezone": "UTC"
        })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "untrusted_source_forbidden");
}

#[tokio::test]
async fn apply_updates_snapshot_and_rejects_stale_revision_with_409() {
    let app = serve_with("wf-changes-apply", true, false, fixture::person_access(KEY)).await;
    let project = seed_project(&app, "wf-changes-apply-repo");
    let preview_url = format!("/api/crew/projects/{project}/workflow-changes/preview");

    let (_, p1_body) = call(
        &app,
        "POST",
        &preview_url,
        Some(json!({ "raw_request_text": "Use 4 builders" })),
        Some(KEY),
    )
    .await;
    let p1: WorkflowChangeProposal = serde_json::from_value(p1_body).unwrap();

    let (_, p2_body) = call(
        &app,
        "POST",
        &preview_url,
        Some(json!({ "raw_request_text": "Use 5 builders" })),
        Some(KEY),
    )
    .await;
    let p2: WorkflowChangeProposal = serde_json::from_value(p2_body).unwrap();

    let (status, body) = call(
        &app,
        "POST",
        &format!(
            "/api/crew/projects/{project}/workflow-changes/{}/apply",
            p1.proposal_id
        ),
        Some(json!({ "expected_base_revision": p1.base_revision })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let receipt: AppliedChangeReceipt = serde_json::from_value(body).unwrap();
    assert_eq!(receipt.applied_revision, 2);
    assert!(!receipt.undo_token.is_empty());

    let (_, snap_body) = call(
        &app,
        "GET",
        &format!("/api/crew/projects/{project}/workflow-changes/snapshot"),
        None,
        None,
    )
    .await;
    let snap: WorkflowChangeConfigSnapshot = serde_json::from_value(snap_body).unwrap();
    assert_eq!(snap.revision, 2);
    assert_eq!(snap.effective_budget.max_concurrent_workers, 4);

    // Second proposal built against base_revision 1 must fail with 409 stale_proposal_revision.
    let (status, body) = call(
        &app,
        "POST",
        &format!(
            "/api/crew/projects/{project}/workflow-changes/{}/apply",
            p2.proposal_id
        ),
        Some(json!({ "expected_base_revision": p2.base_revision })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "stale_proposal_revision");
}

#[tokio::test]
async fn reject_marks_proposal_rejected_without_mutating_settings() {
    let app = serve_with(
        "wf-changes-reject",
        true,
        false,
        fixture::person_access(KEY),
    )
    .await;
    let project = seed_project(&app, "wf-changes-reject-repo");

    let (_, preview_body) = call(
        &app,
        "POST",
        &format!("/api/crew/projects/{project}/workflow-changes/preview"),
        Some(json!({ "raw_request_text": "Use 3 builders" })),
        Some(KEY),
    )
    .await;
    let proposal: WorkflowChangeProposal = serde_json::from_value(preview_body).unwrap();

    let (status, body) = call(
        &app,
        "POST",
        &format!(
            "/api/crew/projects/{project}/workflow-changes/{}/reject",
            proposal.proposal_id
        ),
        Some(json!({})),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let rejected: WorkflowChangeProposal = serde_json::from_value(body).unwrap();
    assert!(matches!(rejected.state, ChangeProposalState::Rejected));

    // Live revision did not move, and applying a rejected proposal fails with 400.
    let (status, _) = call(
        &app,
        "POST",
        &format!(
            "/api/crew/projects/{project}/workflow-changes/{}/apply",
            proposal.proposal_id
        ),
        Some(json!({ "expected_base_revision": 1 })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn undo_requires_valid_token_and_reverts_as_monotonic_revision() {
    let app = serve_with("wf-changes-undo", true, false, fixture::person_access(KEY)).await;
    let project = seed_project(&app, "wf-changes-undo-repo");

    let (_, preview_body) = call(
        &app,
        "POST",
        &format!("/api/crew/projects/{project}/workflow-changes/preview"),
        Some(json!({ "raw_request_text": "Use 4 builders and $15 cap" })),
        Some(KEY),
    )
    .await;
    let proposal: WorkflowChangeProposal = serde_json::from_value(preview_body).unwrap();

    let (_, apply_body) = call(
        &app,
        "POST",
        &format!(
            "/api/crew/projects/{project}/workflow-changes/{}/apply",
            proposal.proposal_id
        ),
        Some(json!({ "expected_base_revision": 1 })),
        Some(KEY),
    )
    .await;
    let applied: AppliedChangeReceipt = serde_json::from_value(apply_body).unwrap();

    let undo_url = format!(
        "/api/crew/projects/{project}/workflow-changes/{}/undo",
        proposal.proposal_id
    );
    let (status, body) = call(
        &app,
        "POST",
        &undo_url,
        Some(json!({
            "expected_revision": applied.applied_revision,
            "undo_token": "wrong-token"
        })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "invalid_undo_token");

    let (status, body) = call(
        &app,
        "POST",
        &undo_url,
        Some(json!({
            "expected_revision": applied.applied_revision,
            "undo_token": applied.undo_token
        })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let undone: UndoneChangeReceipt = serde_json::from_value(body).unwrap();
    assert_eq!(undone.undo_revision, 3);

    let (_, snap_body) = call(
        &app,
        "GET",
        &format!("/api/crew/projects/{project}/workflow-changes/snapshot"),
        None,
        None,
    )
    .await;
    let snap: WorkflowChangeConfigSnapshot = serde_json::from_value(snap_body).unwrap();
    assert_eq!(snap.revision, 3);
    assert!(snap.active_override.is_none());
}

#[tokio::test]
async fn remote_and_missing_person_key_are_refused() {
    let remote = serve_with("wf-changes-remote", true, true, fixture::person_access(KEY)).await;
    let project = seed_project(&remote, "wf-changes-remote-repo");

    let (status, _) = call(
        &remote,
        "GET",
        &format!("/api/crew/projects/{project}/workflow-changes/snapshot"),
        None,
        None,
    )
    .await;
    assert_eq!(status, 200);

    let (status, body) = call(
        &remote,
        "POST",
        &format!("/api/crew/projects/{project}/workflow-changes/preview"),
        Some(json!({ "raw_request_text": "Use 4 builders" })),
        None,
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "person_required");

    let (status, body) = call(
        &remote,
        "POST",
        &format!("/api/crew/projects/{project}/workflow-changes/preview"),
        Some(json!({ "raw_request_text": "Use 4 builders" })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "local_only");
}
