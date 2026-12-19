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
    serve_with(None).await
}

async fn serve_with(kernel_reads: Option<Vec<String>>) -> Served {
    let folder = TempDir::new("orbynd-crew-maintenance");
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir.clone(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    if let Some(reads) = kernel_reads {
        config.kernel_reads = reads;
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
async fn maintenance_http_kernel_read_matches_legacy_and_refuses_untrusted() {
    let kernel = serve_with(Some(vec!["crew.maintenance.read.v1".into()])).await;
    let legacy = serve_with(Some(vec![])).await;
    let payload = json!({
        "featureKey": "checkout",
        "title": "Checkout Flow",
        "boundPaths": ["src/checkout"],
        "boundCheckIds": ["checkout-test"]
    });
    let mut bodies = Vec::new();
    for (served, name) in [(&kernel, "MaintKernelHttp"), (&legacy, "MaintLegacyHttp")] {
        let project = fixtures::project(&served.core, &served.dir.to_string_lossy(), name, false);
        let base = format!("/api/crew/projects/{}/maintenance", project.id);
        assert_eq!(served.call("GET", &base, true, None).await.0, 403);
        served
            .core
            .store
            .trust_project(&project.id, "test")
            .unwrap();
        let (st, _) = served
            .call(
                "POST",
                &format!("{base}/features"),
                true,
                Some(payload.clone()),
            )
            .await;
        assert_eq!(st, 201);
        let (status, mut body) = served.call("GET", &base, false, None).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["projectId"], json!(project.id));
        body["projectId"] = json!("<pid>");
        for key in ["id", "projectId", "createdAt", "updatedAt"] {
            body["features"][0][key] = json!("<norm>");
        }
        bodies.push(body);
    }
    assert_eq!(bodies[0], bodies[1]);
}
