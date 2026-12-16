//! HTTP transport tests for Always-On Crew (`/api/crew/projects/{id}/always-on`).

use std::sync::Arc;

use orbyn_contracts::{
    AcquireRunnerLeaseRequest, AlwaysOnObservationKind, RecordObservationRequest,
};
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
    let folder = TempDir::new("orbynd-crew-always-on");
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
    async fn call(&self, method: &str, path: &str, person: bool) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut req = reqwest::Client::new()
            .request(method.parse().unwrap(), url)
            .bearer_auth("token");
        if person {
            req = req.header("x-orbyn-person", "person-key");
        }
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn always_on_http_trust_gate_person_gate_and_dismissal() {
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "AlwaysOnHttp",
        false,
    );
    let base = format!("/api/crew/projects/{}/always-on", project.id);

    // Untrusted project refused even with person key.
    assert_eq!(served.call("GET", &base, true).await.0, 403);

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Local GET works once trusted.
    let (status, empty) = served.call("GET", &base, false).await;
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
    assert_eq!(served.call("POST", &dismiss_path, false).await.0, 403);

    // Person dismissal succeeds.
    let (status, dismissed) = served.call("POST", &dismiss_path, true).await;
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
    let (status, snapshot) = served.call("GET", &base, false).await;
    assert_eq!(status, 200, "{snapshot}");
    assert_eq!(
        snapshot["runnerLeases"][0]["ownerHost"],
        json!("laptop-mac")
    );
    assert!(snapshot["runnerLeases"][0].get("leaseToken").is_none());
}
