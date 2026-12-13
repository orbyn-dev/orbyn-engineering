//! HTTP transport tests for Living Engineering Memory (`/api/crew/projects/{id}/decisions`).

use std::sync::Arc;

use orbyn_core::crew::fixtures;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use super::fixture::{Server, TempDir};
use super::router;
use crate::http::AppState;
use crate::http::access::Access;

struct Served {
    port: u16,
    core: Arc<Core>,
    dir: std::path::PathBuf,
    _served: Server,
}

async fn serve() -> Served {
    let folder = TempDir::new("orbynd-crew-decisions");
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir.clone(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    let app = router(AppState {
        core: core.clone(),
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
        body: Option<Value>,
        person: bool,
    ) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut req = reqwest::Client::new()
            .request(method.parse().unwrap(), url)
            .bearer_auth("token");
        if person {
            req = req.header("x-orbyn-person", "person-key");
        }
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn decisions_http_lifecycle_trust_gate_person_gate_and_futures_promotion() {
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "Decisions",
        false,
    );
    let base = format!("/api/crew/projects/{}/decisions", project.id);

    // Untrusted project refused
    assert_eq!(served.call("GET", &base, None, true).await.0, 403);

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Local GET works once trusted
    let (status, empty) = served.call("GET", &base, None, false).await;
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
            .call("POST", &base, Some(create_body.clone()), false)
            .await
            .0,
        403
    );

    // Person record + idempotent repeat
    let (status, created) = served
        .call("POST", &base, Some(create_body.clone()), true)
        .await;
    assert_eq!(status, 200, "{created}");
    let decision_id = created["id"].as_str().unwrap().to_owned();
    let (status, repeated) = served.call("POST", &base, Some(create_body), true).await;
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
            .call("POST", &supersede_path, Some(supersede_body.clone()), false)
            .await
            .0,
        403
    );
    let (status, superseded) = served
        .call("POST", &supersede_path, Some(supersede_body), true)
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
            .call("POST", &evidence_path, Some(evidence_body.clone()), false)
            .await
            .0,
        403
    );
    let (status, evidenced) = served
        .call("POST", &evidence_path, Some(evidence_body), true)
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
        served.call("DELETE", &delete_path, None, false).await.0,
        403
    );
    assert_eq!(served.call("DELETE", &delete_path, None, true).await.0, 200);
    let (status, after_delete) = served.call("GET", &base, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(after_delete["decisions"], json!([]));

    // Futures decide with save_kind = "project_rule" promotes to CrewDecision
    let futures_base = format!("/api/crew/projects/{}/futures", project.id);
    let (status, preview) = served
        .call(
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
            .call(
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
        .call(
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
    let (status, listed) = served.call("GET", &base, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(listed["decisions"].as_array().unwrap().len(), 1);
    assert_eq!(listed["decisions"][0]["settingKey"], "notifications");
}
