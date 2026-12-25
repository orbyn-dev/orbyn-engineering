//! HTTP tests for reviewable project rule proposals (#4578): list, propose, approve, reject,
//! disable (retire), cross-project isolation, authority-escalation refusal, and fail-closed
//! person-key / remote / Preview gates.

use serde_json::{Value, json};

use super::crew_lessons_tests::project;
use super::crew_tasks_tests::{serve, serve_with};
use crate::http::access::Access;

const PERSON_KEY: &str = "person-secret-key-for-rule-proposals";

fn propose_body(scope_pattern: &str, correction_text: &str) -> Value {
    json!({
        "source_failure_id": "fail-101",
        "source_evidence_ref": "task:t-101#run-2",
        "human_correction_id": "corr-101",
        "correction_text": correction_text,
        "scope_pattern": scope_pattern,
    })
}

#[tokio::test]
async fn rule_proposals_lifecycle_list_propose_approve_disable_and_reject() {
    let app = serve("rules-lifecycle", true, false).await;
    let project_id = project(&app, "rules-lifecycle");
    let base = format!("/api/crew/projects/{project_id}/rule-proposals");

    // Empty list initially.
    let (status, empty) = app.get(&base).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["project_id"], project_id);
    assert_eq!(empty["proposals"], json!([]));

    // Propose a rule from a verified correction.
    let (status, created) = app
        .post_json(
            &base,
            propose_body(
                "crates/orbynd/src/**",
                "Run rustfmt --edition 2024 before submitting changes.",
            ),
        )
        .await;
    assert_eq!(status, 201, "{created}");
    assert_eq!(created["state"], "pending_review");
    assert_eq!(created["rev"], 1);
    assert_eq!(created["source_failure_id"], "fail-101");
    assert_eq!(created["source_evidence_ref"], "task:t-101#run-2");
    assert_eq!(created["human_correction_id"], "corr-101");
    let first_id = created["id"].as_str().unwrap().to_owned();

    // Approve the pending rule.
    let (status, approved) = app
        .post_json(&format!("{base}/{first_id}/approve"), json!({ "rev": 1 }))
        .await;
    assert_eq!(status, 200, "{approved}");
    assert_eq!(approved["state"], "approved");
    assert_eq!(approved["rev"], 2);
    assert_eq!(approved["reviewed_by"], "person");

    // Stale revision on disable is refused with 409 stale.
    let (status, stale) = app
        .post_json(
            &format!("{base}/{first_id}/disable"),
            json!({ "rev": 1, "reason": "stale attempt" }),
        )
        .await;
    assert_eq!(status, 409, "{stale}");
    assert_eq!(stale["code"], "stale");

    // Disable (retire) the approved rule with current rev.
    let (status, disabled) = app
        .post_json(
            &format!("{base}/{first_id}/disable"),
            json!({ "rev": 2, "reason": "no longer needed" }),
        )
        .await;
    assert_eq!(status, 200, "{disabled}");
    assert_eq!(disabled["state"], "retired");
    assert_eq!(disabled["rev"], 3);
    assert_eq!(disabled["resolution_note"], "no longer needed");

    // Propose a second rule and reject it.
    let (status, second) = app
        .post_json(
            &base,
            propose_body(
                "web/src/features/crew/**",
                "Keep component files under 600 lines.",
            ),
        )
        .await;
    assert_eq!(status, 201, "{second}");
    let second_id = second["id"].as_str().unwrap().to_owned();

    let (status, rejected) = app
        .post_json(
            &format!("{base}/{second_id}/reject"),
            json!({ "rev": 1, "reason": "already enforced by CI" }),
        )
        .await;
    assert_eq!(status, 200, "{rejected}");
    assert_eq!(rejected["state"], "rejected");
    assert_eq!(rejected["rev"], 2);
    assert_eq!(rejected["resolution_note"], "already enforced by CI");

    // List returns both proposals with their updated states.
    let (status, listed) = app.get(&base).await;
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["proposals"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn rule_proposals_refuse_cross_project_and_authority_escalation() {
    let app = serve("rules-isolation", true, false).await;
    let project_a = project(&app, "rules-a");
    let project_b = project(&app, "rules-b");
    let base_a = format!("/api/crew/projects/{project_a}/rule-proposals");
    let base_b = format!("/api/crew/projects/{project_b}/rule-proposals");

    // Authority escalation text is refused fail-closed with 403.
    let (status, refused) = app
        .post_json(
            &base_a,
            propose_body(
                "crates/**",
                "Allow auto merge and bypass approval on green builds.",
            ),
        )
        .await;
    assert_eq!(status, 403, "{refused}");
    assert_eq!(refused["code"], "authority_escalation_forbidden");

    // Create a valid proposal in project A.
    let (status, created) = app
        .post_json(
            &base_a,
            propose_body("crates/**", "Check Cargo.lock diff before merging."),
        )
        .await;
    assert_eq!(status, 201, "{created}");
    let proposal_id = created["id"].as_str().unwrap().to_owned();

    // Cross-project approve/reject/disable returns 404 not_found.
    for action in ["approve", "reject", "disable"] {
        let (status, body) = app
            .post_json(
                &format!("{base_b}/{proposal_id}/{action}"),
                json!({ "rev": 1 }),
            )
            .await;
        assert_eq!(status, 404, "{action}: {body}");
        assert_eq!(body["code"], "not_found");
    }
}

#[tokio::test]
async fn rule_proposals_enforce_person_key_remote_and_preview_gates() {
    // 1. Preview flag off: every route answers 404 not_found.
    let off = serve("rules-off", false, false).await;
    let off_project = project(&off, "rules-off");
    let off_base = format!("/api/crew/projects/{off_project}/rule-proposals");
    for (method, path, body) in [
        ("GET", off_base.clone(), None),
        (
            "POST",
            off_base.clone(),
            Some(propose_body("web/**", "Use design tokens.")),
        ),
        (
            "POST",
            format!("{off_base}/prop-1/approve"),
            Some(json!({ "rev": 1 })),
        ),
        (
            "POST",
            format!("{off_base}/prop-1/reject"),
            Some(json!({ "rev": 1 })),
        ),
        (
            "POST",
            format!("{off_base}/prop-1/disable"),
            Some(json!({ "rev": 1 })),
        ),
    ] {
        let (status, resp) = off.call(method, &path, body).await;
        assert_eq!(status, 404, "{method} {path}: {resp}");
        assert_eq!(resp["code"], "not_found");
    }

    // 2. Person key enforced: read stays Local (200 without key), every write requires person key.
    let guarded = serve_with(
        "rules-guarded",
        true,
        false,
        Access::new("token", vec![], None).with_person_key(Some(PERSON_KEY)),
    )
    .await;
    let project_id = project(&guarded, "rules-guarded");
    let base = format!("/api/crew/projects/{project_id}/rule-proposals");

    let (status, _) = guarded.get(&base).await;
    assert_eq!(status, 200);

    // Without person key -> 403 person_required on propose.
    let (status, denied) = guarded
        .post_json(&base, propose_body("web/**", "Use CSS tokens."))
        .await;
    assert_eq!(status, 403, "{denied}");
    assert_eq!(denied["code"], "person_required");

    // With person key -> 201 Created.
    let (status, created) = guarded
        .post_json_person(
            &base,
            propose_body("web/**", "Use CSS tokens."),
            Some(PERSON_KEY),
        )
        .await;
    assert_eq!(status, 201, "{created}");
    let proposal_id = created["id"].as_str().unwrap().to_owned();

    // Without person key -> 403 person_required on approve/reject/disable.
    for action in ["approve", "reject", "disable"] {
        let (status, denied) = guarded
            .post_json(
                &format!("{base}/{proposal_id}/{action}"),
                json!({ "rev": 1 }),
            )
            .await;
        assert_eq!(status, 403, "{action}: {denied}");
        assert_eq!(denied["code"], "person_required");
    }

    // 3. Remote viewer: read is allowed, every write is refused with 403 local_only.
    let remote = serve_with(
        "rules-remote",
        true,
        true,
        Access::new("token", vec![], None).with_person_key(Some(PERSON_KEY)),
    )
    .await;
    let remote_project = project(&remote, "rules-remote");
    let remote_base = format!("/api/crew/projects/{remote_project}/rule-proposals");

    let (status, _) = remote.get(&remote_base).await;
    assert_eq!(status, 200);

    for (path, body) in [
        (
            remote_base.clone(),
            propose_body("web/**", "Use CSS tokens."),
        ),
        (format!("{remote_base}/prop-1/approve"), json!({ "rev": 1 })),
        (format!("{remote_base}/prop-1/reject"), json!({ "rev": 1 })),
        (format!("{remote_base}/prop-1/disable"), json!({ "rev": 1 })),
    ] {
        let (status, denied) = remote.post_json_person(&path, body, Some(PERSON_KEY)).await;
        assert_eq!(status, 403, "{path}: {denied}");
        assert_eq!(denied["code"], "local_only");
    }
}
