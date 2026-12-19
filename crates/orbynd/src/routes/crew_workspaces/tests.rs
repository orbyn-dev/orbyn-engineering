//! HTTP transport tests for Independent Crew Workspaces (`/api/crew/projects/{id}/workspaces`).

use std::sync::Arc;

use orbyn_contracts::{ProvisionRoleWorkspaceRequest, WorkspaceRole};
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
    let folder = TempDir::new("orbynd-crew-workspaces");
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
async fn workspaces_http_grants_takeover_and_teardown_lifecycle() {
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "WorkspacesHttp",
        false,
    );
    let base = format!("/api/crew/projects/{}/workspaces", project.id);

    // Untrusted project refused.
    assert_eq!(served.call("GET", &base, None, true).await.0, 403);

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Local GET works once trusted.
    let (status, empty) = served.call("GET", &base, None, false).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["workspaces"], json!([]));
    assert_eq!(empty["grants"], json!([]));

    // Non-person grant creation refused.
    let grant_body = json!({
        "role": "delivery",
        "appId": "vercel-preview",
        "scope": "deploy_preview",
        "ttlSecs": 300
    });
    assert_eq!(
        served
            .call(
                "POST",
                &format!("{base}/grants"),
                Some(grant_body.clone()),
                false
            )
            .await
            .0,
        403
    );

    // Person grant creation succeeds.
    let (status, grant) = served
        .call("POST", &format!("{base}/grants"), Some(grant_body), true)
        .await;
    assert_eq!(status, 200, "{grant}");
    let grant_id = grant["id"].as_str().unwrap();

    // Person grant revocation succeeds.
    let (status, revoked) = served
        .call("DELETE", &format!("{base}/grants/{grant_id}"), None, true)
        .await;
    assert_eq!(status, 200, "{revoked}");
    assert!(revoked["revokedAt"].is_string());

    // Provision a QA workspace, take browser control, verify lease_id is NOT in GET state,
    // then release and tear down.
    let ws = served
        .core
        .provision_role_workspace(
            &project.id,
            ProvisionRoleWorkspaceRequest {
                run_id: "run-http-qa".into(),
                role: WorkspaceRole::Qa,
                worktree_path: None,
            },
        )
        .unwrap();

    let takeover_path = format!("{base}/{}/takeover", ws.id);
    let (status, taken) = served
        .call(
            "POST",
            &takeover_path,
            Some(json!({ "viewerId": "person-desktop" })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{taken}");
    let lease_id = taken["leaseId"].as_str().unwrap().to_owned();
    assert_eq!(taken["status"]["active"], json!(true));
    assert_eq!(taken["status"]["epoch"], json!(1));

    // Heartbeat requires the person key and the matching leaseId.
    let heartbeat_path = format!("{base}/{}/takeover/heartbeat", ws.id);
    assert_eq!(
        served
            .call(
                "POST",
                &heartbeat_path,
                Some(json!({ "leaseId": lease_id })),
                false
            )
            .await
            .0,
        403
    );
    let (status, heartbeat) = served
        .call(
            "POST",
            &heartbeat_path,
            Some(json!({ "leaseId": lease_id })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{heartbeat}");
    assert_eq!(heartbeat["active"], json!(true));
    assert!(heartbeat["lastHeartbeatMs"].is_number());
    assert_eq!(
        served
            .call(
                "POST",
                &heartbeat_path,
                Some(json!({ "leaseId": "wrong-lease" })),
                true
            )
            .await
            .0,
        403
    );

    // Public GET state never leaks leaseId.
    let (status, snapshot) = served.call("GET", &base, None, false).await;
    assert_eq!(status, 200, "{snapshot}");
    assert!(snapshot["takeovers"][0].get("leaseId").is_none());

    // Release control with leaseId.
    let (status, released) = served
        .call(
            "DELETE",
            &takeover_path,
            Some(json!({ "leaseId": lease_id })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{released}");
    assert_eq!(released["active"], json!(false));
    assert_eq!(released["epoch"], json!(2));

    // Teardown workspace via DELETE.
    let (status, torn) = served
        .call("DELETE", &format!("{base}/{}", ws.id), None, true)
        .await;
    assert_eq!(status, 200, "{torn}");
    assert_eq!(torn["status"], json!("torn_down"));
}
