//! HTTP transport tests for Autonomous Engineering Maintenance (`/api/crew/projects/{id}/maintenance`).

use std::sync::Arc;

use orbyn_core::crew::fixtures;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use crate::http::AppState;
use crate::http::access::Access;
use crate::routes::fixture::{Server, TempDir};
use crate::routes::router;

struct Served {
    port: u16,
    core: Arc<Core>,
    dir: std::path::PathBuf,
    _served: Server,
}

async fn serve() -> Served {
    let folder = TempDir::new("orbynd-crew-maintenance");
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir.clone(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    let app = router(AppState {
        core: core.clone(),
        claude_auth: Arc::new(
            orbyn_core::agents::driver::claude::account::auth::ClaudeAuthManager::new(),
        ),
        access: Arc::new(Access::new("token", vec![], None).with_person_key(Some("person-key"))),
        remote: false,
        ui_dir: None,
        images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
    });
    let served = Server::start(app, folder);
    let port = served.port();
    Served {
        port,
        core,
        dir,
        _served: served,
    }
}

impl Served {
    async fn call(
        &self,
        method: &str,
        path: &str,
        person: bool,
        body: Option<Value>,
    ) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut req = reqwest::Client::new()
            .request(method.parse().unwrap(), url)
            .bearer_auth("token");
        if person {
            req = req.header("x-orbyn-person", "person-key");
        }
        if let Some(payload) = body {
            req = req.json(&payload);
        }
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn maintenance_http_trust_person_gate_and_watcher_toggle() {
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "MaintHttp",
        false,
    );
    let base = format!("/api/crew/projects/{}/maintenance", project.id);
    let features_url = format!("{base}/features");

    // Untrusted project refused even with person key.
    assert_eq!(served.call("GET", &base, true, None).await.0, 403);

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Local GET succeeds once trusted.
    let (status, empty) = served.call("GET", &base, false, None).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["features"], json!([]));

    let payload = json!({
        "featureKey": "checkout",
        "title": "Checkout Flow",
        "boundPaths": ["src/checkout"],
        "verifiedRevision": "rev-1",
        "evidenceUri": "artifact://checkout-v1"
    });

    // Non-person register refused (403).
    assert_eq!(
        served
            .call("POST", &features_url, false, Some(payload.clone()))
            .await
            .0,
        403
    );

    // Person authority alone cannot turn a supplied revision and URI into proof.
    let (status, _) = served
        .call("POST", &features_url, true, Some(payload))
        .await;
    assert!((400..500).contains(&status));
    let payload = json!({
        "featureKey": "checkout",
        "title": "Checkout Flow",
        "boundPaths": ["src/checkout"],
        "boundCheckIds": ["checkout-test"]
    });
    // A fresh watcher starts at risk until the matching checks gate runs.
    let (status, created) = served
        .call("POST", &features_url, true, Some(payload))
        .await;
    assert_eq!(status, 201, "{created}");
    assert_eq!(created["healthState"], json!("at_risk"));
    let feature_id = created["id"].as_str().unwrap().to_owned();

    let watcher_url = format!("{features_url}/{feature_id}/watcher");
    // Non-person watcher toggle refused.
    assert_eq!(
        served
            .call(
                "POST",
                &watcher_url,
                false,
                Some(json!({ "enabled": false }))
            )
            .await
            .0,
        403
    );

    // Person watcher disable succeeds and does not manufacture evidence.
    let (status, toggled) = served
        .call(
            "POST",
            &watcher_url,
            true,
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(status, 200, "{toggled}");
    assert_eq!(toggled["watcherEnabled"], json!(false));
    assert!(toggled["verifiedRevision"].is_null());
    assert!(toggled["evidenceUri"].is_null());

    // Bulk watcher toggle is one Person request and preserves health state.
    let watcher_all_url = format!("{base}/watcher");
    assert_eq!(
        served
            .call(
                "POST",
                &watcher_all_url,
                false,
                Some(json!({ "enabled": true }))
            )
            .await
            .0,
        403
    );
    let (status, all) = served
        .call(
            "POST",
            &watcher_all_url,
            true,
            Some(json!({ "enabled": true })),
        )
        .await;
    assert_eq!(status, 200, "{all}");
    assert_eq!(all["features"][0]["watcherEnabled"], json!(true));
    assert_eq!(all["features"][0]["healthState"], json!("at_risk"));

    // Bounded repair creates a real proposal and Inbox item.
    let repair_url = format!("{features_url}/{feature_id}/repair");
    let repair_body = json!({ "revision": "rev-http-repair" });
    assert_eq!(
        served
            .call("POST", &repair_url, false, Some(repair_body.clone()))
            .await
            .0,
        403
    );
    let (status, decision) = served
        .call("POST", &repair_url, true, Some(repair_body))
        .await;
    assert_eq!(status, 200, "{decision}");
    assert_eq!(decision["allowed"], json!(true));
    let proposal_id = decision["proposalId"].as_str().expect("proposal id");
    let inbox = served.core.crew_needs_you().unwrap();
    assert!(inbox.items.iter().any(|item| item.kind
        == orbyn_contracts::NeedsYouKind::RepairProposal
        && item.id == proposal_id));
}

#[tokio::test]
async fn maintenance_design_frames_need_person_and_route_design_change() {
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "MaintDesignHttp",
        false,
    );
    let design_url = format!(
        "/api/crew/projects/{}/maintenance/design-frames",
        project.id
    );
    let body = json!({ "frames": ["frame-login"], "revision": "design-http-1" });

    // An untrusted project is refused even for a person.
    assert_eq!(
        served
            .call("POST", &design_url, true, Some(body.clone()))
            .await
            .0,
        403
    );
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    // A local caller without the person key cannot report design drift.
    assert_eq!(
        served
            .call("POST", &design_url, false, Some(body.clone()))
            .await
            .0,
        403
    );

    let ts = orbyn_core::util::now();
    let frames = vec!["frame-login".to_owned()];
    served
        .core
        .store
        .upsert_crew_feature_health(orbyn_core::store::crew_maintenance::RegisterFeatureParams {
            id: "feat-design-http",
            project_id: &project.id,
            feature_key: "checkout",
            title: "Checkout",
            health_state: orbyn_contracts::FeatureHealthState::Verified,
            bound_decision_ids: &[],
            bound_check_ids: &[],
            bound_paths: &[],
            bound_design_frames: &frames,
            verified_revision: Some("rev-1"),
            watcher_enabled: true,
            evidence_uri: Some("artifact://checkout"),
            now_ts: &ts,
        })
        .unwrap();
    let routine = served
        .core
        .create_crew_routine_chain(
            &project.id,
            serde_json::from_value(json!({
                "name": "Compare drift",
                "triggerKind": "design_change",
                "actionKind": "compare_design_drift",
                "requiresApproval": false
            }))
            .unwrap(),
            "person",
        )
        .unwrap();
    let (status, result) = served.call("POST", &design_url, true, Some(body)).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["affectedFeatures"].as_array().unwrap().len(), 1);
    assert_eq!(
        result["affectedFeatures"][0]["id"],
        json!("feat-design-http")
    );
    assert_eq!(
        result["affectedFeatures"][0]["healthState"],
        json!("at_risk")
    );
    let observations = served
        .core
        .store
        .list_always_on_observations(&project.id)
        .unwrap();
    assert!(observations.iter().any(|observation| {
        observation.kind == orbyn_contracts::AlwaysOnObservationKind::DesignDrift
            && observation.source_key == "frame-login"
            && observation.revision == "design-http-1"
    }));
    let receipt = served
        .core
        .store
        .get_crew_routine_receipt(&project.id, &routine.id, "design-http-1")
        .unwrap()
        .expect("routine receipt");
    assert_eq!(
        receipt.status,
        orbyn_contracts::RoutineReceiptStatus::Completed
    );
    // An empty revision is rejected without touching features.
    let invalid = json!({ "frames": ["frame-login"], "revision": "   " });
    let (status, _) = served.call("POST", &design_url, true, Some(invalid)).await;
    assert!((400..500).contains(&status), "status {status}");
    // An unknown field is rejected without touching features.
    let unknown = json!({ "frames": ["frame-login"], "revision": "design-http-2", "extra": true });
    let (status, _) = served.call("POST", &design_url, true, Some(unknown)).await;
    assert!((400..500).contains(&status), "status {status}");
}

#[tokio::test]
async fn autonomous_maintenance_http_policy_pause_revoke_and_trigger() {
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "MaintAutoHttp",
        false,
    );
    let base = format!("/api/crew/projects/{}/maintenance", project.id);
    let policy_url = format!("{base}/policy");
    let pause_url = format!("{base}/pause");
    let revoke_url = format!("{base}/revoke");
    let trigger_url = format!("{base}/trigger");
    let policy_body = json!({
        "mode": "autonomous",
        "enabledWorkflows": ["counterexamples"],
        "allowedPaths": ["crates/"],
        "allowedTools": ["cargo_test"],
        "allowedRoles": ["builder", "reviewer"],
        "maxConcurrency": 2,
        "timeBudgetSecs": 300,
        "costBudgetCents": 100
    });

    assert_eq!(
        served
            .call("PUT", &policy_url, true, Some(policy_body.clone()))
            .await
            .0,
        403
    );
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    let trigger_body = json!({
        "workflow": "counterexamples",
        "sourceRevision": "rev-1",
        "triggerOrigin": "reproducible_regression",
        "triggerEvidenceDigest": "digest-1",
        "featureKey": "checkout"
    });
    // Non-person refused for all autonomous mutation endpoints.
    for (m, u, b) in [
        ("PUT", &policy_url, Some(policy_body.clone())),
        ("POST", &pause_url, Some(json!({ "paused": true }))),
        ("POST", &revoke_url, None),
        ("POST", &trigger_url, Some(trigger_body.clone())),
    ] {
        assert_eq!(served.call(m, u, false, b).await.0, 403);
    }

    // Person configures policy -> reflected in GET /maintenance.
    let (status, saved) = served
        .call("PUT", &policy_url, true, Some(policy_body))
        .await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["mode"], json!("autonomous"));

    let (status, state) = served.call("GET", &base, false, None).await;
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["policy"]["mode"], json!("autonomous"));

    // Trigger without runner blocks cleanly (never fabricates a pass).
    let (status, triggered) = served
        .call("POST", &trigger_url, true, Some(trigger_body))
        .await;
    assert_eq!(status, 200, "{triggered}");
    assert_eq!(triggered["decision"], json!("block"));
    assert_eq!(triggered["status"], json!("blocked"));

    // A stale decision must never fall back to an ordinary policy change.
    for (url, body) in [
        (&pause_url, json!({ "paused": false, "jobKey": "missing" })),
        (&revoke_url, json!({ "jobKey": "missing" })),
    ] {
        assert_eq!(
            served.call("POST", url, false, Some(body.clone())).await.0,
            403
        );
        assert_eq!(served.call("POST", url, true, Some(body)).await.0, 400);
    }
    let (_, unchanged) = served.call("GET", &base, false, None).await;
    assert_eq!(unchanged["policy"], saved);

    // Pause and revoke update policy state cleanly.
    for (p, exp) in [(true, true), (false, false)] {
        let (s, v) = served
            .call("POST", &pause_url, true, Some(json!({ "paused": p })))
            .await;
        assert_eq!((s, v["paused"].clone()), (200, json!(exp)));
    }
    // Resolve two interrupted attempts through the person routes, without replay.
    for (key, url, body, confirmed) in [
        (
            "confirm",
            &pause_url,
            json!({"paused": false, "jobKey": "confirm"}),
            true,
        ),
        ("discard", &revoke_url, json!({"jobKey": "discard"}), false),
    ] {
        let job = serde_json::from_value(json!({
            "jobKey": key, "projectId": project.id, "workflow": "counterexamples",
            "sourceRevision": "rev-1", "triggerOrigin": "reproducible_regression",
            "status": "paused_uncertain_effect", "provisionalOnly": false,
            "hadExternalSideEffect": true, "receiptConfirmed": false,
            "spentTimeSecs": 1, "spentCostCents": 1, "summary": "interrupted",
            "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z"
        }))
        .unwrap();
        served
            .core
            .store
            .insert_or_coalesce_maintenance_job(&job)
            .unwrap();
        let (status, result) = served.call("POST", url, true, Some(body)).await;
        assert_eq!(status, 200, "{result}");
        assert_eq!(result["revoked"], json!(!confirmed));
        let jobs = served
            .core
            .store
            .list_maintenance_jobs(&project.id)
            .unwrap();
        let resolved = jobs.iter().find(|job| job.job_key == key).unwrap();
        assert_eq!(
            serde_json::to_value(resolved.status).unwrap(),
            json!("cancelled")
        );
        assert_eq!(resolved.receipt_confirmed, confirmed);
    }
    let (status, revoked) = served.call("POST", &revoke_url, true, None).await;
    assert_eq!((status, revoked["revoked"].clone()), (200, json!(true)));

    // Unknown field and invalid policy payloads return 400.
    assert_eq!(
        served
            .call(
                "POST",
                &pause_url,
                true,
                Some(json!({ "paused": true, "extra": 1 }))
            )
            .await
            .0,
        400
    );
    for invalid in [
        json!({ "mode": "continuous", "enabledWorkflows": ["counterexamples"], "maxConcurrency": 1, "timeBudgetSecs": 60, "costBudgetCents": 10 }),
        json!({ "mode": "autonomous", "enabledWorkflows": ["counterexamples"], "maxConcurrency": 1, "timeBudgetSecs": 0, "costBudgetCents": 10 }),
        json!({ "mode": "autonomous", "enabledWorkflows": ["counterexamples"], "allowedPaths": ["../secret"], "maxConcurrency": 1, "timeBudgetSecs": 60, "costBudgetCents": 10 }),
    ] {
        assert_eq!(
            served.call("PUT", &policy_url, true, Some(invalid)).await.0,
            400
        );
    }
}
