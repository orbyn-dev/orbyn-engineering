//! M26 watch `run_in_progress` refusal through the real `orbynd` service and confined fake Claude worker:
//! baseline pass -> failing (`started_template`, run stays `running` via `ORBYN_FAKE_HANG_ALL`) -> passing
//! recovery (`action: "none"`) -> second failing check while the first run is still running, which refuses the
//! start with `reason_code: "run_in_progress"` and `reason: "A run of this crew is already running."`, leaves
//! `action: "needs_you"` and `run_id: null` on the change row, and raises the item on `GET /api/crew/needs-you`.
//!
//! Crew workers require macOS confinement; elsewhere the core refuses one before it starts.

#![cfg(any(target_os = "macos", target_os = "linux"))]

use crate::support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, canonical, run_git};

const COMMAND: &str = "sh -c 'test ! -f .watch-broken || { echo boom; exit 1; }'";
const BROKEN_MARKER: &str = ".watch-broken";
const TICK_WAIT: Duration = Duration::from_secs(90);

fn project(dir: &TempDir) -> PathBuf {
    let path = dir.path().join("project");
    std::fs::create_dir_all(&path).unwrap();
    run_git(&path, &["init", "-q", "-b", "main"]);
    run_git(&path, &["config", "user.email", "test@example.com"]);
    run_git(&path, &["config", "user.name", "Test"]);
    run_git(&path, &["config", "commit.gpgsign", "false"]);
    std::fs::write(path.join("base.txt"), "base\n").unwrap();
    run_git(&path, &["add", "."]);
    run_git(&path, &["commit", "-q", "-m", "base"]);
    canonical(&path)
}

async fn put_preferences(service: &Service, values: Value) {
    let mut request = service
        .client
        .put(format!("{}/api/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "values": values }));
    if let Some(key) = &service.person_key {
        request = request.header("x-orbyn-person", key);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    assert_eq!(status, 200, "{text}");
}

async fn poll_watch_state(service: &Service, crew_id: &str, expected_total: u64) -> Value {
    let path = format!("/api/crew/background/{crew_id}/watch/changes?offset=0&limit=20");
    let deadline = tokio::time::Instant::now() + TICK_WAIT;
    loop {
        let changes = service.json(&path).await;
        if changes["total"].as_u64() == Some(expected_total) {
            return changes;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "watch changes did not reach total {expected_total} in time: {changes}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

async fn poll_background_run_running(service: &Service, crew_id: &str, run_id: &str) -> Value {
    let path = format!("/api/crew/background/{crew_id}/runs");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let body = service.json(&path).await;
        if let Some(run) = body["runs"]
            .as_array()
            .and_then(|runs| runs.iter().find(|run| run["id"] == run_id))
            && run["state"] == "running"
        {
            return run.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "background run {run_id} did not report running: {body}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn watch_options(checkout: &Path) -> Options {
    let claude = checkout.parent().unwrap().join("claude");
    std::fs::create_dir_all(&claude).unwrap();
    Options {
        env: vec![
            ("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned()),
            (
                "CLAUDE_CONFIG_DIR".to_owned(),
                claude.to_string_lossy().into_owned(),
            ),
            (
                "ORBYN_CREW_BACKGROUND_WATCH_INTERVAL_SECS".to_owned(),
                "60".to_owned(),
            ),
            ("ORBYN_CREW_WATCH_WINDOW_SECS".to_owned(), "10".to_owned()),
            ("ORBYN_FAKE_HANG_ALL".to_owned(), "1".to_owned()),
            (
                "ORBYN_FAKE_CHECKOUT".to_owned(),
                checkout.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    }
}

#[tokio::test]
async fn watch_second_failure_while_template_run_is_running_records_run_in_progress() {
    if !orbyn_core::host::confine::supports_checkout_confinement() {
        return;
    }
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let checkout = project(&dir);

    // Stage 1: register the trusted project, give fake Claude a worker-tier model (`sonnet`),
    // and create + enable the watch crew before starting the background listener service so the
    // startup pass immediately runs the baseline check.
    let first = Service::start(
        &data,
        Options {
            env: vec![("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned())],
            ..Options::default()
        },
    );
    let project_id = first.project(&checkout, true).await;
    put_preferences(
        &first,
        json!({
            "default_engine": "claude",
            "custom_models": [{ "engine": "claude", "id": "sonnet", "label": "Sonnet" }],
        }),
    )
    .await;
    let (status, crew) = first
        .send(
            "/api/crew/background/create",
            json!({
                "project_id": project_id,
                "name": "Main build",
                "template": "fix_failing_ci",
                "trigger": {
                    "kind": "watch",
                    "command": COMMAND,
                    "every_hours": 1,
                    "on_failing": "template",
                },
                "budget": { "turns": 10, "minutes": 30 },
                "daily": { "runs": 5, "turns": 50 },
                "utc_offset_minutes": 0,
            }),
        )
        .await;
    assert_eq!(status, 200, "{crew}");
    let crew_id = crew["id"].as_str().expect("watch crew id").to_owned();
    let (status, enabled) = first
        .send(&format!("/api/crew/background/{crew_id}/enable"), json!({}))
        .await;
    assert_eq!(status, 200, "{enabled}");
    first.stop().await;

    // Stage 2: start the service with background watch ticks and `ORBYN_FAKE_HANG_ALL=1` so the
    // confined fake Claude worker started on the first failure stays running across recovery and
    // the second failure.
    let service = Service::start(&data, watch_options(&checkout));

    // Pass 0 (startup): baseline passes, raises nothing.
    let baseline = poll_watch_state(&service, &crew_id, 1).await;
    assert_eq!(baseline["changes"][0]["kind"], "baseline", "{baseline}");
    assert_eq!(baseline["changes"][0]["action"], "none", "{baseline}");
    let watch = service
        .json(&format!("/api/crew/background/{crew_id}/watch"))
        .await;
    assert_eq!(watch["baseline_done"], true, "{watch}");
    assert_eq!(watch["state"], "passing", "{watch}");

    // Pass 1 (~60s): command fails -> starts template; worker hangs so the run remains `running`.
    let marker = checkout.join(BROKEN_MARKER);
    std::fs::write(&marker, "broken\n").unwrap();
    let first_fail = poll_watch_state(&service, &crew_id, 2).await;
    let first_change = &first_fail["changes"][0];
    assert_eq!(first_change["kind"], "failing", "{first_fail}");
    assert_eq!(first_change["action"], "started_template", "{first_fail}");
    assert!(first_change["reason_code"].is_null(), "{first_fail}");
    let run_id = first_change["run_id"]
        .as_str()
        .expect("started_template change row carries run_id")
        .to_owned();
    poll_background_run_running(&service, &crew_id, &run_id).await;

    // Pass 2 (~120s): command recovers while the worker is still running -> `passing`, `action: "none"`.
    std::fs::remove_file(&marker).unwrap();
    let recovery = poll_watch_state(&service, &crew_id, 3).await;
    assert_eq!(recovery["changes"][0]["kind"], "passing", "{recovery}");
    assert_eq!(recovery["changes"][0]["action"], "none", "{recovery}");
    poll_background_run_running(&service, &crew_id, &run_id).await;

    // Pass 3 (~180s): command fails a second time while the started run is still `running`.
    std::fs::write(&marker, "broken again\n").unwrap();
    let second_fail = poll_watch_state(&service, &crew_id, 4).await;
    let refused = &second_fail["changes"][0];
    assert_eq!(refused["kind"], "failing", "{second_fail}");
    assert_eq!(refused["action"], "needs_you", "{second_fail}");
    assert_eq!(refused["reason_code"], "run_in_progress", "{second_fail}");
    assert_eq!(
        refused["reason"], "A run of this crew is already running.",
        "{second_fail}"
    );
    assert!(refused["run_id"].is_null(), "{second_fail}");

    // The started template run is still the sole run and still `running`.
    let runs = service
        .json(&format!("/api/crew/background/{crew_id}/runs"))
        .await;
    let run_list = runs["runs"].as_array().expect("background runs list");
    assert_eq!(run_list.len(), 1, "{runs}");
    assert_eq!(run_list[0]["id"], run_id.as_str(), "{runs}");
    assert_eq!(run_list[0]["state"], "running", "{runs}");

    // `GET /api/crew/needs-you` carries the raised watch item.
    let needs_you = service.json("/api/crew/needs-you").await;
    let item = needs_you["items"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|item| item["kind"] == "watch_failing" && item["crew_id"] == crew_id.as_str())
        })
        .unwrap_or_else(|| panic!("expected watch_failing item in needs-you: {needs_you}"));
    assert_eq!(item["id"], crew_id.as_str(), "{item}");
    assert_eq!(item["dismissible"], false, "{item}");
}
