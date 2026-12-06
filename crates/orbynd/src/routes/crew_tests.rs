//! The Crew routes: the Preview gate, the route table, the credential, the remote refusal, every guard refusal over HTTP, and
//! what a response never holds. The table test walks every route the router registers, so a `/api/crew` route that is in
//! neither list, or that answers with the flag off, fails here. Values that stand for a secret or a key are named by label and
//! built at run time.

use std::collections::BTreeSet;
use std::sync::Arc;

use orbyn_contracts as wire;
use orbyn_core::crew::Stamper;
use orbyn_core::crew::fixtures::{self, merge_record};
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::crew::GUARDS;
use super::router;
use super::tests::registered;
use crate::http::AppState;
use crate::http::access::Access;
use orbyn_core::crew::changes::{READS, STATE_CHANGING, changes_crew_state};

struct Served {
    port: u16,
    core: Arc<Core>,
    routes: BTreeSet<(String, String)>,
    dir: std::path::PathBuf,
}

async fn serve(name: &str, preview: bool, remote: bool) -> Served {
    let dir = std::env::temp_dir().join(format!("orbynd-crew-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut config = CoreConfig::new(dir.clone(), "http://127.0.0.1:1".into());
    let absent = dir.join("absent-native");
    assert!(absent.is_absolute() && absent.starts_with(&dir) && !absent.exists());
    config.engines.claude_program = absent.join("claude.exe").to_string_lossy().into_owned();
    config.engines.codex_program = absent.join("codex.exe").to_string_lossy().into_owned();
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = preview;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    let app = router(AppState {
        core: core.clone(),
        access: Arc::new(Access::new("token", vec![], None).with_dev_person_override(true)),
        remote,
        ui_dir: None,
        images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
    });
    let routes = registered(&app);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    Served {
        port,
        core,
        routes,
        dir,
    }
}

impl Served {
    async fn call_as(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        token: Option<&str>,
    ) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut request = reqwest::Client::new().request(method.parse().unwrap(), url);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        self.call_as(method, path, body, Some("token")).await
    }

    fn crew_routes(&self) -> Vec<(String, String)> {
        self.routes
            .iter()
            .filter(|(_, path)| path.contains("crew"))
            .cloned()
            .collect()
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn concrete(path: &str) -> String {
    path.replace("{task_id}", "task-1")
        .replace("{thread_id}", "thread-1")
        .replace("{lane_id}", "correctness")
        .replace("{id}", "task-1")
}

#[tokio::test]
async fn second_engine_notices_are_persistent_preview_gated_and_dismissed_only_locally() {
    let served = serve("second-engine", true, false).await;
    let (task, _) = seed_task(&served.core, "second-engine");
    let id = served.core.store.add_crew_autopilot_event(&task, "crew-1", "denied",
        &json!({"mode":"full","needs_second_engine":true,"action":{"target":"install zod","lead_engine":"alpha","lead_family":"alpha"}})).unwrap();
    let (status, first) = served
        .call("GET", "/api/crew/approvals/second-engine?limit=1", None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(first["items"][0]["id"], id);
    assert_eq!(
        served
            .call("GET", "/api/crew/approvals/second-engine?limit=1", None)
            .await
            .1,
        first
    );
    assert_eq!(
        served
            .call("GET", "/api/crew/approvals/second-engine?before=-1", None)
            .await
            .0,
        400
    );
    let path = format!("/api/crew/approvals/second-engine/{id}/dismiss");
    assert_eq!(served.call("POST", &path, Some(json!({}))).await.0, 200);
    assert_eq!(served.call("POST", &path, Some(json!({}))).await.0, 200);
    assert_eq!(
        served
            .call("GET", "/api/crew/approvals/second-engine", None)
            .await
            .1["items"],
        json!([])
    );
    let remote = serve("second-engine-remote", true, true).await;
    assert_eq!(remote.call("POST", &path, Some(json!({}))).await.0, 403);
    let off = serve("second-engine-off", false, false).await;
    assert_eq!(
        off.call("GET", "/api/crew/approvals/second-engine", None)
            .await
            .0,
        404
    );
    assert_eq!(off.call("POST", &path, Some(json!({}))).await.0, 404);
}

/// A task with a stored brief and key, and the text of one of the key's checks.
fn seed_task(core: &Core, label: &str) -> (String, String) {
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
    let key_command = format!("echo key-check-{label}-text");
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
async fn with_the_flag_off_every_crew_route_is_not_found() {
    let app = serve("off", false, false).await;
    let routes = app.crew_routes();
    assert!(!routes.is_empty(), "the router registers Crew routes");
    let (_, unknown) = app.call("GET", "/api/crew-nothing", None).await;
    for (method, path) in &routes {
        assert!(
            path.starts_with("/api/crew"),
            "a Crew route sits under /api/crew"
        );
        // The route's own method and every other: a wrong method must not tell a viewer the route exists.
        for tried in [
            "GET",
            "POST",
            "PUT",
            "PATCH",
            "DELETE",
            "HEAD",
            method.as_str(),
        ] {
            let (status, body) = app.call(tried, &concrete(path), Some(json!({}))).await;
            assert_eq!(status, 404, "{tried} on the {method} route is hidden");
            if tried != "HEAD" {
                assert_eq!(body, unknown, "it answers as an absent route does");
            }
        }
    }
    let (status, info) = app.call("GET", "/api/info", None).await;
    assert_eq!(status, 200);
    assert!(info.get("crew_preview").is_none());
}

#[tokio::test]
async fn the_route_table_agrees_with_the_core_marker_and_every_change_names_its_guard() {
    let app = serve("table", true, false).await;
    let found: BTreeSet<(String, String)> = app
        .crew_routes()
        .into_iter()
        .map(|(method, path)| (method, path.replace("{task_id}", "{id}")))
        .collect();
    let owned = |list: &[(&str, &str)]| -> BTreeSet<(String, String)> {
        list.iter()
            .map(|(m, p)| ((*m).to_owned(), (*p).to_owned()))
            .collect()
    };
    let (reads, changes) = (owned(READS), owned(STATE_CHANGING));
    assert!(reads.is_disjoint(&changes), "a route is a read or a change");
    let listed: BTreeSet<_> = reads.union(&changes).cloned().collect();
    assert_eq!(
        found, listed,
        "every Crew route is a read or a change the core marks, and every marked route exists"
    );
    // The marker the core refuses by path agrees with the methods: nothing but a GET is a read. A path that carries both
    // a read and a person write is refused whole, because the marker is by path; its GET is listed in READS and answers a
    // person, but an agent's request to the same path is refused with the write's.
    let shared: BTreeSet<&str> = reads
        .iter()
        .filter(|(_, path)| changes.iter().any(|(_, change)| change == path))
        .map(|(_, path)| path.as_str())
        .collect();
    for (method, path) in &found {
        let marked = changes_crew_state(&path.replace("{id}", "task-1"));
        if method == "GET" && shared.contains(path.as_str()) {
            assert!(
                marked,
                "{path} shares a person write's path, so it is refused whole"
            );
        } else {
            assert_eq!(
                marked,
                method != "GET",
                "{method} is marked as the core marks it"
            );
        }
    }
    // Every change names a guard, and every guard is for a marked change.
    let guarded: BTreeSet<(String, String)> = GUARDS
        .iter()
        .map(|(m, p, _)| ((*m).to_owned(), (*p).to_owned()))
        .collect();
    assert_eq!(guarded, changes, "each change has exactly one guard");
    for (_, _, guard) in GUARDS {
        assert!(guard.len() > 20, "a change route names its guard");
        assert!(guard.contains("local only"), "a change route is local only");
    }
}

#[tokio::test]
async fn every_crew_route_needs_the_credential() {
    for preview in [true, false] {
        let app = serve(if preview { "auth-on" } else { "auth-off" }, preview, false).await;
        for (method, path) in app.crew_routes() {
            for token in [None, Some("not-the-token")] {
                let (status, _) = app
                    .call_as(&method, &concrete(&path), Some(json!({})), token)
                    .await;
                assert_eq!(status, 401, "route {method} needs the token");
            }
        }
    }
}

#[tokio::test]
async fn a_remote_viewer_reads_and_cannot_change_anything() {
    let app = serve("remote", true, true).await;
    for (method, path) in STATE_CHANGING {
        let (status, body) = app.call(method, &concrete(path), Some(json!({}))).await;
        assert_eq!(status, 403, "a remote viewer cannot change state");
        // Approving once needs the desktop app, so a remote viewer is told that; everything else is local only.
        let code = if path.ends_with("/approve-once") {
            "desktop_required"
        } else {
            "local_only"
        };
        assert_eq!(body["code"], code, "{path}");
    }
    let (status, _) = app.call("GET", "/api/crew/autopilot", None).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn the_preview_flag_is_readable_and_never_settable() {
    let app = serve("flag", true, false).await;
    let (status, body) = app.call("GET", "/api/crew/preview", None).await;
    assert_eq!((status, &body), (200, &json!({ "enabled": true })));
    let (_, info) = app.call("GET", "/api/info", None).await;
    assert_eq!(info["crew_preview"], true);
    for method in ["PUT", "POST", "PATCH", "DELETE"] {
        let (status, _) = app
            .call(
                method,
                "/api/crew/preview",
                Some(json!({ "enabled": false })),
            )
            .await;
        assert_eq!(status, 405, "{method} cannot set the flag");
    }
    assert!(app.core.config.crew_preview, "the flag did not move");
}

#[tokio::test]
async fn reads_answer_empty_views_and_every_list_is_bounded() {
    let app = serve("reads", true, false).await;
    for path in [
        "/api/crew/autopilot",
        "/api/crew/autopilot/guards",
        "/api/crew/autopilot/review",
        "/api/crew/autopilot/merge-queue",
        "/api/crew/autopilot/watch",
        "/api/crew/autopilot/digest",
        "/api/crew/approvals",
        "/api/crew/stops",
        "/api/crew/trust",
    ] {
        let (status, _) = app.call("GET", path, None).await;
        assert_eq!(status, 200, "{path}");
    }
    let (_, modes) = app.call("GET", "/api/crew/autopilot", None).await;
    assert_eq!(modes["effective_default"], "full");
    assert_eq!(modes["confirmed"], false);
    let (_, guards) = app.call("GET", "/api/crew/autopilot/guards", None).await;
    assert_eq!(guards["always_denied"].as_array().unwrap().len(), 10);
    assert_eq!(guards["in_a_row_limit"], 3);
    assert_eq!(guards["in_a_run_limit"], 20);
    let (_, digest) = app.call("GET", "/api/crew/autopilot/digest", None).await;
    assert_eq!(digest["quiet"], true);
    let (_, queue) = app
        .call("GET", "/api/crew/autopilot/merge-queue", None)
        .await;
    assert_eq!(queue["forecast"]["conflict_forecast"], false);
    // Bounds and shapes.
    for path in [
        "/api/crew/approvals?limit=0",
        "/api/crew/approvals?limit=201",
        "/api/crew/approvals?limit=-1",
        "/api/crew/approvals?offset=abc",
        "/api/crew/approvals?offset=100001",
        "/api/crew/approvals?kind=nothing",
        "/api/crew/approvals?task=..%2Fetc",
        "/api/crew/autopilot/review?limit=1000",
        "/api/crew/autopilot/watch?limit=0",
        "/api/crew/autopilot/merge-queue?offset=x",
        "/api/crew/autopilot/digest?hours=0",
        "/api/crew/autopilot/digest?hours=721",
        "/api/crew/autopilot/risk/..%2F..%2Fetc",
        "/api/crew/autopilot/review/a%20b/revert-check",
    ] {
        let (status, body) = app.call("GET", path, None).await;
        assert_eq!(status, 400, "{path}");
        assert_eq!(body["code"], "invalid_input", "{path}");
    }
    let (status, _) = app
        .call("GET", "/api/crew/autopilot/risk/task-1", None)
        .await;
    assert_eq!(status, 404);
    let (status, _) = app
        .call("GET", "/api/crew/approvals?limit=200&offset=100000", None)
        .await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn the_daily_digest_time_is_read_by_anyone_and_saved_only_by_the_person_with_crew_on() {
    let app = serve("digest-time", true, false).await;
    let (status, body) = app
        .call("GET", "/api/crew/autopilot/digest/schedule", None)
        .await;
    assert_eq!(status, 200);
    // The default is 17:00 with no offset, which sends nothing until a person first saves a time.
    assert_eq!(body, json!({ "time": "17:00", "utc_offset_minutes": null }));
    for (asked, want) in [
        (json!({ "time": "09:30", "utc_offset_minutes": 660 }), 200),
        (json!({ "time": "25:00", "utc_offset_minutes": 0 }), 400),
        (json!({ "time": "09:60", "utc_offset_minutes": 0 }), 400),
        (json!({ "time": "nine", "utc_offset_minutes": 0 }), 400),
        (json!({ "time": "09:30", "utc_offset_minutes": 5000 }), 400),
        (json!({ "time": "09:30" }), 400),
        (
            json!({ "time": "09:30", "utc_offset_minutes": 0, "extra": true }),
            400,
        ),
    ] {
        let (status, answer) = app
            .call(
                "POST",
                "/api/crew/autopilot/digest/schedule/set",
                Some(asked.clone()),
            )
            .await;
        assert_eq!(status, want, "{asked}");
        if want == 200 {
            assert_eq!(answer, asked);
        } else {
            assert_eq!(answer["code"], "invalid_input", "{asked}");
        }
    }
    let (_, saved) = app
        .call("GET", "/api/crew/autopilot/digest/schedule", None)
        .await;
    assert_eq!(saved, json!({ "time": "09:30", "utc_offset_minutes": 660 }));
    // With Crew off the route is not there, for either method.
    let off = serve("digest-time-off", false, false).await;
    for method in ["GET", "POST"] {
        let (status, _) = off
            .call(
                method,
                "/api/crew/autopilot/digest/schedule",
                Some(json!({ "time": "09:30", "utc_offset_minutes": 0 })),
            )
            .await;
        assert_eq!(status, 404, "{method} is hidden with Crew off");
    }
    // A remote viewer reads it and cannot save it.
    let remote = serve("digest-time-remote", true, true).await;
    let (status, _) = remote
        .call("GET", "/api/crew/autopilot/digest/schedule", None)
        .await;
    assert_eq!(status, 200);
    let (status, body) = remote
        .call(
            "POST",
            "/api/crew/autopilot/digest/schedule/set",
            Some(json!({ "time": "09:30", "utc_offset_minutes": 0 })),
        )
        .await;
    assert_eq!(status, 403);
    assert_eq!(body["code"], "local_only");
}

#[tokio::test]
async fn the_area_reads_are_bounded_read_only_and_never_write() {
    let app = serve("areas", true, false).await;
    let (status, thresholds) = app
        .call("GET", "/api/crew/autopilot/thresholds", None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(thresholds["proposed"], true);
    assert_eq!(thresholds["window_days"], 30);
    assert_eq!(thresholds["min_merges"], 10);
    for path in [
        "/api/crew/autopilot/areas",
        "/api/crew/autopilot/areas?project=..%2Fx",
        "/api/crew/autopilot/areas?project=a%20b",
        "/api/crew/autopilot/areas/history",
        "/api/crew/autopilot/areas/history?project=p",
        "/api/crew/autopilot/areas/history?project=p&area=",
        "/api/crew/trust?project=..%2Fx",
    ] {
        let (status, body) = app.call("GET", path, None).await;
        assert_eq!(status, 400, "{path}");
        assert_eq!(body["code"], "invalid_input", "{path}");
    }
    for path in [
        "/api/crew/autopilot/areas?project=no-such-project",
        "/api/crew/autopilot/areas/history?project=no-such-project&area=src%2Fa",
        "/api/crew/trust?project=no-such-project",
    ] {
        let (status, _) = app.call("GET", path, None).await;
        assert_eq!(status, 404, "{path}");
    }
    let project = fixtures::add_project(&app.core, app.dir.join("areas-project").to_str().unwrap());
    let (status, areas) = app
        .call(
            "GET",
            &format!("/api/crew/autopilot/areas?project={}", project),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(areas["ceiling"], "full");
    assert_eq!(areas["enforced"], true);
    assert_eq!(areas["total"], 0);
    let (status, _) = app
        .call(
            "GET",
            &format!("/api/crew/autopilot/areas?project={}&limit=201", project),
            None,
        )
        .await;
    assert_eq!(status, 400);
    let (status, history) = app
        .call(
            "GET",
            &format!(
                "/api/crew/autopilot/areas/history?project={}&area=src%2Fa",
                project
            ),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(history["area"], "src/a");
    assert_eq!(history["events"], json!([]));
    let (status, trust) = app
        .call("GET", &format!("/api/crew/trust?project={}", project), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(trust["autonomy_by_area"], true);
    assert_eq!(trust["solo_baseline"]["recorded_merges"], 0);
    assert_eq!(trust["solo_baseline"]["min_sample"], 10);
    assert_eq!(trust["solo_baseline"]["ready"], false);
    assert_eq!(trust["solo_baseline"]["rows"], json!([]));
    assert_eq!(trust["reviewer_precision"], json!([]));
    // All three are reads: the core's marker does not refuse them, and none of them is listed as a change.
    for path in [
        "/api/crew/autopilot/areas",
        "/api/crew/autopilot/areas/history",
        "/api/crew/autopilot/thresholds",
    ] {
        assert!(!changes_crew_state(path), "{path}");
        assert!(STATE_CHANGING.iter().all(|(_, p)| *p != path));
        assert!(READS.contains(&("GET", path)));
    }
}

#[tokio::test]
async fn a_mode_is_saved_only_through_the_core_and_only_for_something_real() {
    let app = serve("mode", true, false).await;
    let put = |body: Value| {
        let app = &app;
        async move {
            app.call("PUT", "/api/crew/autopilot/mode", Some(body))
                .await
        }
    };
    for (body, want) in [
        (json!({ "scope": "default", "id": "x", "mode": "on" }), 400),
        (json!({ "scope": "repo", "mode": "on" }), 400),
        (json!({ "scope": "repo", "id": "../x", "mode": "on" }), 400),
        (
            json!({ "scope": "repo", "id": "no-such-project", "mode": "on" }),
            404,
        ),
        (
            json!({ "scope": "crew", "id": "no-such-crew", "mode": "on" }),
            404,
        ),
        (json!({ "scope": "default", "mode": "yolo" }), 400),
        (json!({ "scope": "global", "mode": "on" }), 400),
        (json!({ "mode": "on" }), 400),
        (
            json!({ "scope": "default", "mode": "on", "extra": true }),
            200,
        ),
    ] {
        let (status, _) = put(body.clone()).await;
        assert_eq!(status, want, "{body}");
    }
    let (_, modes) = app.call("GET", "/api/crew/autopilot", None).await;
    assert_eq!(modes["effective_default"], "on");
    assert_eq!(modes["confirmed"], true);
    assert_eq!(modes["entries"].as_array().unwrap().len(), 1);
    // A crew that has a task may have its own mode.
    let (task, _) = seed_task(&app.core, "mode");
    app.core
        .store
        .add_crew_run(&task, "lead-thread", "worker-1")
        .unwrap();
    let (status, _) = put(json!({ "scope": "crew", "id": "crew-1", "mode": "off" })).await;
    assert_eq!(status, 200);
    let (_, modes) = app.call("GET", "/api/crew/autopilot", None).await;
    assert_eq!(modes["entries"].as_array().unwrap().len(), 2);
    assert_eq!(modes["effective_default"], "on");
}

#[tokio::test]
async fn confirming_keeps_the_default_and_changes_no_mode() {
    let app = serve("confirm", true, false).await;
    let (status, modes) = app
        .call("POST", "/api/crew/autopilot/confirm", Some(json!({})))
        .await;
    assert_eq!(status, 200);
    assert_eq!(modes["confirmed"], true);
    assert_eq!(modes["effective_default"], "full");
}

#[tokio::test]
async fn an_answer_to_a_merge_refuses_what_it_should_before_the_core_acts() {
    let app = serve("answers", true, false).await;
    let (task, _) = seed_task(&app.core, "answers");
    let repo = app.dir.join("not-a-repo");
    app.core
        .store
        .add_crew_merge(&merge_record(
            &task,
            &repo.to_string_lossy(),
            "main",
            "plain",
        ))
        .unwrap();
    let base = format!("/api/crew/autopilot/review/{task}");
    let seen = "b".repeat(40);
    // Unknown task, bad ids and commits, stale commit.
    let (status, _) = app
        .call(
            "POST",
            "/api/crew/autopilot/review/other-task/looks-good",
            Some(json!({ "merge_commit": seen })),
        )
        .await;
    assert_eq!(status, 404);
    let (status, _) = app
        .call(
            "POST",
            &format!("{base}/looks-good"),
            Some(json!({ "merge_commit": "zz" })),
        )
        .await;
    assert_eq!(status, 400);
    let (status, body) = app
        .call(
            "POST",
            &format!("{base}/looks-good"),
            Some(json!({ "merge_commit": "d".repeat(40) })),
        )
        .await;
    assert_eq!(status, 400);
    assert!(body["message"].as_str().unwrap().contains("changed"));
    let (status, _) = app
        .call("POST", &format!("{base}/looks-good"), Some(json!({})))
        .await;
    assert_eq!(status, 400, "the commit is required");
    // Comment bounds.
    for text in [
        json!(null),
        json!(""),
        json!("   "),
        json!("x".repeat(2001)),
    ] {
        let (status, _) = app
            .call(
                "POST",
                &format!("{base}/comment"),
                Some(json!({ "merge_commit": seen, "text": text })),
            )
            .await;
        assert_eq!(status, 400);
    }
    // A secret in a comment is redacted before it is kept.
    let secret_label = format!("ghp_{}", "a1".repeat(19));
    let (status, body) = app
        .call(
            "POST",
            &format!("{base}/comment"),
            Some(json!({ "merge_commit": seen, "text": format!("rotate {secret_label} now") })),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["review_state"], "commented");
    let stored = app.core.store.crew_merge(&task).unwrap().unwrap();
    assert!(
        stored
            .needs_person
            .as_deref()
            .unwrap()
            .contains("merge lead")
    );
    assert!(!stored.comment.unwrap().contains(&secret_label));
    // A short prefix of the commit the person saw is enough; the answer is recorded.
    let (status, _) = app
        .call(
            "POST",
            &format!("{base}/looks-good"),
            Some(json!({ "merge_commit": &seen[..12] })),
        )
        .await;
    assert_eq!(status, 400, "a prefix is not the commit the person saw");
    let (status, body) = app
        .call(
            "POST",
            &format!("{base}/looks-good"),
            Some(json!({ "merge_commit": seen })),
        )
        .await;
    assert_eq!(
        (status, body["review_state"].as_str()),
        (200, Some("looks_good"))
    );
    // Wrong method.
    let (status, _) = app.call("GET", &format!("{base}/revert"), None).await;
    assert_eq!(status, 405);
}

#[cfg(unix)]
#[tokio::test]
async fn a_revert_is_refused_by_the_core_when_the_branch_is_checked_out_and_when_it_is_done() {
    let app = serve("revert", true, false).await;
    let (task, _) = seed_task(&app.core, "revert");
    let repo = app.dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| fixtures::git(&repo, args);
    git(&["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    let branch = git(&["rev-parse", "--abbrev-ref", "HEAD"]);
    let tip = git(&["rev-parse", "HEAD"]);
    let mut record = merge_record(&task, &repo.to_string_lossy(), &branch, "plain");
    record.merge_commit = tip.clone();
    app.core.store.add_crew_merge(&record).unwrap();
    let path = format!("/api/crew/autopilot/review/{task}/revert");
    let body = json!({ "merge_commit": tip });
    let (status, answer) = app.call("POST", &path, Some(body.clone())).await;
    assert_eq!(status, 400, "the branch is checked out");
    assert!(answer["message"].as_str().unwrap().contains("checked out"));
    assert_eq!(git(&["rev-parse", "HEAD"]), tip, "nothing moved");
    let stored = app.core.store.crew_merge(&task).unwrap().unwrap();
    assert_eq!(stored.review_state, "waiting");
    // The check a person reads first lists the later merges.
    let (status, check) = app
        .call(
            "GET",
            &format!("/api/crew/autopilot/review/{task}/revert-check"),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(check["already_reverted"], false);
    assert!(check["later_merges"].as_array().unwrap().is_empty());
    // A merge that was reverted cannot be reverted again.
    app.core
        .store
        .set_merge_reverted(&task, &"e".repeat(40))
        .unwrap();
    let (status, answer) = app.call("POST", &path, Some(body)).await;
    assert_eq!(status, 400);
    assert!(answer["message"].as_str().unwrap().contains("already"));
}

/// A repository whose `main` holds a real merge commit and is not checked out, with the merge stored for `task`. Returns the
/// merge commit. Nothing here reads the clock or the host's temp folder beyond the app's own directory.
#[cfg(unix)]
fn revertable_merge(app: &Served, task: &str, folder: &str) -> String {
    let repo = app.dir.join(folder);
    let git = |args: &[&str]| fixtures::git(&repo, args);
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    let before = git(&["rev-parse", "HEAD"]);
    git(&["checkout", "-q", "-b", "side"]);
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "side work"]);
    git(&["checkout", "-q", "main"]);
    git(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
    let merge = git(&["rev-parse", "HEAD"]);
    // The crew never moves a checked-out branch: leave `main` and let the HEAD point at a detached commit.
    git(&["checkout", "-q", "--detach", "side"]);
    let mut record = merge_record(task, &repo.to_string_lossy(), "main", "plain");
    record.before_commit = before;
    record.merge_commit = merge.clone();
    app.core.store.add_crew_merge(&record).unwrap();
    merge
}

#[cfg(unix)]
#[tokio::test]
async fn a_revert_reason_is_bounded_and_belongs_to_a_revert_only() {
    let app = serve("reason-bounds", true, false).await;
    let (task, _) = seed_task(&app.core, "reason-bounds");
    let merge = revertable_merge(&app, &task, "repo-bounds");
    let path = format!("/api/crew/autopilot/review/{task}/revert");
    for reason in [json!(""), json!("   "), json!("x".repeat(2001)), json!(7)] {
        let (status, _) = app
            .call(
                "POST",
                &path,
                Some(json!({ "merge_commit": merge, "reason": reason })),
            )
            .await;
        assert_eq!(status, 400, "reason {reason}");
    }
    let stored = app.core.store.crew_merge(&task).unwrap().unwrap();
    assert_eq!(
        stored.review_state, "waiting",
        "a refused reason reverts nothing"
    );
    let (status, _) = app
        .call(
            "POST",
            &format!("/api/crew/autopilot/review/{task}/looks-good"),
            Some(json!({ "merge_commit": merge, "reason": "no" })),
        )
        .await;
    assert_eq!(status, 400, "only a revert takes a reason");
    // The longest reason is accepted at its bound, after trimming.
    let (status, answer) = app
        .call(
            "POST",
            &path,
            Some(json!({ "merge_commit": merge, "reason": format!("  {}  ", "y".repeat(2000)) })),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["reason"].as_str().unwrap().len(), 2000);
}

#[cfg(unix)]
#[tokio::test]
async fn a_revert_keeps_its_reason_scrubbed_and_reads_it_back() {
    let app = serve("reason-kept", true, false).await;
    let (task, _) = seed_task(&app.core, "reason-kept");
    let merge = revertable_merge(&app, &task, "repo-kept");
    let secret_label = format!("ghp_{}", "c3".repeat(19));
    let (status, answer) = app
        .call(
            "POST",
            &format!("/api/crew/autopilot/review/{task}/revert"),
            Some(json!({
                "merge_commit": merge,
                "reason": format!("  login broke, token {secret_label}  ")
            })),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["review_state"], "reverted");
    assert!(answer["revert_commit"].as_str().is_some());
    let reason = answer["reason"].as_str().unwrap().to_owned();
    assert!(reason.starts_with("login broke"), "{reason}");
    assert!(!reason.contains(&secret_label), "{reason}");
    // The merge record's read that exposes the revert carries the same reason.
    let (status, watch) = app.call("GET", "/api/crew/autopilot/watch", None).await;
    assert_eq!(status, 200);
    let row = watch["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["task_id"] == task.as_str())
        .unwrap();
    assert_eq!(row["reverted_reason"], reason.as_str());
    assert!(!watch.to_string().contains(&secret_label));
    let stored = app.core.store.crew_merge(&task).unwrap().unwrap();
    assert_eq!(stored.reverted_reason.as_deref(), Some(reason.as_str()));
}

#[cfg(unix)]
#[tokio::test]
async fn a_revert_without_a_reason_answers_and_reads_none() {
    let app = serve("reason-none", true, false).await;
    let (task, _) = seed_task(&app.core, "reason-none");
    let merge = revertable_merge(&app, &task, "repo-none");
    let (status, answer) = app
        .call(
            "POST",
            &format!("/api/crew/autopilot/review/{task}/revert"),
            Some(json!({ "merge_commit": merge })),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    assert!(answer.as_object().unwrap().contains_key("reason"));
    assert!(answer["reason"].is_null());
    let (_, watch) = app.call("GET", "/api/crew/autopilot/watch", None).await;
    let row = &watch["rows"][0];
    assert!(row.as_object().unwrap().contains_key("reverted_reason"));
    assert!(row["reverted_reason"].is_null());
}

#[tokio::test]
async fn the_revert_estimate_is_null_while_the_core_stores_nothing_about_a_revert_cost() {
    let app = serve("estimate", true, false).await;
    let (task, _) = seed_task(&app.core, "estimate");
    let repo = app.dir.join("repo-estimate");
    app.core
        .store
        .add_crew_merge(&merge_record(
            &task,
            &repo.to_string_lossy(),
            "main",
            "plain",
        ))
        .unwrap();
    let (status, check) = app
        .call(
            "GET",
            &format!("/api/crew/autopilot/review/{task}/revert-check"),
            None,
        )
        .await;
    assert_eq!(status, 200);
    let fields = check.as_object().unwrap();
    assert!(
        fields.contains_key("revert_estimate"),
        "the field is always sent"
    );
    assert!(fields["revert_estimate"].is_null());
}

/// Four merges on `main`, each a real `--no-ff` merge in order, with `main` left unchecked out. Merge 1 changes `a`; 2 changes `b`
/// (nothing in common with 1); 3 changes `a` and `c` (overlaps 1); 4 changes `c` (overlaps 3 only, so it depends on 1 through 3).
/// Returns each merge's task and commit.
#[cfg(unix)]
fn four_merges(app: &Served, label: &str) -> (std::path::PathBuf, Vec<(String, String)>) {
    let repo = app.dir.join(format!("repo-{label}"));
    let git = |args: &[&str]| fixtures::git(&repo, args);
    git(&["init", "-q", "-b", "main"]);
    for name in ["a", "b", "c"] {
        std::fs::write(repo.join(format!("{name}.txt")), "base\n").unwrap();
    }
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    let plan: [&[&str]; 4] = [&["a"], &["b"], &["a", "c"], &["c"]];
    let mut made = Vec::new();
    for (n, files) in plan.iter().enumerate() {
        let before = git(&["rev-parse", "main"]);
        git(&["checkout", "-q", "-b", &format!("side-{n}")]);
        for name in *files {
            std::fs::write(repo.join(format!("{name}.txt")), format!("change {n}\n")).unwrap();
        }
        git(&["add", "."]);
        git(&["commit", "-q", "-m", &format!("side {n}")]);
        git(&["checkout", "-q", "main"]);
        git(&[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            &format!("merge {n}"),
            &format!("side-{n}"),
        ]);
        let merge = git(&["rev-parse", "main"]);
        let (task, _) = seed_task(&app.core, &format!("{label}-{n}"));
        let mut record = merge_record(&task, &repo.to_string_lossy(), "main", "plain");
        record.before_commit = before;
        record.merge_commit = merge.clone();
        app.core.store.add_crew_merge(&record).unwrap();
        made.push((task, merge));
    }
    git(&["checkout", "-q", "--detach", "side-0"]);
    (repo, made)
}

#[cfg(unix)]
fn revert_path(task: &str) -> String {
    format!("/api/crew/autopilot/review/{task}/revert")
}

#[cfg(unix)]
#[tokio::test]
async fn the_revert_check_flags_the_later_merges_that_share_files() {
    let app = serve("depends-check", true, false).await;
    let (_, merges) = four_merges(&app, "dc");
    let (status, check) = app
        .call("GET", &format!("{}-check", revert_path(&merges[0].0)), None)
        .await;
    assert_eq!(status, 200, "{check}");
    let later: Vec<(String, bool)> = check["later_merges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["task_id"].as_str().unwrap().to_owned(),
                m["depends"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        later,
        vec![
            (merges[1].0.clone(), false),
            (merges[2].0.clone(), true),
            (merges[3].0.clone(), false),
        ]
    );
    // Merge 2 shares nothing with the merges after it.
    let (_, check) = app
        .call("GET", &format!("{}-check", revert_path(&merges[1].0)), None)
        .await;
    assert!(
        check["later_merges"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["depends"] == false)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn reverting_alone_is_refused_while_a_later_merge_shares_its_files() {
    let app = serve("depends-alone-refused", true, false).await;
    let (repo, merges) = four_merges(&app, "ar");
    let tip = fixtures::git(&repo, &["rev-parse", "main"]);
    for scope in [None, Some("alone")] {
        let mut body = json!({ "merge_commit": merges[0].1 });
        if let Some(scope) = scope {
            body["scope"] = json!(scope);
        }
        let (status, answer) = app
            .call("POST", &revert_path(&merges[0].0), Some(body))
            .await;
        assert_eq!(status, 400, "{answer}");
        let message = answer["message"].as_str().unwrap();
        assert!(message.contains("1 later merge"), "{message}");
        assert!(message.contains("depend"), "{message}");
    }
    assert_eq!(
        fixtures::git(&repo, &["rev-parse", "main"]),
        tip,
        "nothing moved"
    );
    for (task, _) in &merges {
        let stored = app.core.store.crew_merge(task).unwrap().unwrap();
        assert_eq!(stored.review_state, "waiting");
    }
    // Only a revert takes a scope, and only the two named ones.
    let (status, _) = app
        .call(
            "POST",
            &format!("/api/crew/autopilot/review/{}/looks-good", merges[0].0),
            Some(json!({ "merge_commit": merges[0].1, "scope": "alone" })),
        )
        .await;
    assert_eq!(status, 400);
    let (status, _) = app
        .call(
            "POST",
            &revert_path(&merges[0].0),
            Some(json!({ "merge_commit": merges[0].1, "scope": "everything" })),
        )
        .await;
    assert_eq!(status, 400);
}

#[cfg(unix)]
#[tokio::test]
async fn reverting_alone_is_allowed_when_no_later_merge_shares_its_files() {
    let app = serve("depends-alone-ok", true, false).await;
    let (repo, merges) = four_merges(&app, "ao");
    let (status, answer) = app
        .call(
            "POST",
            &revert_path(&merges[1].0),
            Some(json!({ "merge_commit": merges[1].1, "scope": "alone" })),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    let made = fixtures::git(&repo, &["rev-parse", "main"]);
    assert_eq!(answer["revert_commit"], made.as_str());
    assert_eq!(answer["revert_commits"], json!([made]));
}

#[cfg(unix)]
#[tokio::test]
async fn reverting_with_later_takes_the_dependent_chain_newest_first_and_leaves_the_rest() {
    let app = serve("depends-with-later", true, false).await;
    let (repo, merges) = four_merges(&app, "wl");
    let (status, answer) = app
        .call(
            "POST",
            &revert_path(&merges[0].0),
            Some(json!({ "merge_commit": merges[0].1, "scope": "with_later", "reason": "bad chain" })),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    let commits: Vec<String> = answer["revert_commits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(commits.len(), 3, "merges 4, 3 and 1");
    let git = |args: &[&str]| fixtures::git(&repo, args);
    assert_eq!(git(&["rev-parse", "main"]), commits[2]);
    assert_eq!(git(&["rev-parse", "main~1"]), commits[1]);
    assert_eq!(git(&["rev-parse", "main~2"]), commits[0]);
    assert_eq!(answer["revert_commit"], commits[2].as_str());
    assert_eq!(answer["review_state"], "reverted");
    let state = |n: usize| app.core.store.crew_merge(&merges[n].0).unwrap().unwrap();
    for n in [0, 2, 3] {
        assert_eq!(state(n).review_state, "reverted", "merge {n}");
        assert_eq!(state(n).reverted_reason.as_deref(), Some("bad chain"));
    }
    assert_eq!(
        state(3).reverted_commit.as_deref(),
        Some(commits[0].as_str())
    );
    assert_eq!(
        state(2).reverted_commit.as_deref(),
        Some(commits[1].as_str())
    );
    assert_eq!(
        state(0).reverted_commit.as_deref(),
        Some(commits[2].as_str())
    );
    assert_eq!(
        state(1).review_state,
        "waiting",
        "the independent merge stays"
    );
    assert_eq!(
        git(&["show", "main:b.txt"]),
        "change 1",
        "its change is still in"
    );
    assert_eq!(git(&["show", "main:a.txt"]), "base");
    assert_eq!(git(&["show", "main:c.txt"]), "base");
}

#[tokio::test]
async fn no_response_holds_a_secret_or_the_answer_key() {
    let app = serve("leaks", true, false).await;
    let (task, key_text) = seed_task(&app.core, "leaks");
    let secret_label = format!("ghp_{}", "b2".repeat(19));
    let text = format!("ran {key_text} with {secret_label}");
    let repo = app.dir.join("repo-leaks");
    app.core
        .store
        .add_crew_merge(&merge_record(&task, &repo.to_string_lossy(), "main", &text))
        .unwrap();
    app.core
        .store
        .add_merge_entry(&fixtures::merge_entry(
            &task,
            &repo.to_string_lossy(),
            &text,
        ))
        .unwrap();
    // Even a ledger row stored before the scrub existed is cleaned on the way out.
    app.core
        .store
        .add_crew_autopilot_event(
            &task,
            "crew-1",
            "denied",
            &json!({ "decided_by": "hard_rule", "rule": "N7", "action": { "kind": "command", "target": text, "paths": [text] } }),
        )
        .unwrap();
    let key_id = app.core.store.crew_answer_key(&task).unwrap().unwrap().id;
    for path in [
        format!("/api/crew/autopilot/risk/{task}"),
        "/api/crew/autopilot/review".to_owned(),
        "/api/crew/autopilot/merge-queue".to_owned(),
        "/api/crew/autopilot/watch".to_owned(),
        "/api/crew/autopilot/digest".to_owned(),
        "/api/crew/approvals".to_owned(),
        "/api/crew/stops".to_owned(),
        "/api/crew/trust".to_owned(),
    ] {
        let (status, body) = app.call("GET", &path, None).await;
        assert_eq!(status, 200, "{path}");
        let text = body.to_string();
        assert!(!text.contains(&key_text), "{path} holds the key's check");
        assert!(!text.contains(key_id.as_str()), "{path} holds the key's id");
        assert!(
            !text.contains(&secret_label),
            "{path} holds the secret label"
        );
    }
    let (_, log) = app.call("GET", "/api/crew/approvals", None).await;
    assert_eq!(log["total"], 1);
    assert_eq!(log["rows"][0]["rule"], "N7");
}

#[tokio::test]
async fn the_review_queue_and_the_log_page() {
    let app = serve("pages", true, false).await;
    let (task, _) = seed_task(&app.core, "pages");
    app.core
        .store
        .add_crew_merge(&merge_record(&task, "/nowhere", "main", "plain"))
        .unwrap();
    for n in 0..5 {
        app.core
            .store
            .add_crew_autopilot_event(
                &task,
                "crew-1",
                "denied",
                &json!({ "decided_by": "hard_rule", "n": n }),
            )
            .unwrap();
    }
    let (_, queue) = app
        .call("GET", "/api/crew/autopilot/review?limit=1", None)
        .await;
    assert_eq!(queue["items"].as_array().unwrap().len(), 1);
    assert_eq!(queue["total"], 1);
    assert!(queue["next_offset"].is_null());
    // No background run waits, and the field is still served: the join is read-only and additive.
    assert_eq!(queue["background_runs"], json!([]));
    // KC3: what waits elsewhere is the one needs-you field; nothing waits for this person here, and the field is served.
    assert_eq!(queue["waiting_elsewhere"], json!([]));
    let (_, first) = app.call("GET", "/api/crew/approvals?limit=2", None).await;
    assert_eq!(first["rows"].as_array().unwrap().len(), 2);
    assert_eq!(first["total"], 5);
    assert_eq!(first["next_offset"], 2);
    let (_, last) = app
        .call("GET", "/api/crew/approvals?limit=2&offset=4", None)
        .await;
    assert_eq!(last["rows"].as_array().unwrap().len(), 1);
    assert!(last["next_offset"].is_null());
    let (_, only) = app
        .call("GET", "/api/crew/approvals?kind=allowed", None)
        .await;
    assert_eq!(only["total"], 0);
    // The trip wire view counts what the ledger holds.
    let (_, wires) = app.call("GET", "/api/crew/stops", None).await;
    assert_eq!(wires["in_a_row_limit"], 3);
    let (_, digest) = app
        .call("GET", "/api/crew/autopilot/digest?hours=720", None)
        .await;
    assert_eq!(digest["merged_count"], 1);
    assert_eq!(digest["waiting_review"], 1);
    assert_eq!(digest["denied"], 5);
    assert_eq!(digest["quiet"], false);
}

#[test]
fn the_wire_types_round_trip_and_carry_no_key_or_secret_field() {
    let modes = wire::AutopilotModes {
        confirmed: true,
        effective_default: wire::AutopilotMode::Full,
        entries: vec![wire::AutopilotModeEntry {
            scope: wire::AutopilotScopeKind::Crew,
            id: Some("crew-1".into()),
            mode: wire::AutopilotMode::Off,
            updated_at: "2026-11-12T10:00:00Z".into(),
        }],
        truncated: false,
    };
    let text = serde_json::to_string(&modes).unwrap();
    assert!(text.contains("\"effective_default\":\"full\""));
    assert!(text.contains("\"scope\":\"crew\""));
    assert_eq!(
        serde_json::from_str::<wire::AutopilotModes>(&text).unwrap(),
        modes
    );
    let change: wire::AutopilotModeChange =
        serde_json::from_value(json!({ "scope": "default", "mode": "on" })).unwrap();
    assert_eq!(change.id, None);
    let unknown =
        serde_json::from_value::<wire::AutopilotModeChange>(json!({ "scope": "x", "mode": "on" }))
            .unwrap_err()
            .to_string();
    assert!(unknown.contains("unknown variant `x`"), "{unknown}");
    let body: wire::AutopilotAnswerBody =
        serde_json::from_value(json!({ "merge_commit": "abc1234" })).unwrap();
    assert_eq!(body.text, None);
    let row = wire::AutopilotRate {
        merges: 12,
        reverts: 3,
        revert_permille: 250,
        counts: true,
    };
    assert_eq!(
        serde_json::from_value::<wire::AutopilotRate>(serde_json::to_value(&row).unwrap()).unwrap(),
        row
    );
}

/// Everything a comment answer could touch, as one comparable value: the crew's tasks, every merge row, the autopilot ledger
/// of the task and the audit log.
fn written(core: &Core, task: &str) -> String {
    format!(
        "{:?}\n{:?}\n{:?}\n{:?}",
        core.store.crew_work_tasks("crew-1", 100).unwrap(),
        core.store.crew_all_merges().unwrap(),
        core.store.crew_autopilot_events(task).unwrap(),
        core.store.list_audit(None, 1000).unwrap(),
    )
}

#[tokio::test]
async fn a_comment_preview_returns_the_brief_and_writes_nothing() {
    let app = serve("comment-preview", true, false).await;
    let (task, _) = seed_task(&app.core, "preview");
    app.core
        .store
        .add_crew_merge(&merge_record(&task, "/nowhere", "main", "plain"))
        .unwrap();
    let path = format!("/api/crew/autopilot/review/{task}/comment-preview");
    let seen = "b".repeat(40);
    let before = written(&app.core, &task);
    let secret_label = format!("ghp_{}", "c3".repeat(19));
    let (status, body) = app
        .call(
            "POST",
            &path,
            Some(json!({ "merge_commit": seen, "text": format!("  rotate {secret_label} now  ") })),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let outcome = body["brief"]["outcome"].as_str().unwrap();
    assert!(outcome.contains(&format!("review comment on task {task}")));
    assert!(outcome.contains("rotate "), "{outcome}");
    assert!(!outcome.contains(&secret_label), "a secret is redacted");
    assert_eq!(
        body["brief"]["stop_when"][0],
        "The review comment is addressed within the original task's writable files, or stop for a person."
    );
    assert_eq!(
        body["brief"]["files"],
        json!([{ "path": "src/**", "mode": "write" }]),
        "the original task's scope is kept"
    );
    // The same refusals as the answer, and none of them writes either.
    for (case, want) in [
        (json!({ "merge_commit": seen }), 400),
        (json!({ "merge_commit": seen, "text": "   " }), 400),
        (
            json!({ "merge_commit": seen, "text": "x".repeat(2001) }),
            400,
        ),
        (json!({ "merge_commit": "zz", "text": "hi" }), 400),
        (json!({ "merge_commit": "d".repeat(40), "text": "hi" }), 400),
    ] {
        let (status, body) = app.call("POST", &path, Some(case.clone())).await;
        assert_eq!(status, want, "{case}: {body}");
    }
    let (status, _) = app
        .call(
            "POST",
            "/api/crew/autopilot/review/other-task/comment-preview",
            Some(json!({ "merge_commit": seen, "text": "hi" })),
        )
        .await;
    assert_eq!(status, 404);
    assert_eq!(
        written(&app.core, &task),
        before,
        "no task, merge row, event or audit row was written"
    );
    let stored = app.core.store.crew_merge(&task).unwrap().unwrap();
    assert_eq!(
        (stored.review_state.as_str(), stored.comment.as_deref()),
        ("waiting", None)
    );
    // A reverted merge takes no comment, and the preview says so as the answer does.
    app.core
        .store
        .set_merge_reverted(&task, &"e".repeat(40))
        .unwrap();
    let (status, body) = app
        .call(
            "POST",
            &path,
            Some(json!({ "merge_commit": seen, "text": "hi" })),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    assert!(body["message"].as_str().unwrap().contains("already"));
}

#[tokio::test]
async fn a_reverted_merge_stays_in_the_review_read_with_who_reverted_it() {
    let app = serve("review-reverted", true, false).await;
    let ids: Vec<String> = ["waits", "by-person", "by-crew", "good", "said"]
        .iter()
        .enumerate()
        .map(|(n, label)| {
            let (task, _) = seed_task(&app.core, label);
            let mut record = merge_record(&task, "/nowhere", "main", "plain");
            record.merge_commit = format!("{n:0>40}");
            app.core.store.add_crew_merge(&record).unwrap();
            task
        })
        .collect();
    let [waits, by_person, by_crew, good, said] = &ids[..] else {
        unreachable!()
    };
    let revert_commit = "e".repeat(40);
    app.core
        .store
        .set_merge_reverted_because(by_person, &revert_commit, Some("it broke the build"))
        .unwrap();
    app.core
        .store
        .set_merge_reverted(by_crew, &"f".repeat(40))
        .unwrap();
    app.core
        .store
        .add_crew_autopilot_event(
            by_crew,
            "crew-1",
            "person_told",
            &json!({ "about": "reverted", "revert": "f".repeat(40) }),
        )
        .unwrap();
    app.core
        .store
        .set_merge_review(good, "looks_good", None)
        .unwrap();
    app.core
        .store
        .set_merge_review(said, "commented", Some("fix it"))
        .unwrap();
    let (status, queue) = app.call("GET", "/api/crew/autopilot/review", None).await;
    assert_eq!(status, 200);
    let items = queue["items"].as_array().unwrap();
    let row = |task: &str| items.iter().find(|item| item["task_id"] == task);
    // What waits comes first, the reverted merges stay below it.
    assert_eq!(items[0]["task_id"], waits.as_str());
    assert_eq!(items[0]["review_state"], "pending");
    for field in [
        "reverted_by",
        "reverted_reason",
        "revert_commit",
        "revert_task_id",
    ] {
        assert!(items[0][field].is_null(), "a pending merge has no {field}");
    }
    let person = row(by_person).expect("a reverted merge stays");
    assert_eq!(person["review_state"], "reverted");
    assert_eq!(person["reverted_by"], "person");
    assert_eq!(person["revert_commit"], revert_commit.as_str());
    assert_eq!(person["reverted_reason"], "it broke the build");
    assert!(
        person["revert_task_id"].is_null(),
        "a local revert has no corrective task"
    );
    let crew = row(by_crew).expect("a reverted merge stays");
    assert_eq!(crew["review_state"], "reverted");
    assert_eq!(crew["reverted_by"], "crew");
    assert_eq!(crew["revert_commit"], "f".repeat(40).as_str());
    // The fields the page already reads are as they were, and answered merges are not listed.
    assert_eq!(
        person["merge_commit"],
        app.core
            .store
            .crew_merge(by_person)
            .unwrap()
            .unwrap()
            .merge_commit
            .as_str()
    );
    assert!(row(good).is_none() && row(said).is_none());
    assert_eq!(queue["total"], 3);
    assert_eq!(items.len(), 3);
}
