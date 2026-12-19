//! HTTP transport tests for Parallel Reality Testing (`/api/crew/projects/{id}/reality`).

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
    let folder = TempDir::new("orbynd-crew-reality");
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
async fn reality_http_lifecycle_trust_person_gates_and_cancel() {
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "RealityHttp",
        false,
    );
    let base = format!("/api/crew/projects/{}/reality", project.id);

    // Untrusted project refused even with person key.
    assert_eq!(served.call("GET", &base, true, None).await.0, 403);

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Local GET works once trusted.
    let (status, empty) = served.call("GET", &base, false, None).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["runs"], json!([]));

    let start_body = json!({
        "title": "Compare index structures",
        "requirement": "Speed up search queries under 50ms",
        "baseRevision": "rev-100",
        "fixtureDigest": "sha256:fix-100",
        "criteria": {
            "requireOfflineCompatible": true,
            "requireAccessibilityPassed": false
        },
        "timeBudgetSecs": 600,
        "spendBudgetCents": 250,
        "candidates": [
            { "label": "BTree", "worktreeBranch": "reality/btree" },
            { "label": "Hash", "worktreeBranch": "reality/hash" }
        ]
    });

    // POST without person key is refused (403).
    assert_eq!(
        served
            .call("POST", &base, false, Some(start_body.clone()))
            .await
            .0,
        403
    );

    // POST with person key creates the run.
    let (status, run) = served.call("POST", &base, true, Some(start_body)).await;
    assert_eq!(status, 200, "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let cands = run["candidates"].as_array().unwrap();
    let cand_a = cands.iter().find(|c| c["label"] == "BTree").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let cand_b = cands.iter().find(|c| c["label"] == "Hash").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Candidate inspection is a Local read; the caller-supplied evaluate route is gone.
    let inspect_path = format!("{base}/{run_id}");
    let (status, inspected) = served.call("GET", &inspect_path, false, None).await;
    assert_eq!(status, 200, "{inspected}");
    assert_eq!(inspected["id"], json!(run_id));
    assert_eq!(inspected["candidates"].as_array().unwrap().len(), 2);
    let eval_path = format!("{base}/{run_id}/evaluate");
    let (status, _) = served.call("POST", &eval_path, true, Some(json!({}))).await;
    assert_eq!(status, 404);

    // Binding and importing name a bound comparison; a Person key is required and caller
    // scores are never accepted. An unknown comparison is refused without mutation.
    let bind_path = format!("{base}/{run_id}/bind");
    let bind_body = json!({
        "comparisonId": "missing-comparison",
        "candidateMap": [
            { "comparisonCandidateId": "a", "realityCandidateId": cand_a },
            { "comparisonCandidateId": "b", "realityCandidateId": cand_b }
        ]
    });
    assert_eq!(
        served
            .call("POST", &bind_path, false, Some(bind_body.clone()))
            .await
            .0,
        403
    );
    let (status, _) = served.call("POST", &bind_path, true, Some(bind_body)).await;
    assert_eq!(status, 404);
    let import_path = format!("{base}/{run_id}/import");
    let import_body = json!({ "comparisonId": "missing-comparison" });
    assert_eq!(
        served
            .call("POST", &import_path, false, Some(import_body.clone()))
            .await
            .0,
        403
    );
    let (status, _) = served
        .call("POST", &import_path, true, Some(import_body))
        .await;
    assert_eq!(status, 404);
    let unchanged = served.core.list_reality_runs(&project.id).unwrap();
    assert!(unchanged[0].winning_candidate_id.is_none());

    // Cancel requires person key and transitions cleanly.
    let cancel_path = format!("{base}/{run_id}/cancel");
    assert_eq!(served.call("POST", &cancel_path, false, None).await.0, 403);
    let (status, cancelled) = served.call("POST", &cancel_path, true, None).await;
    assert_eq!(status, 200, "{cancelled}");
    assert_eq!(cancelled["status"], json!("cancelled"));
    assert!(cancelled["winningCandidateId"].is_null());
}
