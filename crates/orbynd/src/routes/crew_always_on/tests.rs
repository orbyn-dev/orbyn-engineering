//! HTTP transport tests for Always-On Crew (`/api/crew/projects/{id}/always-on`).

use orbyn_contracts::{
    AcquireRunnerLeaseRequest, AlwaysOnObservationKind, RecordObservationRequest,
};
use orbyn_core::crew::fixtures;
use serde_json::json;

use crate::routes::fixture;

#[tokio::test]
async fn always_on_http_trust_gate_person_gate_and_dismissal() {
    let served = fixture::serve_crew_with(
        "orbynd-crew-always-on",
        true,
        false,
        fixture::person_access("person-key"),
    );
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "AlwaysOnHttp",
        false,
    );
    let base = format!("/api/crew/projects/{}/always-on", project.id);

    // Untrusted project refused even with person key.
    assert_eq!(served.call_person("GET", &base, None, true).await.0, 403);

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Local GET works once trusted.
    let (status, empty) = served.call_person("GET", &base, None, false).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["observations"], json!([]));
    assert_eq!(empty["runnerLeases"], json!([]));

    let obs = served
        .core
        .record_always_on_observation(
            &project.id,
            RecordObservationRequest {
                kind: AlwaysOnObservationKind::CiFailure,
                source_key: "github:ci".into(),
                revision: "deadbeef".into(),
                dedup_key: "ci:main".into(),
                summary: "Unit test failed".into(),
                owned_paths: vec![],
                evidence_uri: None,
                status: None,
            },
            None,
        )
        .unwrap();

    let dismiss_path = format!("{base}/observations/{}/dismiss", obs.id);

    // Non-person dismissal is refused (403 person_required).
    assert_eq!(
        served
            .call_person("POST", &dismiss_path, None, false)
            .await
            .0,
        403
    );

    // Person dismissal succeeds.
    let (status, dismissed) = served.call_person("POST", &dismiss_path, None, true).await;
    assert_eq!(status, 200, "{dismissed}");
    assert_eq!(dismissed["status"], json!("dismissed"));

    // Acquire a runner lease and verify GET never leaks leaseToken.
    let _ = served
        .core
        .acquire_runner_lease(
            &project.id,
            AcquireRunnerLeaseRequest {
                job_key: "ci-watch".into(),
                owner_host: "laptop-mac".into(),
                ttl_secs: 60,
                stuck_timeout_secs: 180,
            },
            None,
        )
        .unwrap()
        .expect("lease acquired");
    let (status, snapshot) = served.call_person("GET", &base, None, false).await;
    assert_eq!(status, 200, "{snapshot}");
    assert_eq!(
        snapshot["runnerLeases"][0]["ownerHost"],
        json!("laptop-mac")
    );
    assert!(snapshot["runnerLeases"][0].get("leaseToken").is_none());
}
