//! HTTP transport tests for Living Engineering Memory (`/api/crew/projects/{id}/decisions`).

use orbyn_core::crew::fixtures;
use serde_json::json;

use super::fixture;

#[tokio::test]
async fn decisions_http_lifecycle_trust_gate_person_gate_and_futures_promotion() {
    let served = fixture::serve_crew_with(
        "orbynd-crew-decisions",
        true,
        false,
        fixture::person_access("person-key"),
    );
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "Decisions",
        false,
    );
    let base = format!("/api/crew/projects/{}/decisions", project.id);

    // Untrusted project refused
    assert_eq!(served.call_person("GET", &base, None, true).await.0, 403);

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Local GET works once trusted
    let (status, empty) = served.call_person("GET", &base, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(empty["decisions"], json!([]));

    let create_body = json!({
        "domain": "settings",
        "settingKey": "notifications",
        "title": "Notifications override policy",
        "ruleSummary": "Preserve explicit user choice",
        "choiceKind": "preserve",
        "originRevision": "rev-1"
    });

    // Non-person write refused
    assert_eq!(
        served
            .call_person("POST", &base, Some(create_body.clone()), false)
            .await
            .0,
        403
    );

    // Person record + idempotent repeat
    let (status, created) = served
        .call_person("POST", &base, Some(create_body.clone()), true)
        .await;
    assert_eq!(status, 200, "{created}");
    let decision_id = created["id"].as_str().unwrap().to_owned();
    let (status, repeated) = served
        .call_person("POST", &base, Some(create_body), true)
        .await;
    assert_eq!(status, 200);
    assert_eq!(repeated["id"], decision_id);

    // Supersede
    let supersede_path = format!("{base}/{decision_id}/supersede");
    let supersede_body = json!({
        "ruleSummary": "Follow org default policy",
        "choiceKind": "policy",
        "originRevision": "rev-2"
    });
    assert_eq!(
        served
            .call_person("POST", &supersede_path, Some(supersede_body.clone()), false)
            .await
            .0,
        403
    );
    let (status, superseded) = served
        .call_person("POST", &supersede_path, Some(supersede_body), true)
        .await;
    assert_eq!(status, 200, "{superseded}");
    assert_eq!(superseded["versions"].as_array().unwrap().len(), 2);
    assert_eq!(superseded["versions"][0]["lifecycleState"], "superseded");

    // Attach evidence
    let evidence_path = format!("{base}/{decision_id}/evidence");
    let evidence_body = json!({
        "checkId": "ci:notif-test",
        "checkKind": "project_test",
        "testedRevision": "rev-2",
        "configDigest": "cfg-2",
        "result": "pass"
    });
    assert_eq!(
        served
            .call_person("POST", &evidence_path, Some(evidence_body.clone()), false)
            .await
            .0,
        403
    );
    let (status, evidenced) = served
        .call_person("POST", &evidence_path, Some(evidence_body), true)
        .await;
    assert_eq!(status, 200, "{evidenced}");
    assert_eq!(
        evidenced["currentVersion"]["evidence"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Delete
    let delete_path = format!("{base}/{decision_id}");
    assert_eq!(
        served
            .call_person("DELETE", &delete_path, None, false)
            .await
            .0,
        403
    );
    assert_eq!(
        served
            .call_person("DELETE", &delete_path, None, true)
            .await
            .0,
        200
    );
    let (status, after_delete) = served.call_person("GET", &base, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(after_delete["decisions"], json!([]));

    // Futures decide with save_kind = "project_rule" promotes to CrewDecision
    let futures_base = format!("/api/crew/projects/{}/futures", project.id);
    let (status, preview) = served
        .call_person(
            "POST",
            &format!("{futures_base}/preview"),
            Some(json!({"operation":{"kind":"paradox","fixture":"notifications"}})),
            true,
        )
        .await;
    assert_eq!(status, 200, "{preview}");
    let exp_id = preview["id"].as_str().unwrap();
    let digest = preview["digest"].as_str().unwrap();
    assert_eq!(
        served
            .call_person(
                "POST",
                &format!("{futures_base}/{exp_id}/start"),
                Some(json!({"digest": digest})),
                true,
            )
            .await
            .0,
        200
    );
    let (status, decided) = served
        .call_person(
            "POST",
            &format!("{futures_base}/{exp_id}/decide"),
            Some(json!({
                "digest": digest,
                "choice": "preserve",
                "save_kind": "project_rule"
            })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{decided}");
    let (status, listed) = served.call_person("GET", &base, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(listed["decisions"].as_array().unwrap().len(), 1);
    assert_eq!(listed["decisions"][0]["settingKey"], "notifications");
}

#[tokio::test]
async fn intent_debug_route_enforces_preview_person_gate_and_never_mutates() {
    let preview_off = fixture::serve_crew_with(
        "orbynd-intent-debug-off",
        false,
        false,
        fixture::person_access("person-key"),
    );
    let (status, _) = preview_off
        .call_person(
            "POST",
            "/api/crew/projects/proj-1/decisions/dec-1/intent-debug",
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(status, 404);

    let served = fixture::serve_crew_with(
        "orbynd-intent-debug",
        true,
        false,
        fixture::person_access("person-key"),
    );
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "IntentDebug",
        false,
    );
    let base = format!("/api/crew/projects/{}/decisions", project.id);

    // Untrusted project refused with 403 even with valid auth + person key (and before body validation).
    assert_eq!(
        served
            .call_person(
                "POST",
                &format!("{base}/dec-1/intent-debug"),
                Some(json!({ "decisionId": "mismatched" })),
                true,
            )
            .await
            .0,
        403
    );

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    let (status, created) = served
        .call_person(
            "POST",
            &base,
            Some(json!({
                "domain": "caching",
                "settingKey": "read_cache_ttl",
                "title": "Cache reads while upstream limit is 100 req/min",
                "ruleSummary": "Cache upstream reads locally",
                "choiceKind": "cache",
                "rationale": "Upstream API originally enforced 100 req/min ceiling",
                "sourceKind": "person_direct",
                "sourceRefId": "ADR-042",
                "originRevision": "rev-1"
            })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{created}");
    let decision_id = created["id"].as_str().unwrap().to_owned();
    let intent_path = format!("{base}/{decision_id}/intent-debug");
    let body = json!({
        "premises": [{
            "id": "rate-limit",
            "description": "Upstream API ceiling",
            "originalConstraint": {
                "kind": "limit",
                "metric": "rate_limit",
                "value": 100,
                "unit": "req/min",
                "upperBound": true
            },
            "observedConstraint": {
                "kind": "limit",
                "metric": "rate_limit",
                "value": 1000,
                "unit": "req/min",
                "upperBound": true
            }
        }],
        "consumerObligations": [
            {
                "consumerId": "consumer-b",
                "requirement": "Offline sync reader",
                "documented": true,
                "citation": {
                    "revision": "rev-1",
                    "reference": "ci://b",
                    "excerpt": "Offline sync reader [healthy]"
                },
                "checkId": "chk-offline"
            },
            {
                "consumerId": "consumer-c",
                "requirement": "Undocumented reader",
                "documented": false,
                "checkId": "chk-undocumented"
            }
        ],
        "observations": [
            {
                "consumerId": "consumer-b",
                "checkId": "chk-offline",
                "mode": "disconnectedOffline",
                "arm": "withoutDecision",
                "passed": false,
                "detail": "offline sync requires local cache"
            },
            {
                "consumerId": "consumer-c",
                "checkId": "chk-undocumented",
                "mode": "relaxedConstraint",
                "arm": "withoutDecision",
                "passed": true,
                "detail": "undocumented consumer ran"
            }
        ]
    });

    // Missing service token -> 401
    let (status, _) = served
        .call_as("POST", &intent_path, Some(body.clone()), None, None)
        .await;
    assert_eq!(status, 401);

    // Missing person key -> 403 person_required
    let (status, refused) = served
        .call_person("POST", &intent_path, Some(body.clone()), false)
        .await;
    assert_eq!(status, 403, "{refused}");
    assert_eq!(refused["code"], "person_required");

    // Authorized person -> 200 with humanAmendmentRequired: true and zero mutation
    let (status, before_list) = served.call_person("GET", &base, None, false).await;
    assert_eq!(status, 200);
    let (status, report) = served
        .call_person("POST", &intent_path, Some(body), true)
        .await;
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["decisionId"], decision_id);
    assert_eq!(report["humanAmendmentRequired"], true);
    assert_eq!(report["rationaleStatus"], "documentedFact");
    assert_eq!(report["premiseVerdicts"][0]["status"], "obsolete");
    assert_eq!(
        report["remainingObligations"][0]["consumerId"],
        "consumer-b"
    );
    assert_eq!(report["unknownConsumers"][0]["consumerId"], "consumer-c");
    assert!(!report["provenanceCitations"].as_array().unwrap().is_empty());

    let (status, after_list) = served.call_person("GET", &base, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(before_list, after_list);
}

#[tokio::test]
async fn intent_debug_route_empty_body_auto_discovers_project_evidence() {
    use orbyn_contracts::{AlwaysOnObservationKind, RecordObservationRequest};

    let served = fixture::serve_crew_with(
        "orbynd-intent-debug-auto",
        true,
        false,
        fixture::person_access("person-key"),
    );
    let repo = served.dir.join("repo");
    fixtures::git(&repo, &["init", "-q"]);
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(repo.join("docs")).unwrap();
    std::fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\ntokio = \"1.40.0\"\n",
    )
    .unwrap();
    std::fs::write(repo.join("src/client.rs"), "// client\n").unwrap();
    std::fs::write(repo.join("docs/adr-042.md"), "# ADR-042\n").unwrap();
    fixtures::git(&repo, &["add", "."]);
    fixtures::git(&repo, &["commit", "-m", "init"]);
    let head = fixtures::git(&repo, &["rev-parse", "HEAD"]);

    let project = fixtures::project(&served.core, &repo.to_string_lossy(), "HttpAuto", true);
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    let base = format!("/api/crew/projects/{}/decisions", project.id);
    let (status, created) = served
        .call_person(
            "POST",
            &base,
            Some(json!({
                "domain": "runtime",
                "settingKey": "tokio_pin",
                "title": "Pin tokio 1.20.0",
                "ruleSummary": "Keep tokio at 1.20.0",
                "choiceKind": "pin",
                "rationale": "Legacy runtime relies on tokio 1.20.0",
                "sourceKind": "adr_import",
                "sourceRefId": "docs/adr-042.md",
                "originRevision": head,
                "scopes": [
                    { "scopeKind": "repo_path", "scopeValue": "src/client.rs" },
                    { "scopeKind": "dependency", "scopeValue": "tokio=1.20.0" }
                ]
            })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{created}");
    let decision_id = created["id"].as_str().unwrap().to_owned();

    served
        .core
        .record_always_on_observation(
            &project.id,
            RecordObservationRequest {
                kind: AlwaysOnObservationKind::CiFailure,
                source_key: "ci-client".into(),
                revision: head.clone(),
                dedup_key: "ci:client:head".into(),
                summary: "Client CI check failed".into(),
                owned_paths: vec!["src/client.rs".into()],
                evidence_uri: Some("ci://client-fail".into()),
                status: None,
            },
            None,
        )
        .unwrap();

    let intent_path = format!("{base}/{decision_id}/intent-debug");
    let (status, report) = served
        .call_person("POST", &intent_path, Some(json!({})), true)
        .await;
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["decisionId"], decision_id);
    assert_eq!(report["revision"], head);
    assert_eq!(report["humanAmendmentRequired"], true);
    assert_eq!(report["rationaleStatus"], "documentedFact");
    assert_eq!(report["premiseVerdicts"][0]["status"], "obsolete");
    assert_eq!(
        report["remainingObligations"][0]["consumerId"],
        "ci_failure:ci-client"
    );
    assert!(
        report["autoDiscoveredSources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "manifest:Cargo.toml:cargo:tokio@1.40.0")
    );
}
