//! The Flow routes over HTTP: the reads that answer empty views, refuse bad input, hide with the flag off, are open to a
//! remote viewer (they only read) and never hold the answer key. The Run page's link read names the task that made one pull
//! request, and nothing for a number no task of that project published. One task's sample read (KC5 slice 4) sits beside
//! them under `/api/crew/tasks`: it answers the record the store wrote and never the key either. The table, credential
//! and flag-off walks of `crew_tests.rs` cover these routes too, since they sit under `/api/crew`.

use std::sync::Arc;

use orbyn_contracts as wire;
use orbyn_contracts::{CrewObject, object_id};
use orbyn_core::crew::Stamper;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::router;
use crate::http::AppState;
use crate::http::access::Access;

pub(super) struct Served {
    pub(super) port: u16,
    pub(super) core: Arc<Core>,
    dir: std::path::PathBuf,
}

pub(super) async fn serve(name: &str, preview: bool, remote: bool) -> Served {
    serve_with(
        name,
        preview,
        remote,
        Access::new("token", vec![], None).with_dev_person_override(true),
    )
    .await
}

/// As [`serve`], with the caller's access: a test of a `Person` route gives it a person key and no development override.
pub(super) async fn serve_with(name: &str, preview: bool, remote: bool, access: Access) -> Served {
    let dir = std::env::temp_dir().join(format!("orbynd-flow-{name}-{}", std::process::id()));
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
    pub(super) async fn get(&self, path: &str) -> (u16, Value) {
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

    pub(super) async fn post(&self, path: &str) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let response = reqwest::Client::new()
            .post(url)
            .bearer_auth("token")
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub(super) async fn post_person(&self, path: &str, person_key: Option<&str>) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut request = reqwest::Client::new().post(url).bearer_auth("token");
        if let Some(key) = person_key {
            request = request.header("x-orbyn-person", key);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A task with a stored brief and key, and the text of the key's check.
pub(super) fn seed_task(core: &Core, label: &str) -> (String, String) {
    let stamper = Stamper {
        crew_id: wire::CrewId::new("crew-1").unwrap(),
        engine: wire::CrewToken::new("claude").unwrap(),
        member: wire::CrewMember::new("lead-01").unwrap(),
        now: wire::CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
    };
    let brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": format!("Task {label}."),
            "inputs": [],
            "files": [{ "path": "src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .unwrap();
    let key_command = format!("echo key-check-{label}-{}", std::process::id());
    let key = stamper
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-run", "kind": "command", "params": { "run": key_command },
                    "proves": "It runs." }],
                "protected_paths": ["tests/**"]
            }),
            &brief.id,
        )
        .unwrap();
    let task = core
        .store
        .create_crew_task(&brief, &key, &format!("run-{label}"))
        .unwrap();
    (task.id, key_command)
}

#[tokio::test]
async fn the_reads_answer_empty_views_and_refuse_bad_input() {
    let app = serve("empty", true, false).await;
    let (status, crews) = app.get("/api/crew/flow/crews").await;
    assert_eq!((status, crews["total"].clone()), (200, json!(0)));
    let (status, list) = app.get("/api/crew/flow/tasks?crew=nobody").await;
    assert_eq!(status, 200);
    assert_eq!(list["counts"]["all"], 0);
    assert_eq!(list["tasks"], json!([]));
    for path in [
        "/api/crew/flow/crews?limit=0",
        "/api/crew/flow/crews?limit=201",
        "/api/crew/flow/crews?offset=abc",
        "/api/crew/flow/tasks",
        "/api/crew/flow/tasks?crew=..%2Fetc",
        "/api/crew/flow/tasks?crew=a%20b",
        "/api/crew/flow/tasks?crew=crew-1&filter=nothing",
        "/api/crew/flow/tasks?crew=crew-1&engine=..%2Fx",
        "/api/crew/flow/tasks?crew=crew-1&limit=1000",
        "/api/crew/flow/tasks/..%2F..%2Fetc",
        "/api/crew/flow/tasks/..%2F..%2Fetc/run",
    ] {
        let (status, body) = app.get(path).await;
        assert_eq!(status, 400, "{path}");
        assert_eq!(body["code"], "invalid_input", "{path}");
    }
    let (status, _) = app.get("/api/crew/flow/tasks/sha256:abc").await;
    assert_eq!(status, 404);
    let (status, _) = app.get("/api/crew/flow/tasks/sha256:abc/run").await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn a_lane_is_read_by_name_and_one_that_did_not_run_is_not_there() {
    let app = serve("lane", true, false).await;
    let (task, key_text) = seed_task(&app.core, "lane");
    let key_id = app.core.store.crew_answer_key(&task).unwrap().unwrap().id;
    // No review ran on this task, so its lanes are not there: the read refuses a missing name, a name that is not a
    // lane, a task that is not one and a task that does not exist.
    let base = format!("/api/crew/flow/tasks/{task}/lanes");
    for path in [
        base.clone(),
        format!("{base}?lane=a%20b"),
        format!("{base}?lane=Correctness"),
        "/api/crew/flow/tasks/..%2F..%2Fetc/lanes?lane=correctness".to_owned(),
    ] {
        let (status, body) = app.get(&path).await;
        assert_eq!(status, 400, "{path}");
        assert_eq!(body["code"], "invalid_input", "{path}");
    }
    for path in [
        format!("{base}?lane=correctness"),
        format!("{base}/correctness"),
        "/api/crew/flow/tasks/sha256:abc/lanes?lane=correctness".to_owned(),
        "/api/crew/flow/tasks/sha256:abc/lanes/correctness".to_owned(),
    ] {
        let (status, body) = app.get(&path).await;
        assert_eq!(status, 404, "{path}");
        let text = body.to_string();
        assert!(
            !text.contains(&key_text),
            "a response holds the key's check"
        );
        assert!(
            !text.contains(key_id.as_str()),
            "a response holds the key's id"
        );
    }
    for path in [
        format!("{base}/a%20b"),
        format!("{base}/Correctness"),
        "/api/crew/flow/tasks/..%2F..%2Fetc/lanes/correctness".to_owned(),
    ] {
        let (status, body) = app.get(&path).await;
        assert_eq!(status, 400, "{path}");
        assert_eq!(body["code"], "invalid_input", "{path}");
    }
}

#[tokio::test]
async fn a_lane_is_read_by_path_with_full_detail_for_local_and_remote_without_leaks() {
    let app = serve("lane-by-id", true, false).await;
    let (task, key_text) = seed_task(&app.core, "lane-subject");
    let (reviewer, _) = seed_task(&app.core, "lane-reviewer");
    let key_id = app.core.store.crew_answer_key(&task).unwrap().unwrap().id;
    let secret_thread = "secret-worker-thread-798";
    let secret_worktree = "/tmp/secret-worktree-798";
    let commit = "a".repeat(40);
    app.core
        .store
        .add_crew_run(&task, "lead-thread-798", "worker-01")
        .unwrap();
    app.core
        .store
        .set_crew_worker(&task, secret_thread, secret_worktree, None)
        .unwrap();
    app.core
        .store
        .add_crew_review(&orbyn_core::store::CrewReview {
            task_id: reviewer.clone(),
            subject_id: task.clone(),
            lane: "correctness".into(),
            role: "review".into(),
            round: 1,
            commit: commit.clone(),
            check_of: None,
        })
        .unwrap();

    let path = format!("/api/crew/flow/tasks/{task}/lanes/correctness");
    let (status, body) = app.get(&path).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["crew"], "crew-1");
    assert_eq!(body["task"], task.as_str());
    assert_eq!(body["lane"]["lane"], "correctness");
    assert_eq!(body["lane"]["task"], reviewer.as_str());
    assert_eq!(body["lane"]["commit"], commit.as_str());
    assert_eq!(body["given"]["purpose"], "Task lane-subject.");
    assert_eq!(body["given"]["read_only_checkout"], true);
    assert_eq!(body["given"]["author_transcript_shared"], false);
    assert_eq!(body["findings"], json!([]));
    assert_eq!(body["worker_thread_id"], secret_thread);

    let text = body.to_string();
    for secret in [key_text.as_str(), key_id.as_str(), secret_worktree] {
        assert!(!text.contains(secret), "H1 leak in lane response: {secret}");
    }
    let (task_status, task_body) = app.get(&format!("/api/crew/flow/tasks/{task}")).await;
    assert_eq!(task_status, 200);
    assert!(
        !task_body.to_string().contains(secret_thread),
        "H1 leak of worker_thread_id in task response: {secret_thread}"
    );

    // Remote viewer can read the lane too.
    let remote = serve("lane-by-id-remote", true, true).await;
    let (r_task, _) = seed_task(&remote.core, "lane-remote-subject");
    let (r_reviewer, _) = seed_task(&remote.core, "lane-remote-reviewer");
    remote
        .core
        .store
        .add_crew_review(&orbyn_core::store::CrewReview {
            task_id: r_reviewer,
            subject_id: r_task.clone(),
            lane: "correctness".into(),
            role: "review".into(),
            round: 1,
            commit,
            check_of: None,
        })
        .unwrap();
    let (status, remote_body) = remote
        .get(&format!("/api/crew/flow/tasks/{r_task}/lanes/correctness"))
        .await;
    assert_eq!(status, 200, "{remote_body}");
    assert_eq!(remote_body["given"]["read_only_checkout"], true);
    assert_eq!(remote_body["given"]["author_transcript_shared"], false);
}

#[tokio::test]
async fn a_stored_task_is_listed_and_zoomed_without_its_key() {
    let app = serve("task", true, false).await;
    let (task, key_text) = seed_task(&app.core, "flow");
    let key_id = app.core.store.crew_answer_key(&task).unwrap().unwrap().id;
    let (status, crews) = app.get("/api/crew/flow/crews").await;
    assert_eq!(status, 200);
    assert_eq!(crews["crews"][0]["id"], "crew-1");
    assert_eq!(crews["crews"][0]["tasks"], 1);
    let (status, list) = app.get("/api/crew/flow/tasks?crew=crew-1").await;
    assert_eq!(status, 200);
    assert_eq!(list["tasks"][0]["id"], task.as_str());
    assert_eq!(list["tasks"][0]["name"], "Task flow.");
    assert_eq!(list["tasks"][0]["stop_detail"], json!(null));
    assert_eq!(list["tasks"][0]["cells"].as_array().unwrap().len(), 10);
    let (status, detail) = app.get(&format!("/api/crew/flow/tasks/{task}")).await;
    assert_eq!(status, 200);
    assert_eq!(detail["brief"]["files"], json!(["src/**"]));
    for body in [&crews, &list, &detail] {
        let text = body.to_string();
        assert!(
            !text.contains(&key_text),
            "a response holds the key's check"
        );
        assert!(
            !text.contains(key_id.as_str()),
            "a response holds the key's id"
        );
    }
    // Paging walks the list with next_offset.
    let (_, page) = app
        .get("/api/crew/flow/tasks?crew=crew-1&limit=1&offset=1")
        .await;
    assert_eq!(page["tasks"], json!([]));
    assert_eq!(page["total"], 1);

    // The Run page: the prompt of a task that never ran, no check yet, and the key's id still absent.
    let (status, run) = app.get(&format!("/api/crew/flow/tasks/{task}/run")).await;
    assert_eq!(status, 200);
    assert_eq!(run["task"], task.as_str());
    assert_eq!(run["finished"], false);
    assert_eq!(run["prompt"]["text"], "Task flow.");
    assert_eq!(run["checks"], json!([]));
    assert_eq!(run["not_verified"], json!([]));
    assert_eq!(run["pull"], Value::Null);
    assert!(run["commit"].is_null());
    assert!(
        !run.to_string().contains(key_id.as_str()),
        "the Run page holds the key's id"
    );
}

#[tokio::test]
async fn a_stopped_task_names_its_typed_stop_detail_on_the_flow_and_the_board() {
    let app = serve("stop-detail", true, false).await;
    let (task, _) = seed_task(&app.core, "stop-detail");
    for to in ["routed", "running"] {
        app.core.store.move_crew_task(&task, to, None).unwrap();
    }
    let stopped = app
        .core
        .store
        .stop_crew_after_restart(&task, "already_resumed")
        .unwrap()
        .unwrap();
    assert_eq!(stopped.stop_detail.as_deref(), Some("worker_stopped_twice"));

    let (status, list) = app.get("/api/crew/flow/tasks?crew=crew-1").await;
    assert_eq!(status, 200);
    let row = &list["tasks"][0];
    assert_eq!(row["id"], task.as_str());
    assert_eq!(row["state"], "stopped");
    assert_eq!(row["stop_detail"], "worker_stopped_twice");

    let (status, board) = app.get("/api/crew/flow/board?crew=crew-1").await;
    assert_eq!(status, 200);
    let card = board["columns"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|column| column["cards"].as_array().unwrap())
        .find(|card| card["id"] == task.as_str())
        .expect("the task's card");
    assert_eq!(card["stop_reason"], "engine_error");
    assert_eq!(card["stop_detail"], "worker_stopped_twice");
}

#[tokio::test]
async fn a_worker_token_reads_a_running_task_without_its_check_text_and_gets_it_once_final() {
    // The service token alone, no person key and no development override: the route is Local, as it must stay.
    let app = serve_with(
        "worker-run",
        true,
        false,
        Access::new("token", vec![], None),
    )
    .await;
    let (task, key_text) = seed_task(&app.core, "worker-run");
    let row = app.core.store.crew_task(&task).unwrap().unwrap();
    let hash = |byte: &str| format!("sha256:{}", byte.repeat(64));
    let commit = "a".repeat(40);

    let mut evidence = json!({
        "v": 0, "type": "evidence", "id": "",
        "crew_id": row.crew_id.clone(),
        "author": { "role": "core", "engine": "orbyn" },
        "created_at": "2026-11-12T10:00:00Z",
        "run_id": row.run_id.clone(),
        "check": "chk-run",
        "command": key_text.clone(),
        "outcome": "pass",
        "exit_code": 0,
        "duration_ms": 5,
        "commit": commit.clone(),
        "log_hash": hash("b"),
        "excerpt": "",
        "artifacts": [],
        "proves": "It runs.",
        "does_not_prove": "Anything else."
    });
    evidence["id"] = json!(object_id(&evidence).unwrap());
    let evidence_id = evidence["id"].as_str().unwrap().to_owned();
    app.core
        .store
        .add_crew_object(&task, &CrewObject::parse(&evidence).unwrap())
        .unwrap();

    let mut gate = json!({
        "v": 0, "type": "gate", "id": "",
        "crew_id": row.crew_id.clone(),
        "author": { "role": "core", "engine": "orbyn" },
        "created_at": "2026-11-12T10:00:01Z",
        "run_id": row.run_id.clone(),
        "stage": "checks",
        "subject": task.clone(),
        "decision": "pass",
        "decided_by": "code",
        "evidence": [evidence_id.clone()],
        "reason": "All checks passed."
    });
    gate["id"] = json!(object_id(&gate).unwrap());
    app.core
        .store
        .add_crew_object(&task, &CrewObject::parse(&gate).unwrap())
        .unwrap();

    let mut result = json!({
        "v": 0, "type": "result", "id": "",
        "crew_id": row.crew_id.clone(),
        "author": { "role": "core", "engine": "orbyn" },
        "created_at": "2026-11-12T10:00:02Z",
        "run_id": row.run_id.clone(),
        "brief": task.clone(),
        "state": "passed",
        "final": true,
        "summary": "1 check passed.",
        "branch": Value::Null,
        "commit": commit.clone(),
        "checks": [{ "check": "chk-run", "evidence": evidence_id.clone(), "outcome": "pass" }],
        "not_verified": [],
        "attempts": 1,
        "usage": {},
        "route": Value::Null,
        "report": Value::Null
    });
    result["id"] = json!(object_id(&result).unwrap());
    app.core
        .store
        .add_crew_object(&task, &CrewObject::parse(&result).unwrap())
        .unwrap();

    app.core
        .store
        .move_crew_task(&task, "routed", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "running", None)
        .unwrap();
    let (status, running) = app.get(&format!("/api/crew/flow/tasks/{task}/run")).await;
    assert_eq!(status, 200);
    assert_eq!(running["finished"], false);
    assert_eq!(running["checks"].as_array().unwrap().len(), 1);
    assert_eq!(running["checks"][0]["label"], "");
    assert_eq!(running["checks"][0]["proves"], "");
    assert!(
        !running.to_string().contains(&key_text),
        "a worker token read a running task's check text"
    );

    app.core
        .store
        .move_crew_task(&task, "verifying", None)
        .unwrap();
    app.core
        .store
        .pass_crew_task(&task, &[evidence_id])
        .unwrap();
    let (status, finished) = app.get(&format!("/api/crew/flow/tasks/{task}/run")).await;
    assert_eq!(status, 200);
    assert_eq!(finished["finished"], true);
    assert_eq!(finished["checks"][0]["label"], key_text.as_str());
    assert_eq!(finished["checks"][0]["proves"], "It runs.");
}

#[tokio::test]
async fn the_artifacts_read_answers_one_task_and_keeps_the_key_out() {
    let app = serve("artifacts", true, false).await;
    let (task, key_text) = seed_task(&app.core, "artifacts");
    let key_id = app.core.store.crew_answer_key(&task).unwrap().unwrap().id;

    let (status, view) = app
        .get(&format!("/api/crew/flow/tasks/{task}/artifacts"))
        .await;
    assert_eq!(status, 200);
    assert_eq!(view["task"], task.as_str());
    assert_eq!(view["crew"], "crew-1");
    // The seeded task has no run, so no check ran and there is no checkout to read a diff or a head from.
    assert_eq!(view["checks"], json!([]));
    assert!(view["diff"].is_null());
    assert_eq!(view["diff_absent"], "no_checkout");
    assert!(view["head"].is_null());
    assert_eq!(view["head_absent"], "no_checkout");
    assert_eq!(view["truncated"], false);
    let text = view.to_string();
    assert!(
        !text.contains(&key_text),
        "a response holds the key's check"
    );
    assert!(
        !text.contains(key_id.as_str()),
        "a response holds the key's id"
    );
    // A bad id is invalid input, and an unknown task is not there.
    let (status, body) = app
        .get("/api/crew/flow/tasks/..%2F..%2Fetc/artifacts")
        .await;
    assert_eq!(status, 400);
    assert_eq!(body["code"], "invalid_input");
    let (status, _) = app.get("/api/crew/flow/tasks/sha256:abc/artifacts").await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn a_remote_viewer_may_read_them() {
    let app = serve("remote", true, true).await;
    let (task, _) = seed_task(&app.core, "remote");
    for path in [
        "/api/crew/flow/crews".to_owned(),
        "/api/crew/flow/tasks?crew=crew-1".to_owned(),
        format!("/api/crew/flow/tasks/{task}/artifacts"),
        format!("/api/crew/flow/tasks/{task}/artifacts/diff"),
        format!("/api/crew/flow/tasks/{task}/gates"),
        format!("/api/crew/tasks/{task}/samples"),
        format!("/api/crew/tasks/{task}/ledger"),
    ] {
        let (status, _) = app.get(&path).await;
        assert_eq!(status, 200, "{path}");
    }
}

#[tokio::test]
async fn with_the_flag_off_they_are_not_there() {
    let app = serve("off", false, false).await;
    let (_, unknown) = app.get("/api/crew-nothing").await;
    for path in [
        "/api/crew/flow/crews",
        "/api/crew/flow/tasks?crew=crew-1",
        "/api/crew/flow/run-link?project=p&number=1",
        "/api/crew/flow/tasks/sha256:abc",
        "/api/crew/flow/tasks/sha256:abc/artifacts",
        "/api/crew/flow/tasks/sha256:abc/artifacts/diff",
        "/api/crew/flow/tasks/sha256:abc/gates",
        "/api/crew/flow/tasks/sha256:abc/lanes/correctness",
        "/api/crew/flow/tasks/sha256:abc/run",
        "/api/crew/tasks/sha256:abc/samples",
        "/api/crew/tasks/sha256:abc/ledger",
    ] {
        let (status, body) = app.get(path).await;
        assert_eq!(status, 404, "{path}");
        assert_eq!(body, unknown, "{path} answers as an absent route does");
    }
}

#[tokio::test]
async fn a_task_sample_is_read_by_task_and_an_unknown_task_is_not_there() {
    let app = serve("samples", true, false).await;
    let (task, key_text) = seed_task(&app.core, "samples");
    let key_id = app.core.store.crew_answer_key(&task).unwrap().unwrap().id;
    let path = format!("/api/crew/tasks/{task}/samples");
    let (status, body) = app.get(&path).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["task_id"], task.as_str());
    let samples = body["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 1, "one task records exactly one sample");
    assert_eq!(samples[0]["task_id"], task.as_str());
    assert_eq!(samples[0]["kind"], "implement");
    assert_eq!(samples[0]["had_lessons"], false);
    assert_eq!(samples[0]["lesson_ids"], json!([]));
    assert_eq!(samples[0]["left_out_ids"], json!([]));
    assert_eq!(samples[0]["outcome"], Value::Null);
    assert_eq!(samples[0]["stop_reason"], Value::Null);
    assert_eq!(samples[0]["finished_at"], Value::Null);
    for text in [key_text.as_str(), key_id.as_str()] {
        assert!(!body.to_string().contains(text), "the read holds the key");
    }

    // The store's own state move writes the one outcome, and the read answers it with its finish time.
    app.core
        .store
        .move_crew_task(&task, "cancelled", None)
        .unwrap();
    let (status, body) = app.get(&path).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["samples"][0]["outcome"], "cancelled");
    assert!(body["samples"][0]["finished_at"].is_string());

    // A task nothing stored is not found.
    let (status, body) = app.get("/api/crew/tasks/sha256:none/samples").await;
    assert_eq!(
        (status, &body["code"]),
        (404, &json!("not_found")),
        "{body}"
    );
}

#[tokio::test]
async fn a_task_ledger_is_read_by_task_and_an_unknown_task_is_not_there() {
    let app = serve("ledger", true, false).await;
    let (task, _) = seed_task(&app.core, "ledger");
    let (status, body) = app.get(&format!("/api/crew/tasks/{task}/ledger")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["task_id"], task.as_str());
    assert_eq!(body["lines"], json!([]));
    assert_eq!(body["total"], 0);
    let (status, body) = app
        .get(&format!("/api/crew/tasks/{task}/ledger?limit=0"))
        .await;
    assert_eq!(status, 400, "{body}");
    let (status, body) = app.get("/api/crew/tasks/sha256:none/ledger").await;
    assert_eq!(
        (status, &body["code"]),
        (404, &json!("not_found")),
        "{body}"
    );
}

/// A project whose own folder is `repo`, and one task of it whose forge intent published pull request `pull`. Returns the
/// project's id and the task's id.
fn seed_run_link(app: &Served, name: &str, repo: &str, pull: u64) -> (String, String) {
    let project = app
        .core
        .store
        .add_project(orbyn_core::store::NewProject {
            path: repo,
            name,
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let (task, _) = seed_task(&app.core, name);
    app.core
        .store
        .add_crew_forge_merge(&orbyn_core::store::ForgeMerge {
            task_id: task.clone(),
            repo: project.path.clone(),
            remote: "origin".into(),
            branch: "main".into(),
            source: "crew/task-1".into(),
            candidate: "a".repeat(40),
            base: "b".repeat(40),
            combined: None,
            pull: Some(pull),
            phase: orbyn_core::store::ForgePhase::Prepared,
            merge_commit: None,
            evidence: Vec::new(),
            note: None,
            merge_sent: false,
            pull_url: None,
            revision: 0,
        })
        .unwrap();
    (project.id, task)
}

#[tokio::test]
async fn a_pull_requests_run_link_names_the_task_that_made_it_and_nothing_else() {
    let app = serve("run-link", true, false).await;
    let (project, task) = seed_run_link(&app, "run-link", "/checkout/run-link", 142);
    let (status, body) = app
        .get(&format!(
            "/api/crew/flow/run-link?project={project}&number=142"
        ))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["task"], task.as_str());

    // A number the project's own repository never published is not there, and neither is another repository's #9.
    for path in [
        format!("/api/crew/flow/run-link?project={project}&number=143"),
        format!("/api/crew/flow/run-link?project={project}&number=9"),
        "/api/crew/flow/run-link?project=nobody&number=142".to_owned(),
    ] {
        let (status, body) = app.get(&path).await;
        assert_eq!(
            (status, &body["code"]),
            (404, &json!("not_found")),
            "{path}"
        );
    }

    // A second project whose own task published #142 answers its own task, never the first's.
    let (other, other_task) =
        seed_run_link(&app, "run-link-other", "/checkout/run-link-other", 142);
    let (status, body) = app
        .get(&format!(
            "/api/crew/flow/run-link?project={other}&number=142"
        ))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["task"], other_task.as_str());
    assert_ne!(other_task, task);

    // The read names no key: no check text and no key id.
    let key = app.core.store.crew_answer_key(&task).unwrap().unwrap();
    assert!(
        !body.to_string().contains(key.id.as_str()),
        "the link holds the key's id"
    );

    // A request with no project or no number is invalid input.
    for path in [
        "/api/crew/flow/run-link?number=142",
        "/api/crew/flow/run-link?project=p",
        "/api/crew/flow/run-link",
        "/api/crew/flow/run-link?project=p&number=twelve",
    ] {
        let (status, body) = app.get(path).await;
        assert_eq!(status, 400, "{path}");
        assert_eq!(body["code"], "invalid_input", "{path}");
    }
}

#[tokio::test]
async fn the_run_read_names_the_pull_requests_address_and_published_head() {
    let app = serve("run-url", true, false).await;
    let (task, _) = seed_task(&app.core, "run-url");
    app.core
        .store
        .add_crew_forge_merge(&orbyn_core::store::ForgeMerge {
            task_id: task.clone(),
            repo: "/checkout/run-url".into(),
            remote: "origin".into(),
            branch: "main".into(),
            source: "crew/task-1".into(),
            candidate: "a".repeat(40),
            base: "b".repeat(40),
            combined: None,
            pull: Some(7),
            phase: orbyn_core::store::ForgePhase::Prepared,
            merge_commit: None,
            evidence: Vec::new(),
            note: None,
            merge_sent: false,
            pull_url: Some("https://example.invalid/repo/pull/7".into()),
            revision: 0,
        })
        .unwrap();
    let (status, run) = app.get(&format!("/api/crew/flow/tasks/{task}/run")).await;
    assert_eq!(status, 200);
    assert_eq!(run["pull"]["number"], 7);
    assert_eq!(run["pull"]["url"], "https://example.invalid/repo/pull/7");
    assert_eq!(run["pull"]["head"], "a".repeat(40));
}

#[tokio::test]
async fn the_artifacts_diff_and_gates_routes_answer_valid_requests_and_withhold_keys() {
    let app = serve("artifacts-diff-gates", true, false).await;
    let (task, key_text) = seed_task(&app.core, "diff-gates");
    let key_id = app.core.store.crew_answer_key(&task).unwrap().unwrap().id;

    for suffix in ["artifacts/diff", "gates"] {
        let (status, body) = app
            .get(&format!("/api/crew/flow/tasks/{task}/{suffix}"))
            .await;
        assert_eq!(status, 200, "{suffix}: {body}");
        assert_eq!(body["task"], task.as_str());
        assert_eq!(body["crew"], "crew-1");
        let text = body.to_string();
        assert!(!text.contains(&key_text), "{suffix} leaked key check");
        assert!(!text.contains(key_id.as_str()), "{suffix} leaked key id");
        assert!(!text.contains("worktree"), "{suffix} leaked worktree field");
        assert!(
            !text.contains("thread_id"),
            "{suffix} leaked thread_id field"
        );

        let (bad_status, bad_body) = app
            .get(&format!("/api/crew/flow/tasks/..%2F..%2Fetc/{suffix}"))
            .await;
        assert_eq!(bad_status, 400, "{suffix}");
        assert_eq!(bad_body["code"], "invalid_input", "{suffix}");

        let (missing_status, _) = app
            .get(&format!("/api/crew/flow/tasks/sha256:abc/{suffix}"))
            .await;
        assert_eq!(missing_status, 404, "{suffix}");
    }
}

#[tokio::test]
async fn verify_run_endpoint_checks_gate_auth_remote_and_proof_states() {
    // Flag off: 404.
    let off = serve("verify-off", false, false).await;
    let (status, _) = off.post("/api/crew/flow/runs/sha256:abc/verify").await;
    assert_eq!(status, 404);

    // Remote viewer: 403 local_only.
    let remote = serve("verify-remote", true, true).await;
    let (status, body) = remote.post("/api/crew/flow/runs/sha256:abc/verify").await;
    assert_eq!((status, body["code"].as_str()), (403, Some("local_only")));

    // Local Preview on: unknown task -> 404, unsigned seeded task -> 200 unsigned.
    let app = serve("verify-local", true, false).await;
    let (status, _) = app.post("/api/crew/flow/runs/sha256:abc/verify").await;
    assert_eq!(status, 404);

    let (task, key_text) = seed_task(&app.core, "verify-local");
    let (status, body) = app
        .post(&format!("/api/crew/flow/runs/{task}/verify"))
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["status"], "unsigned");
    assert!(body.get("signed_at").is_none_or(Value::is_null));

    // A signed final result verifies as verified with signed_at; tampering returns mismatch.
    let task_row = app.core.store.crew_task(&task).unwrap().unwrap();
    let mut evidence = json!({
        "v": 0, "type": "evidence", "id": "",
        "crew_id": task_row.crew_id.clone(),
        "author": { "role": "core", "engine": "orbyn" },
        "created_at": "2026-11-12T10:04:59Z",
        "run_id": task_row.run_id.clone(),
        "check": "chk-run",
        "command": key_text,
        "outcome": "pass",
        "exit_code": 0,
        "duration_ms": 5,
        "commit": "a".repeat(40),
        "log_hash": format!("sha256:{}", "b".repeat(64)),
        "excerpt": "",
        "artifacts": [],
        "proves": "It runs.",
        "does_not_prove": "Anything else."
    });
    evidence["id"] = json!(object_id(&evidence).unwrap());
    let evidence_id = evidence["id"].as_str().unwrap().to_owned();
    app.core
        .store
        .add_crew_object(&task, &CrewObject::parse(&evidence).unwrap())
        .unwrap();

    let stamper = Stamper {
        crew_id: wire::CrewId::new("crew-1").unwrap(),
        engine: wire::CrewToken::new("core").unwrap(),
        member: wire::CrewMember::new("worker-1").unwrap(),
        now: wire::CrewTimestamp::new("2026-11-12T10:05:00Z").unwrap(),
    };
    let mut result = wire::CrewResult {
        v: 0,
        id: wire::CrewHash::new(format!("sha256:{}", "0".repeat(64))).unwrap(),
        crew_id: stamper.crew_id,
        author: wire::CrewAuthor {
            role: wire::CrewRole::Core,
            engine: stamper.engine,
            member: None,
        },
        created_at: stamper.now,
        run_id: wire::CrewId::new(task_row.run_id.clone()).unwrap(),
        brief: wire::CrewHash::new(task.clone()).unwrap(),
        state: wire::ResultState::Passed,
        r#final: true,
        stop_reason: None,
        summary: "Passed.".into(),
        branch: None,
        commit: None,
        checks: vec![wire::ResultCheck {
            check: wire::CrewId::new("chk-run").unwrap(),
            evidence: wire::CrewHash::new(evidence_id.clone()).unwrap(),
            outcome: wire::CheckOutcome::Pass,
        }],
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
    result.id = CrewObject::Result(result.clone()).computed_id().unwrap();
    app.core
        .store
        .add_crew_object(&task, &CrewObject::Result(result.clone()))
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "routed", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "running", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "verifying", None)
        .unwrap();
    let passed_row = app
        .core
        .store
        .pass_crew_task(&task, &[evidence_id])
        .unwrap();
    app.core
        .sign_run_proof_for_test(&passed_row, &result)
        .unwrap();

    let (status, body) = app
        .post(&format!("/api/crew/flow/runs/{task}/verify"))
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["status"], "verified");
    assert!(body["signed_at"].as_str().is_some_and(|at| !at.is_empty()));

    let mut sig = app.core.store.crew_run_signature(&task).unwrap().unwrap();
    sig.digest = format!("sha256:{}", "a".repeat(64));
    app.core.store.record_crew_run_signature(&sig).unwrap();
    let (status, body) = app
        .post(&format!("/api/crew/flow/runs/{task}/verify"))
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["status"], "mismatch");
}

#[tokio::test]
async fn dismiss_finding_route_requires_person_key_is_local_only_and_updates_flow() {
    let access = Access::new("token", vec![], None).with_person_key(Some("person-key"));
    let app = serve_with("dismiss-finding", true, false, access).await;
    let project = app
        .core
        .store
        .add_project(orbyn_core::store::NewProject {
            path: "/checkout/dismiss-finding",
            name: "dismiss-finding",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let lead_thread = app
        .core
        .store
        .create_thread(orbyn_core::store::NewThread {
            project_id: project.id.clone(),
            title: "Lead title".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let worker_thread = app
        .core
        .store
        .create_thread(orbyn_core::store::NewThread {
            project_id: project.id.clone(),
            title: "Worker title".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let stamper = Stamper {
        crew_id: wire::CrewId::new(lead_thread.id.clone()).unwrap(),
        engine: wire::CrewToken::new("claude").unwrap(),
        member: wire::CrewMember::new("lead-01").unwrap(),
        now: wire::CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
    };
    let work_brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": "Task dismiss-finding.",
            "inputs": [],
            "files": [{ "path": "src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .unwrap();
    let work_key = stamper
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-run", "kind": "command", "params": { "run": "true" }, "proves": "It runs." }],
                "protected_paths": ["tests/**"]
            }),
            &work_brief.id,
        )
        .unwrap();
    let row = app
        .core
        .store
        .create_crew_task(&work_brief, &work_key, "run-dismiss-finding")
        .unwrap();
    let task = row.id.clone();
    app.core
        .store
        .add_crew_run(&task, &lead_thread.id, "worker-01")
        .unwrap();
    app.core
        .store
        .set_crew_worker(&task, &worker_thread.id, &project.path, None)
        .unwrap();

    // Seed a review task and a finding against it.
    let lane_stamper = Stamper {
        crew_id: wire::CrewId::new(lead_thread.id.clone()).unwrap(),
        engine: wire::CrewToken::new("beta").unwrap(),
        member: wire::CrewMember::new("security-01").unwrap(),
        now: wire::CrewTimestamp::new("2026-11-12T10:05:00Z").unwrap(),
    };
    let lane_brief = lane_stamper
        .brief(&json!({
            "kind": "review",
            "outcome": "Security review.",
            "inputs": [],
            "files": [],
            "allowed_effects": ["read_repo"],
            "stop_when": ["Done."],
            "budget": { "turns": 10, "minutes": 10 }
        }))
        .unwrap();
    let lane_key = lane_stamper
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-read-only", "kind": "command", "params": { "run": "true" }, "proves": "Read-only." }],
                "protected_paths": []
            }),
            &lane_brief.id,
        )
        .unwrap();
    let lane_task = app
        .core
        .store
        .create_crew_task(&lane_brief, &lane_key, "run-lane-dismiss")
        .unwrap();
    let lane_thread = app
        .core
        .store
        .create_thread(orbyn_core::store::NewThread {
            project_id: project.id,
            title: "Security reviewer title".into(),
            engine: "beta".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let worker_tid = worker_thread.id.clone();
    let lane_tid = lane_thread.id.clone();
    app.core
        .store
        .add_crew_run(&lane_task.id, &lead_thread.id, "security-01")
        .unwrap();
    app.core
        .store
        .set_crew_worker(&lane_task.id, &lane_tid, &project.path, None)
        .unwrap();
    let commit = "a".repeat(40);
    app.core
        .store
        .add_crew_review(&orbyn_core::store::CrewReview {
            task_id: lane_task.id.clone(),
            subject_id: task.clone(),
            lane: "security".into(),
            role: "review".into(),
            round: 1,
            commit: commit.clone(),
            check_of: None,
        })
        .unwrap();
    let mut finding = json!({
        "v": 0, "type": "finding", "id": "",
        "crew_id": row.crew_id,
        "author": { "role": "reviewer", "engine": "beta", "member": "security-01" },
        "created_at": "2026-11-12T10:06:00Z",
        "run_id": lane_task.run_id,
        "lane": "security",
        "commit": commit,
        "severity": "high",
        "path": "src/lib.rs",
        "line": 12,
        "claim": "Potential issue.",
        "evidence": "Observed in src/lib.rs."
    });
    finding["id"] = json!(object_id(&finding).unwrap());
    let finding_id = finding["id"].as_str().unwrap().to_owned();
    let CrewObject::Finding(parsed_finding) = CrewObject::parse(&finding).unwrap() else {
        unreachable!();
    };
    app.core
        .store
        .add_crew_finding(&lane_task.id, &parsed_finding, "fp-sec", 10)
        .unwrap();
    let mut evidence = json!({
        "v": 0, "type": "evidence", "id": "",
        "crew_id": row.crew_id,
        "author": { "role": "core", "engine": "orbyn" },
        "created_at": "2026-11-12T10:06:01Z",
        "run_id": lane_task.run_id,
        "check": "chk-read-only",
        "command": "true",
        "outcome": "pass",
        "exit_code": 0,
        "duration_ms": 1,
        "commit": commit,
        "log_hash": format!("sha256:{}", "b".repeat(64)),
        "excerpt": "",
        "artifacts": [],
        "proves": "Read-only.",
        "does_not_prove": "Anything else."
    });
    evidence["id"] = json!(object_id(&evidence).unwrap());
    let evidence_id = evidence["id"].as_str().unwrap().to_owned();
    app.core
        .store
        .add_crew_object(&lane_task.id, &CrewObject::parse(&evidence).unwrap())
        .unwrap();
    for to in ["routed", "running", "verifying"] {
        app.core
            .store
            .move_crew_task(&lane_task.id, to, None)
            .unwrap();
    }
    app.core
        .store
        .pass_crew_task(&lane_task.id, &[evidence_id])
        .unwrap();

    let path = format!("/api/crew/flow/findings/{finding_id}/dismiss");
    let url = format!("http://127.0.0.1:{}{path}", app.port);
    let body = json!({ "reason": "Reviewed and accepted." });

    // Missing person key -> 403 desktop_required
    let no_person = reqwest::Client::new()
        .post(&url)
        .bearer_auth("token")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(no_person.status().as_u16(), 403);

    // Valid person key -> 200
    let ok = reqwest::Client::new()
        .post(&url)
        .bearer_auth("token")
        .header("x-orbyn-person", "person-key")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status().as_u16(), 200);
    let resp: Value = ok.json().await.unwrap();
    assert_eq!(resp["finding"], finding_id.as_str());
    assert_eq!(resp["dismissal"]["reason"], "Reviewed and accepted.");

    // Empty body is also accepted (optional reason) and idempotent on the same finding.
    let empty = reqwest::Client::new()
        .post(&url)
        .bearer_auth("token")
        .header("x-orbyn-person", "person-key")
        .send()
        .await
        .unwrap();
    assert_eq!(empty.status().as_u16(), 200);

    // Flow reads reflect the dismissal and linked thread metadata.
    let (status, lane_detail) = app
        .get(&format!("/api/crew/flow/tasks/{task}/lanes?lane=security"))
        .await;
    assert_eq!(status, 200);
    assert_eq!(lane_detail["worker_thread_id"], worker_tid.as_str());
    assert_eq!(lane_detail["worker_thread_title"], "Worker title");
    assert_eq!(lane_detail["lane_thread_id"], lane_tid.as_str());
    assert_eq!(lane_detail["lane_thread_title"], "Security reviewer title");
    assert_eq!(lane_detail["findings"][0]["status"], "dismissed");
    assert_eq!(
        lane_detail["findings"][0]["dismissed"]["reason"],
        "Reviewed and accepted."
    );
    assert_eq!(lane_detail["findings"][0]["commit"], commit);

    // Remote viewer -> 403
    let remote = serve_with(
        "dismiss-finding-remote",
        true,
        true,
        Access::new("token", vec![], None).with_person_key(Some("person-key")),
    )
    .await;
    let rem = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}{path}", remote.port))
        .bearer_auth("token")
        .header("x-orbyn-person", "person-key")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(rem.status().as_u16(), 403);
}

#[tokio::test]
async fn manual_artifact_prune_enforces_person_key_closed_state_and_updates_artifacts_view() {
    let key = "0123456789abcdef".repeat(4);
    let access = Access::new("token", vec![], None).with_person_key(Some(&key));
    let app = serve_with("prune-route", true, false, access).await;
    let (task, key_text) = seed_task(&app.core, "prune-route");
    let run_id = app.core.store.crew_task(&task).unwrap().unwrap().run_id;
    let hash = format!("sha256:{}", "a".repeat(64));
    let mut evidence = json!({
        "v": 0,
        "type": "evidence",
        "id": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "crew_id": "crew-1",
        "author": { "role": "core", "engine": "orbyn" },
        "created_at": "2026-11-12T10:01:00Z",
        "run_id": run_id,
        "check": "chk-run",
        "command": key_text,
        "outcome": "pass",
        "duration_ms": 5,
        "commit": "0000000000000000000000000000000000000000",
        "log_hash": "sha256:1111111111111111111111111111111111111111111111111111111111111111",
        "excerpt": "ok",
        "artifacts": [{ "kind": "log", "hash": hash, "name": "Check output" }],
        "proves": "It runs.",
        "does_not_prove": "Nothing."
    });
    evidence["id"] = json!(object_id(&evidence).unwrap().as_str());
    let evidence_id = evidence["id"].as_str().unwrap().to_owned();
    let parsed = CrewObject::parse(&evidence).unwrap();
    app.core.store.add_crew_object(&task, &parsed).unwrap();

    let prune_path = format!("/api/crew/flow/tasks/{task}/artifacts/prune");

    // Missing person key is refused with 403 person_required.
    let (status, body) = app.post_person(&prune_path, None).await;
    assert_eq!((status, &body["code"]), (403, &json!("person_required")));

    // Open task is refused with 400 invalid_input.
    let (status, body) = app.post_person(&prune_path, Some(&key)).await;
    assert_eq!((status, &body["code"]), (400, &json!("invalid_input")));

    // Close the task as passed, then prune with person key.
    app.core
        .store
        .move_crew_task(&task, "routed", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "running", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "verifying", None)
        .unwrap();
    app.core
        .store
        .pass_crew_task(&task, &[evidence_id])
        .unwrap();

    let (status, body) = app.post_person(&prune_path, Some(&key)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["pruned"], 1);

    // Idempotent second call returns pruned: 0.
    let (status, body) = app.post_person(&prune_path, Some(&key)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["pruned"], 0);

    // GET /artifacts now includes pruned_at and pruned_reason: "manual".
    let (status, view) = app
        .get(&format!("/api/crew/flow/tasks/{task}/artifacts"))
        .await;
    assert_eq!(status, 200);
    let art = &view["checks"][0]["artifacts"][0];
    assert_eq!(art["hash"], hash);
    assert!(art["pruned_at"].as_str().is_some());
    assert_eq!(art["pruned_reason"], "manual");
}
