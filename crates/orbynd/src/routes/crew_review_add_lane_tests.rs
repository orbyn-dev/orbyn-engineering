//! HTTP boundary tests for `POST /api/crew/flow/tasks/{id}/lanes` and `POST /api/crew/flow/tasks/{id}/lanes/cancel`.

use std::sync::Arc;

use orbyn_contracts as wire;
use orbyn_core::crew::Stamper;
use orbyn_core::store::NewProject;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::router;
use crate::http::AppState;
use crate::http::access::Access;

struct Served {
    port: u16,
    core: Arc<Core>,
    dir: std::path::PathBuf,
}

async fn serve(name: &str, preview: bool, remote: bool, access: Access) -> Served {
    let dir = std::env::temp_dir().join(format!(
        "orbynd-crew-add-lane-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut config = CoreConfig::new(dir.clone(), "http://127.0.0.1:1".into());
    config.crew_preview = preview;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    let app = router(AppState {
        core: core.clone(),
        access: Arc::new(access),
        remote,
        ui_dir: None,
        images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    Served { port, core, dir }
}

impl Served {
    async fn post(&self, path: &str, body: Value, person_key: Option<&str>) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut req = reqwest::Client::new()
            .post(url)
            .bearer_auth("token")
            .json(&body);
        if let Some(key) = person_key {
            req = req.header("x-orbyn-person", key);
        }
        let response = req.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let response = reqwest::Client::new()
            .get(url)
            .bearer_auth("token")
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    fn seed_work_task(&self) -> String {
        let repo = self.dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let project = self
            .core
            .store
            .add_project(NewProject {
                path: repo.to_str().unwrap(),
                name: "repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let thread = self
            .core
            .store
            .create_thread(orbyn_core::store::NewThread {
                project_id: project.id,
                title: "lead".into(),
                engine: "claude".into(),
                model: None,
                cwd: repo.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let stamper = Stamper {
            crew_id: wire::CrewId::new(thread.id.clone()).unwrap(),
            engine: wire::CrewToken::new("claude").unwrap(),
            member: wire::CrewMember::new("lead-01").unwrap(),
            now: wire::CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
        };
        let brief = stamper
            .brief(&json!({
                "kind": "implement",
                "outcome": "Seeded work task.",
                "inputs": [],
                "files": [{ "path": "src/**", "mode": "write" }],
                "allowed_effects": ["read_repo", "write_leased", "run_checks"],
                "stop_when": ["Done."],
                "budget": { "turns": 20, "minutes": 30 }
            }))
            .unwrap();
        let key = stamper
            .answer_key(
                &json!({
                    "checks": [{ "id": "chk-run", "kind": "command", "params": { "run": "echo ok" }, "proves": "It runs." }],
                    "protected_paths": []
                }),
                &brief.id,
            )
            .unwrap();
        let task = self
            .core
            .store
            .create_crew_task(&brief, &key, "run-seed")
            .unwrap();
        self.core
            .store
            .add_crew_run(&task.id, &thread.id, "worker-01")
            .unwrap();
        task.id
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test]
async fn flow_lanes_writes_enforce_preview_remote_person_key_and_return_201_400_409() {
    // 1. Preview off -> 404.
    let off = serve(
        "off",
        false,
        false,
        Access::new("token", vec![], None).with_person_key(Some("person-secret")),
    )
    .await;
    for path in [
        "/api/crew/flow/tasks/task-1/lanes",
        "/api/crew/flow/tasks/task-1/lanes/cancel",
    ] {
        let (status, _) = off
            .post(
                path,
                json!({ "role": "accessibility" }),
                Some("person-secret"),
            )
            .await;
        assert_eq!(status, 404, "{path}");
    }

    // 2. Remote viewer -> 403 local_only.
    let remote = serve(
        "remote",
        true,
        true,
        Access::new("token", vec![], None).with_person_key(Some("person-secret")),
    )
    .await;
    for path in [
        "/api/crew/flow/tasks/task-1/lanes",
        "/api/crew/flow/tasks/task-1/lanes/cancel",
    ] {
        let (status, body) = remote
            .post(
                path,
                json!({ "role": "accessibility" }),
                Some("person-secret"),
            )
            .await;
        assert_eq!(status, 403, "{path}: {body}");
        assert_eq!(body["code"], "local_only", "{path}: {body}");
    }

    // 3. Local with person key enforcement: Axum merges GET + POST /api/crew/flow/tasks/{id}/lanes cleanly.
    let local = serve(
        "local",
        true,
        false,
        Access::new("token", vec![], None).with_person_key(Some("person-secret")),
    )
    .await;
    let task = local.seed_work_task();
    let lanes_path = format!("/api/crew/flow/tasks/{task}/lanes");
    let cancel_path = format!("/api/crew/flow/tasks/{task}/lanes/cancel");

    // Existing GET handler on the same path works without routing conflict.
    let (status, _) = local.get(&lanes_path).await;
    assert_eq!(status, 400, "GET without ?lane= answers 400");
    let (status, _) = local.get(&format!("{lanes_path}?lane=correctness")).await;
    assert_eq!(status, 404, "GET for unrun lane answers 404");

    // Missing x-orbyn-person -> 403.
    for path in [&lanes_path, &cancel_path] {
        let (status, body) = local
            .post(path, json!({ "role": "accessibility" }), None)
            .await;
        assert_eq!(status, 403, "{path}: {body}");
    }

    // 400 Bad Request on unknown field / mismatched role & lane.
    for bad in [
        json!({ "role": "accessibility", "unknown": true }),
        json!({ "role": "accessibility", "lane": "docs" }),
        json!({ "role": "security", "tier": "standard" }),
    ] {
        let (status, body) = local
            .post(&lanes_path, bad.clone(), Some("person-secret"))
            .await;
        assert_eq!(status, 400, "{bad}: {body}");
    }

    // 409 Conflict when `when: "now"` on unpassed task (`task_not_passed`).
    let (status, body) = local
        .post(
            &lanes_path,
            json!({ "role": "accessibility", "when": "now" }),
            Some("person-secret"),
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "task_not_passed", "{body}");

    // 201 Created when queued with `when: "next_round"`.
    let (status, added) = local
        .post(
            &lanes_path,
            json!({
                "role": "accessibility",
                "instructions": "Check ARIA labels",
                "when": "next_round"
            }),
            Some("person-secret"),
        )
        .await;
    assert_eq!(status, 201, "{added}");
    assert_eq!(added["state"], "queued");
    assert_eq!(added["when"], "next_round");
    assert_eq!(added["added_by"], "person");

    // 409 Conflict on duplicate queued lane (`lane_already_queued`).
    let (status, body) = local
        .post(
            &lanes_path,
            json!({ "role": "accessibility", "when": "next_round" }),
            Some("person-secret"),
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "lane_already_queued", "{body}");

    let (status, detail) = local.get(&format!("/api/crew/flow/tasks/{task}")).await;
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["queued_lanes"].as_array().unwrap().len(), 1);
    assert_eq!(detail["queued_lanes"][0]["lane"], "accessibility");

    // 200 OK on cancel.
    let (status, cancelled) = local
        .post(
            &cancel_path,
            json!({ "role": "accessibility" }),
            Some("person-secret"),
        )
        .await;
    assert_eq!(status, 200, "{cancelled}");
    assert_eq!(cancelled["state"], "cancelled");
    assert_eq!(cancelled["cancelled"], true);

    let (status, detail) = local.get(&format!("/api/crew/flow/tasks/{task}")).await;
    assert_eq!(status, 200, "{detail}");
    assert!(
        detail.get("queued_lanes").is_none()
            || detail["queued_lanes"].as_array().unwrap().is_empty()
    );

    // Cancelling a non-added lane returns 404.
    let (status, _) = local
        .post(
            &cancel_path,
            json!({ "role": "correctness" }),
            Some("person-secret"),
        )
        .await;
    assert_eq!(status, 404);
}
