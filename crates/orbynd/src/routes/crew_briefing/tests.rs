//! HTTP transport tests for Crew Return Briefing & Connected Conditional Routines.

use std::sync::Arc;

use orbyn_contracts::{AlwaysOnObservationKind, RecordObservationRequest};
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
    serve_with(Some(Vec::new())).await
}

/// `None` keeps the compiled default (both pilot reads registered); `Some` sets the selector.
async fn serve_with(kernel_reads: Option<Vec<String>>) -> Served {
    serve_with_preview(true, kernel_reads).await
}

async fn serve_with_preview(crew_preview: bool, kernel_reads: Option<Vec<String>>) -> Served {
    let folder = TempDir::new("orbynd-crew-briefing");
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir.clone(), "http://127.0.0.1:1".into());
    config.crew_preview = crew_preview;
    config.crew_confine_workers = false;
    if let Some(kernel_reads) = kernel_reads {
        config.kernel_reads = kernel_reads;
    }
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
async fn briefing_and_routines_http_trust_and_person_gates() {
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "BriefingHttp",
        false,
    );
    let briefing_url = format!("/api/crew/projects/{}/briefing", project.id);
    let routines_url = format!("/api/crew/projects/{}/routines", project.id);

    // Untrusted project refused even with person key.
    assert_eq!(served.call("GET", &briefing_url, true, None).await.0, 403);

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Local GET briefing succeeds once trusted.
    let (status, empty) = served.call("GET", &briefing_url, false, None).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["routines"], json!([]));
    assert_eq!(empty["unresolvedBlockers"], json!([]));

    let payload = json!({
        "name": "Visual check on design change",
        "triggerKind": "design_change",
        "actionKind": "run_visual_check",
        "requiresApproval": true,
        "quietHoursStart": 22,
        "quietHoursEnd": 6
    });

    // Non-person routine creation is refused (403 person_required).
    assert_eq!(
        served
            .call("POST", &routines_url, false, Some(payload.clone()))
            .await
            .0,
        403
    );

    // Person routine creation succeeds.
    let (status, created) = served
        .call("POST", &routines_url, true, Some(payload))
        .await;
    assert_eq!(status, 201, "{created}");
    let routine_id = created["id"].as_str().unwrap().to_owned();

    // Briefing now lists the created routine.
    let (status, after_create) = served.call("GET", &briefing_url, false, None).await;
    assert_eq!(status, 200);
    assert_eq!(after_create["routines"].as_array().unwrap().len(), 1);

    let delete_url = format!("{routines_url}/{routine_id}");
    // Non-person delete refused.
    assert_eq!(served.call("DELETE", &delete_url, false, None).await.0, 403);
    // Person delete succeeds.
    assert_eq!(served.call("DELETE", &delete_url, true, None).await.0, 204);

    // Paused mutating routine requires a person to approve; approving executes and clears the blocker.
    let (_, mutating) = served
        .call(
            "POST",
            &routines_url,
            true,
            Some(json!({
                "name": "Prepare fix", "triggerKind": "ci_failure",
                "actionKind": "prepare_correction", "requiresApproval": true
            })),
        )
        .await;
    let mutating_id = mutating["id"].as_str().unwrap().to_owned();
    served
        .core
        .record_always_on_observation(
            &project.id,
            RecordObservationRequest {
                kind: AlwaysOnObservationKind::CiFailure,
                source_key: "ci:pr".into(),
                revision: "rev-http-1".into(),
                dedup_key: "ci:pr:unit".into(),
                summary: "Unit failure".into(),
                owned_paths: vec![],
                evidence_uri: None,
                status: None,
            },
            None,
        )
        .unwrap();
    let approve_url = format!("{routines_url}/{mutating_id}/approve");
    let body = json!({ "sourceRevision": "rev-http-1" });
    assert_eq!(
        served
            .call("POST", &approve_url, false, Some(body.clone()))
            .await
            .0,
        403
    );
    let (status, receipt) = served.call("POST", &approve_url, true, Some(body)).await;
    assert_eq!(status, 200, "{receipt}");
    assert_eq!(receipt["status"], "completed");
    let (_, after_approve) = served.call("GET", &briefing_url, false, None).await;
    assert!(
        after_approve["unresolvedBlockers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["source"] != "routine")
    );

    // Linking one routine to another is a Person route with static cycle rejection.
    let (_, second) = served
        .call(
            "POST",
            &routines_url,
            true,
            Some(json!({
                "name": "Review fix", "triggerKind": "ci_failure",
                "actionKind": "independent_review", "requiresApproval": false
            })),
        )
        .await;
    let second_id = second["id"].as_str().unwrap().to_owned();
    let link_url = format!("{routines_url}/{mutating_id}/link");
    let link_body = json!({ "nextRoutineId": second_id });
    assert_eq!(
        served
            .call("POST", &link_url, false, Some(link_body.clone()))
            .await
            .0,
        403
    );
    let (status, linked) = served.call("POST", &link_url, true, Some(link_body)).await;
    assert_eq!(status, 200, "{linked}");
    assert_eq!(linked["nextRoutineId"], json!(second_id));
}

#[tokio::test]
async fn registered_briefing_read_keeps_the_http_contract_and_gates() {
    let served = serve_with(Some(vec!["crew.briefing.read.v1".to_owned()])).await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "BriefingKernelHttp",
        false,
    );
    let briefing_url = format!("/api/crew/projects/{}/briefing", project.id);

    // The route gate and trust check still answer before the registered read can run.
    assert_eq!(served.call("GET", &briefing_url, true, None).await.0, 403);
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    let (status, empty) = served.call("GET", &briefing_url, false, None).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["routines"], json!([]));
    assert_eq!(empty["discoveredRegressions"], json!([]));
    assert!(
        empty["generatedAt"]
            .as_str()
            .is_some_and(|at| at.ends_with('Z'))
    );

    served
        .core
        .record_always_on_observation(
            &project.id,
            RecordObservationRequest {
                kind: AlwaysOnObservationKind::CiFailure,
                source_key: "github:ci".into(),
                revision: "rev-2".into(),
                dedup_key: "ci:main:unit".into(),
                summary: "Unit suite failed on auth_refresh".into(),
                owned_paths: vec![],
                evidence_uri: None,
                status: None,
            },
            None,
        )
        .unwrap();
    let (status, body) = served.call("GET", &briefing_url, false, None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["discoveredRegressions"].as_array().unwrap().len(), 1);
    assert_eq!(
        body["discoveredRegressions"][0]["title"],
        "ci_failure: github:ci"
    );
    assert_eq!(body["discoveredRegressions"][0]["severity"], "critical");
}

#[tokio::test]
async fn default_briefing_read_serves_the_same_http_contract() {
    // No kernel_reads override: the compiled default selects both pilot reads.
    let served = serve_with(None).await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "BriefingDefaultHttp",
        false,
    );
    let briefing_url = format!("/api/crew/projects/{}/briefing", project.id);
    assert_eq!(served.call("GET", &briefing_url, true, None).await.0, 403);
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    let (status, empty) = served.call("GET", &briefing_url, false, None).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["routines"], json!([]));
    assert!(
        empty["generatedAt"]
            .as_str()
            .is_some_and(|at| at.ends_with('Z'))
    );
}

#[tokio::test]
async fn outcome_digest_http_contract_inverted_window_and_preview_gate() {
    // Crew Preview off fails closed with 404.
    let preview_off = serve_with_preview(false, Some(Vec::new())).await;
    let off_project = fixtures::project(
        &preview_off.core,
        &preview_off.dir.to_string_lossy(),
        "DigestPreviewOff",
        true,
    );
    let off_url = format!("/api/crew/projects/{}/outcome-digest", off_project.id);
    assert_eq!(preview_off.call("GET", &off_url, false, None).await.0, 404);

    // Crew Preview on enforces trust, serves default 7-day window, and rejects inverted windows.
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "DigestHttp",
        false,
    );
    let base_url = format!("/api/crew/projects/{}/outcome-digest", project.id);

    // Untrusted project refused with 403.
    assert_eq!(served.call("GET", &base_url, false, None).await.0, 403);

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Default 7-day window succeeds with expected payload shape.
    let (status, digest) = served.call("GET", &base_url, false, None).await;
    assert_eq!(status, 200, "{digest}");
    assert_eq!(digest["project_id"], json!(project.id));
    let start_ms = digest["window_start_ms"].as_i64().unwrap();
    let end_ms = digest["window_end_ms"].as_i64().unwrap();
    assert_eq!(end_ms - start_ms, 7 * 24 * 60 * 60 * 1_000);
    assert_eq!(digest["total_candidates"], json!(0));
    assert_eq!(digest["verified_count"], json!(0));
    assert_eq!(digest["failed_count"], json!(0));
    assert_eq!(digest["unknown_count"], json!(0));
    assert_eq!(digest["cancelled_count"], json!(0));
    assert_eq!(digest["reversals_count"], json!(0));
    assert_eq!(digest["verified_reversals_count"], json!(0));
    assert_eq!(digest["cost_micros_by_unit"], json!({}));
    assert_eq!(digest["partial_data_reasons"], json!([]));
    assert_eq!(digest["evidence_links"], json!([]));

    // Explicit window bounds are echoed verbatim.
    let explicit_url =
        format!("{base_url}?window_start_ms=1700000000000&window_end_ms=1700086400000");
    let (status, explicit) = served.call("GET", &explicit_url, false, None).await;
    assert_eq!(status, 200, "{explicit}");
    assert_eq!(explicit["window_start_ms"], json!(1_700_000_000_000_i64));
    assert_eq!(explicit["window_end_ms"], json!(1_700_086_400_000_i64));

    // Inverted window is rejected with 400.
    let inverted_url =
        format!("{base_url}?window_start_ms=1700086400000&window_end_ms=1700000000000");
    let (status, err) = served.call("GET", &inverted_url, false, None).await;
    assert_eq!(status, 400, "{err}");
}
