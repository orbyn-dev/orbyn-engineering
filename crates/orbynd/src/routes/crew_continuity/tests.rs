//! HTTP transport tests for Crew Continuity (`/api/crew/projects/{id}/continuity`).

use std::sync::Arc;

use orbyn_contracts::{
    CheckpointStatus, ProviderHoldReason, ReplaySafetyClass, SaveCheckpointRequest,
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
    let folder = TempDir::new("orbynd-crew-continuity");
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
async fn continuity_http_lifecycle_trust_gate_person_gate_and_reversible_state() {
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "Continuity",
        false,
    );
    let base = format!("/api/crew/projects/{}/continuity", project.id);

    // Untrusted project refused even with person key.
    assert_eq!(served.call("GET", &base, None, true).await.0, 403);

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    // Local GET works once trusted.
    let (status, empty) = served.call("GET", &base, None, false).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["checkpoints"], json!([]));
    assert_eq!(empty["activeHolds"], json!([]));
    assert_eq!(empty["policies"], json!([]));

    // Non-person policy write is refused (403 person_required).
    let policy_body = json!({
        "botId": "bot-builder",
        "mode": "authorized_fallback",
        "orderedTargets": [
            { "provider": "codex", "model": "gpt-5.4", "effort": "medium" }
        ],
        "requireCapabilityParity": true
    });
    assert_eq!(
        served
            .call(
                "POST",
                &format!("{base}/policy"),
                Some(policy_body.clone()),
                false
            )
            .await
            .0,
        403
    );

    // Person policy write succeeds and persists.
    let (status, saved_policy) = served
        .call("POST", &format!("{base}/policy"), Some(policy_body), true)
        .await;
    assert_eq!(status, 200, "{saved_policy}");
    assert_eq!(saved_policy["mode"], "authorized_fallback");
    assert_eq!(saved_policy["botId"], "bot-builder");

    // Seed a paused checkpoint and an active provider hold via Core.
    let cp = served
        .core
        .crew_save_worker_checkpoint(
            &project.id,
            SaveCheckpointRequest {
                run_id: "run-1".into(),
                bot_id: "bot-builder".into(),
                thread_id: None,
                objective: "Finish continuity routes".into(),
                completed_steps: vec!["Store implemented".into()],
                changed_files: vec!["crates/orbynd/src/routes/crew_continuity.rs".into()],
                assumptions: vec![],
                remaining_tasks: vec!["Run tests".into()],
                verified_evidence: vec![],
                checkpoint_ref: None,
                replay_safety: ReplaySafetyClass::AfterAccept,
                interruption_reason: Some("rate_limit".into()),
                status: Some(CheckpointStatus::PausedForOwner),
            },
        )
        .unwrap();
    let hold = served
        .core
        .crew_record_provider_hold(
            &project.id,
            "claude",
            "claude-sonnet-4-6",
            ProviderHoldReason::QuotaExhausted,
            "2099-01-01T00:00:00Z",
        )
        .unwrap();

    // GET reflects checkpoint, active hold, and policy.
    let (status, state) = served.call("GET", &base, None, false).await;
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["checkpoints"].as_array().unwrap().len(), 1);
    assert_eq!(state["activeHolds"].as_array().unwrap().len(), 1);
    assert_eq!(state["policies"].as_array().unwrap().len(), 1);

    // Resume checkpoint requires person key.
    let resume_path = format!("{base}/checkpoints/{}/resume", cp.id);
    assert_eq!(served.call("POST", &resume_path, None, false).await.0, 403);
    let (status, resumed) = served.call("POST", &resume_path, None, true).await;
    assert_eq!(status, 200, "{resumed}");
    assert_eq!(resumed["status"], "resumed");

    // Abandon checkpoint requires person key.
    let abandon_path = format!("{base}/checkpoints/{}/abandon", cp.id);
    assert_eq!(served.call("POST", &abandon_path, None, false).await.0, 403);
    let (status, abandoned) = served.call("POST", &abandon_path, None, true).await;
    assert_eq!(status, 200, "{abandoned}");
    assert_eq!(abandoned["status"], "abandoned");

    // Clear hold requires person key.
    let hold_path = format!("{base}/holds/{}", hold.id);
    assert_eq!(served.call("DELETE", &hold_path, None, false).await.0, 403);
    let (status, cleared) = served.call("DELETE", &hold_path, None, true).await;
    assert_eq!(status, 200, "{cleared}");
    assert!(cleared["clearedAt"].is_string());

    // Cleared hold no longer appears in activeHolds.
    let (status, after) = served.call("GET", &base, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(after["activeHolds"], json!([]));
}
