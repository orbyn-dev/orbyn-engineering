//! Independent oracle HTTP route tests (#2745): preview flag gate, local_only, person key enforcement,
//! read/write separation, and settings/report round-trip.

use std::path::PathBuf;
use std::sync::Arc;

use orbyn_core::crew::changes::changes_crew_state;
use orbyn_core::crew::fixtures;
use orbyn_core::crew::oracle::{GateHook, Language, NOT_INSTALLED_MESSAGE, ScriptedGate};
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::crew_tasks_tests::seed_task;
use super::router;
use crate::http::AppState;
use crate::http::access::Access;

const SETTINGS: &str = "/api/crew/oracle/settings";
const RUN_TASK: &str = "/api/crew/oracle/tasks/t-1/run";
const READS: [&str; 3] = [
    "/api/crew/oracle?project=p",
    "/api/crew/oracle/report?project=p",
    "/api/crew/oracle/tasks/t-1",
];

struct Served {
    port: u16,
    core: Arc<Core>,
    dir: PathBuf,
}

async fn serve(name: &str, preview: bool, remote: bool) -> Served {
    serve_with(
        name,
        preview,
        remote,
        Access::new("token", vec![], None).with_dev_person_override(true),
    )
    .await
}

async fn serve_with(name: &str, preview: bool, remote: bool, access: Access) -> Served {
    let dir = std::env::temp_dir().join(format!("orbynd-oracle-{name}-{}", std::process::id()));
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

impl Drop for Served {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Served {
    async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        token: bool,
    ) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut request = reqwest::Client::new().request(method.parse().unwrap(), url);
        if token {
            request = request.bearer_auth("token");
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn post(&self, path: &str, body: Value, token: bool, key: Option<&str>) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut request = reqwest::Client::new().post(url);
        if token {
            request = request.bearer_auth("token");
        }
        if let Some(key) = key {
            request = request.header("x-orbyn-person", key);
        }
        let response = request.json(&body).send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn oracle_routes_enforce_preview_flag_local_only_and_token() {
    let off = serve("off", false, false).await;
    for path in [SETTINGS, RUN_TASK] {
        let (status, body) = off.call("POST", path, Some(json!({})), true).await;
        assert_eq!(
            (status, &body["code"]),
            (404, &json!("not_found")),
            "{path}"
        );
    }
    for path in READS {
        let (status, _) = off.call("GET", path, None, true).await;
        assert_eq!(status, 404, "{path}");
    }

    let remote = serve("remote", true, true).await;
    for path in [SETTINGS, RUN_TASK] {
        let (status, body) = remote.call("POST", path, Some(json!({})), true).await;
        assert_eq!(
            (status, &body["code"]),
            (403, &json!("local_only")),
            "{path}"
        );
    }

    let on = serve("token", true, false).await;
    for path in [SETTINGS, RUN_TASK] {
        let (status, _) = on.call("POST", path, Some(json!({})), false).await;
        assert_eq!(status, 401, "{path}");
    }
}

#[tokio::test]
async fn oracle_settings_and_report_roundtrip_and_neutral_missing_tool() {
    let app = serve("flow", true, false).await;
    let project_dir = app.dir.join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::write(
        project_dir.join("Cargo.toml"),
        "[package]\nname = \"demo\"\n",
    )
    .unwrap();
    let project = fixtures::add_project(&app.core, project_dir.to_str().unwrap());

    app.core.crew_oracle_use(Some(Arc::new(GateHook {
        language: Language::Rust,
        gate: ScriptedGate::surviving(2),
        installed_version: None,
    })));

    let (status, state) = app
        .call(
            "GET",
            &format!("/api/crew/oracle?project={project}"),
            None,
            true,
        )
        .await;
    assert_eq!(
        (status, &state["enabled"], &state["status_label"]),
        (200, &json!(false), &json!("Off"))
    );

    let (status, saved) = app
        .call(
            "POST",
            SETTINGS,
            Some(json!({
                "project": project,
                "enabled": true,
                "runner_kind": "mutation_runner",
                "engine_id": null,
                "tool_command": null,
                "gate_enabled": true,
                "rounds": 2
            })),
            true,
        )
        .await;
    assert_eq!(
        (
            status,
            &saved["enabled"],
            &saved["gate_enabled"],
            &saved["status_label"]
        ),
        (
            200,
            &json!(true),
            &json!(true),
            &json!(NOT_INSTALLED_MESSAGE)
        )
    );

    let (status, report) = app
        .call(
            "GET",
            &format!("/api/crew/oracle/report?project={project}&days=60"),
            None,
            true,
        )
        .await;
    assert_eq!(
        (status, &report["enabled"], &report["total_runs"]),
        (200, &json!(true), &json!(0))
    );
}

#[tokio::test]
async fn oracle_writes_require_person_key_and_store_nothing_without_it() {
    for path in [SETTINGS, RUN_TASK] {
        assert!(changes_crew_state(path), "{path}");
    }
    for path in [
        "/api/crew/oracle",
        "/api/crew/oracle/report",
        "/api/crew/oracle/tasks/t-1",
    ] {
        assert!(!changes_crew_state(path), "{path}");
    }

    let app = serve_with(
        "oracle-key",
        true,
        false,
        Access::new("token", vec![], None).with_person_key(Some("the-key")),
    )
    .await;
    let project = fixtures::add_project(&app.core, app.dir.join("project").to_str().unwrap());
    let (task, _) = seed_task(&app.core, "oracle");
    let run_path = format!("/api/crew/oracle/tasks/{task}/run");
    let body = json!({
        "project": project,
        "enabled": true,
        "runner_kind": "second_engine",
        "engine_id": "codex",
        "tool_command": null,
        "gate_enabled": true,
        "rounds": 2
    });

    for (path, payload) in [(SETTINGS, body.clone()), (run_path.as_str(), json!({}))] {
        let (status, _) = app
            .post(path, payload.clone(), false, Some("the-key"))
            .await;
        assert_eq!(status, 401, "{path}");
        for key in [None, Some("wrong")] {
            let (status, reply) = app.post(path, payload.clone(), true, key).await;
            assert_eq!(
                (status, &reply["code"]),
                (403, &json!("person_required")),
                "{path}"
            );
        }
    }

    let (_, before) = app
        .call(
            "GET",
            &format!("/api/crew/oracle?project={project}"),
            None,
            true,
        )
        .await;
    assert_eq!(
        (&before["enabled"], &before["settings_saved"]),
        (&json!(false), &json!(false))
    );

    let (status, saved) = app.post(SETTINGS, body, true, Some("the-key")).await;
    assert_eq!(
        (status, &saved["enabled"], &saved["settings_saved"]),
        (200, &json!(true), &json!(true))
    );
}

#[tokio::test]
async fn oracle_run_route_succeeds_with_valid_person_key_and_refuses_untrusted_project() {
    use orbyn_contracts as wire;
    use orbyn_core::store::{NewProject, NewThread};

    let app = serve_with(
        "oracle-run",
        true,
        false,
        Access::new("token", vec![], None).with_person_key(Some("the-key")),
    )
    .await;
    let repo = app.dir.join("repo");
    fixtures::git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    fixtures::git(&repo, &["add", "."]);
    fixtures::git(&repo, &["commit", "-q", "-m", "base"]);
    let head = fixtures::git(&repo, &["rev-parse", "HEAD"]);

    let project = app
        .core
        .store
        .add_project(NewProject {
            path: &repo.to_string_lossy(),
            name: "oracle-run",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = app
        .core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Lead".into(),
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
    let task_id = orbyn_core::crew::rerun::fixtures::task_for_lead(
        &app.core,
        &thread.id,
        &repo,
        &["echo ok"],
        "passed",
    )
    .await;
    let task = app.core.store.crew_task(&task_id).unwrap().unwrap();
    let mut passed = wire::CrewResult {
        v: 0,
        id: wire::CrewHash::new(format!("sha256:{}", "0".repeat(64))).unwrap(),
        crew_id: wire::CrewId::new(task.crew_id).unwrap(),
        author: wire::CrewAuthor {
            role: wire::CrewRole::Core,
            engine: wire::CrewToken::new("orbyn").unwrap(),
            member: None,
        },
        created_at: wire::CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
        run_id: wire::CrewId::new(task.run_id).unwrap(),
        brief: wire::CrewHash::new(task_id.clone()).unwrap(),
        state: wire::ResultState::Passed,
        r#final: true,
        stop_reason: None,
        summary: "passed".into(),
        branch: None,
        commit: Some(wire::CrewCommit::new(head).unwrap()),
        checks: Vec::new(),
        not_verified: Vec::new(),
        attempts: 1,
        usage: wire::ResultUsage {
            turns: Some(1),
            minutes: Some(1),
            tokens_in: None,
            tokens_out: None,
            cost_micros: None,
        },
        route: None,
        report: None,
    };
    passed.id = wire::CrewObject::Result(passed.clone())
        .computed_id()
        .unwrap();
    app.core
        .store
        .add_crew_object(&task_id, &wire::CrewObject::Result(passed))
        .unwrap();

    app.core.crew_oracle_use(Some(Arc::new(GateHook {
        language: Language::Rust,
        gate: ScriptedGate::killing(2, vec![vec!["chk-1"], vec!["chk-1"]]),
        installed_version: Some("25.0.0".into()),
    })));
    let (status, _) = app
        .post(
            SETTINGS,
            json!({
                "project": project.id,
                "enabled": true,
                "runner_kind": "mutation_runner",
                "engine_id": null,
                "tool_command": null,
                "gate_enabled": true,
                "rounds": 2
            }),
            true,
            Some("the-key"),
        )
        .await;
    assert_eq!(status, 200);

    let run_path = format!("/api/crew/oracle/tasks/{task_id}/run");

    // 1. Untrusted project refuses execution even with a valid person key.
    let (status, err_body) = app.post(&run_path, json!({}), true, Some("the-key")).await;
    assert_eq!(
        (status, &err_body["code"]),
        (403, &json!("folder_untrusted")),
        "{err_body}"
    );

    // 2. Trusting the project allows POST /run with a valid person key to succeed.
    app.core.store.trust_project(&project.id, "user").unwrap();
    let (status, run) = app.post(&run_path, json!({}), true, Some("the-key")).await;
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["task_id"], json!(task_id));
    assert_eq!(run["status"], json!("passed"));
    assert_eq!(run["killed"], json!(2));
}
