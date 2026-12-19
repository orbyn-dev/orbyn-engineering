//! Settings with project overrides, keybindings, diagnostics and storage cleanup
//! through the real service.

use crate::support;

use std::time::Duration;

use serde_json::{Value, json};
use support::{FAKE, Options, Service, TempDir, run_git, setup};

fn value(views: &Value, key: &str) -> Value {
    views
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["key"] == key)
        .unwrap()
        .clone()
}

async fn put(service: &Service, path: &str, body: Value) -> (u16, Value) {
    let url = format!("{}{path}", service.url);
    let res = service
        .client
        .put(url)
        .bearer_auth(&service.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    (
        res.status().as_u16(),
        res.json().await.unwrap_or(Value::Null),
    )
}

fn fake_engines() -> Options {
    Options {
        env: vec![("ORBYN_CLAUDE_BIN".to_owned(), FAKE.to_owned())],
        ..Options::default()
    }
}

#[tokio::test]
async fn project_values_win_over_global_ones_and_reset_to_them() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, fake_engines(), "claude").await;
    let body = service.json(&format!("/api/threads/{thread}")).await;
    let project = body["project_id"].as_str().unwrap();
    let start = service.json("/api/preferences").await;
    assert_eq!(value(&start, "auto_pull")["source"], "default");
    assert_eq!(
        put(
            &service,
            "/api/preferences",
            json!({ "values": { "branch_name_prefix": "team" } })
        )
        .await
        .0,
        200
    );
    let path = format!("/api/projects/{project}/preferences");
    let (code, views) = put(
        &service,
        &path,
        json!({ "values": { "branch_name_prefix": "mine", "auto_pull": true } }),
    )
    .await;
    assert_eq!(code, 200, "{views}");
    assert_eq!(value(&views, "branch_name_prefix")["value"], "mine");
    assert_eq!(value(&views, "branch_name_prefix")["source"], "project");
    let global = service.json("/api/preferences").await;
    assert_eq!(value(&global, "branch_name_prefix")["value"], "team");
    let (_, views) = put(
        &service,
        &path,
        json!({ "values": { "branch_name_prefix": null } }),
    )
    .await;
    assert_eq!(value(&views, "branch_name_prefix")["source"], "global");
    for (target, values) in [
        ("/api/preferences", json!({ "nope": 1 })),
        ("/api/preferences", json!({ "auto_pull": "yes" })),
        (path.as_str(), json!({ "observability": {} })),
    ] {
        let (code, _) = put(&service, target, json!({ "values": values })).await;
        assert_eq!(code, 400, "{values}");
    }
    let bad = json!({ "values": { "default_theme": "dark", "worktree_submodules": "bad" } });
    assert_eq!(put(&service, "/api/preferences", bad).await.0, 400);
    let after = service.json("/api/preferences").await;
    assert_eq!(
        value(&after, "default_theme")["source"],
        "default",
        "all or none"
    );
    service.stop().await;
}

#[tokio::test]
async fn preference_maps_roll_back_global_writes_after_a_database_failure() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let (code, start) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "auto_pull": false, "default_model": "initial", "branch_name_prefix": "keep" } }),
    )
    .await;
    assert_eq!(code, 200, "{start}");
    let db = rusqlite::Connection::open(dir.path().join("data/orbyn.sqlite3")).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_later_global_preference BEFORE INSERT ON settings
         WHEN NEW.key = 'pref:default_model'
         BEGIN SELECT RAISE(ABORT, 'fixture rejects the later preference'); END;",
    )
    .unwrap();
    let change = json!({ "values": { "auto_pull": true, "default_model": "changed" } });
    let (code, error) = put(&service, "/api/preferences", change.clone()).await;
    assert_eq!(code, 500, "{error}");
    let after = service.json("/api/preferences").await;
    for k in ["auto_pull", "default_model", "branch_name_prefix"] {
        assert_eq!(value(&after, k), value(&start, k), "rollback {k}");
    }
    db.execute_batch("DROP TRIGGER fail_later_global_preference;")
        .unwrap();
    let (code, retried) = put(&service, "/api/preferences", change).await;
    assert_eq!(code, 200, "{retried}");
    assert_eq!(value(&retried, "auto_pull")["value"], true);
    assert_eq!(value(&retried, "default_model")["value"], "changed");
    let clear = json!({ "values": { "auto_pull": null, "default_model": null } });
    let (code, reset) = put(&service, "/api/preferences", clear).await;
    assert_eq!(code, 200, "{reset}");
    assert_eq!(value(&reset, "auto_pull")["source"], "default");
    assert_eq!(value(&reset, "default_model")["source"], "default");
    assert_eq!(value(&reset, "branch_name_prefix")["value"], "keep");
    drop(db);
    service.stop().await;
}

#[tokio::test]
async fn preference_maps_roll_back_project_resets_after_a_database_failure() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let body = service.json(&format!("/api/threads/{thread}")).await;
    let project = body["project_id"].as_str().unwrap();
    let path = format!("/api/projects/{project}/preferences");
    let (code, global) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "auto_pull": false, "default_model": "global" } }),
    )
    .await;
    assert_eq!(code, 200, "{global}");
    let (code, start) = put(
        &service,
        &path,
        json!({ "values": { "auto_pull": true, "default_model": "project", "branch_name_prefix": "keep" } }),
    )
    .await;
    assert_eq!(code, 200, "{start}");
    let db = rusqlite::Connection::open(dir.path().join("data/orbyn.sqlite3")).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_later_project_reset BEFORE DELETE ON project_preferences
         WHEN OLD.key = 'default_model'
         BEGIN SELECT RAISE(ABORT, 'fixture rejects the later reset'); END;",
    )
    .unwrap();
    let change = json!({ "values": { "auto_pull": null, "default_model": null } });
    let (code, error) = put(&service, &path, change.clone()).await;
    assert_eq!(code, 500, "{error}");
    let read = format!("/api/preferences?project_id={project}");
    let after = service.json(&read).await;
    assert_eq!(
        value(&after, "auto_pull"),
        value(&start, "auto_pull"),
        "the earlier reset must roll back"
    );
    assert_eq!(
        value(&after, "default_model"),
        value(&start, "default_model")
    );
    assert_eq!(service.json("/api/preferences").await, global);
    db.execute_batch("DROP TRIGGER fail_later_project_reset;")
        .unwrap();
    let (code, retried) = put(&service, &path, change.clone()).await;
    assert_eq!(code, 200, "{retried}");
    assert_eq!(value(&retried, "auto_pull")["source"], "global");
    assert_eq!(value(&retried, "default_model")["value"], "global");
    assert_eq!(value(&retried, "branch_name_prefix")["value"], "keep");
    let (code, repeated) = put(&service, &path, change).await;
    assert_eq!(code, 200, "{repeated}");
    assert_eq!(repeated, retried, "retrying a reset stays safe");
    drop(db);
    service.stop().await;
}

#[tokio::test]
async fn a_project_can_turn_an_engine_off_and_models_can_be_added_or_hidden() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, fake_engines(), "claude").await;
    let project = service.json(&format!("/api/threads/{thread}")).await["project_id"]
        .as_str()
        .unwrap()
        .to_owned();
    put(
        &service,
        &format!("/api/projects/{project}/preferences"),
        json!({ "values": { "disabled_engines": ["claude"] } }),
    )
    .await;
    let (code, _) = service
        .send(
            "/api/threads",
            json!({ "project_id": project, "engine": "claude", "model": null, "title": null,
                    "worktree": null, "skill_profile": null }),
        )
        .await;
    assert_eq!(code, 400);
    put(
        &service,
        "/api/preferences",
        json!({ "values": {
            "custom_models": [{ "engine": "claude", "id": "claude-x", "label": "X" }],
            "hidden_models": ["claude:haiku"],
            "model_order": ["claude:claude-x"],
        }}),
    )
    .await;
    let models = service.json("/api/engines/claude/models").await;
    assert_eq!(models["models"][0]["id"], "claude-x");
    assert_eq!(models["models"][0]["custom"], true);
    let listed = models["models"].as_array().unwrap();
    assert!(listed.iter().all(|model| model["id"] != "haiku"));
    let all = service
        .json("/api/engines/claude/models?include_hidden=true")
        .await;
    let everything = all["models"].as_array().unwrap();
    assert!(everything.iter().any(|model| model["id"] == "haiku"));
    service.stop().await;
}

#[tokio::test]
async fn keybindings_merge_the_file_and_survive_a_bad_entry() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, fake_engines(), "claude").await;
    let start = service.json("/api/keybindings").await;
    assert!(start["conflicts"].as_array().unwrap().is_empty());
    let (code, view) = service
        .send(
            "/api/keybindings",
            json!({ "key": "mod+y", "command": "sidebar.toggle" }),
        )
        .await;
    assert_eq!(code, 200, "{view}");
    let rules = view["rules"].as_array().unwrap();
    assert!(rules.iter().any(|rule| rule["key"] == "mod+y"));
    assert!(!rules.iter().any(|rule| rule["key"] == "mod+b"));
    let path = view["path"].as_str().unwrap();
    std::fs::write(
        path,
        "[ // hand edit\n{ \"key\": \"mod+y\", \"command\": \"sidebar.toggle\" },\n{ \"key\": \"\" },\n]",
    )
    .unwrap();
    let view = service.json("/api/keybindings").await;
    assert_eq!(view["issues"].as_array().unwrap().len(), 1);
    let rules = view["rules"].as_array().unwrap();
    assert!(rules.iter().any(|rule| rule["key"] == "mod+y"));
    service.stop().await;
}

#[tokio::test]
async fn a_removal_rule_posted_to_keybindings_takes_a_default_out_and_persists() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, fake_engines(), "claude").await;
    let start = service.json("/api/keybindings").await;
    let target = start["rules"][0].clone();
    let (key, command) = (
        target["key"].as_str().unwrap().to_owned(),
        target["command"].as_str().unwrap().to_owned(),
    );
    assert_eq!(target["custom"], false, "the first rule is a built-in");
    let (code, view) = service
        .send(
            "/api/keybindings",
            json!({ "key": key, "command": command, "when": target["when"], "remove": true }),
        )
        .await;
    assert_eq!(code, 200, "{view}");
    let listed = |view: &Value| {
        view["rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|rule| rule["key"] == key.as_str() && rule["command"] == command.as_str())
    };
    assert!(
        !listed(&view),
        "the returned view drops the removed default"
    );
    assert!(!listed(&service.json("/api/keybindings").await));
    let written = std::fs::read_to_string(view["path"].as_str().unwrap()).unwrap();
    assert!(
        written.contains(&key) && written.contains("remove"),
        "{written}"
    );
    let bare = service
        .client
        .post(format!("{}/api/keybindings", service.url))
        .json(&json!({ "key": key, "command": command, "remove": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(bare.status().as_u16(), 401);
    service.stop().await;
}

async fn next_ms() {
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    };
    let prev = now();
    support::poll_until(Duration::from_secs(1), || {
        std::future::ready((now() > prev).then_some(()))
    })
    .await;
}

#[tokio::test]
async fn repair_is_refused_while_a_run_is_active_and_runs_after_it_ends() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, fake_engines(), "claude").await;
    let run = service.admit(&thread, "[hang]").await;
    support::poll_until(Duration::from_secs(5), || async {
        (service.json("/api/diagnostics").await["active_runs"] == 1).then_some(())
    })
    .await
    .expect("active run did not register");
    let (code, body) = service.send("/api/diagnostics/repair", json!({})).await;
    assert_eq!(code, 409, "{body}");
    assert_eq!(body["code"], "runs_active");
    service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    service.finished(&thread).await;
    assert_eq!(service.json("/api/diagnostics").await["active_runs"], 0);
    let (code, _) = service.send("/api/diagnostics/repair", json!({})).await;
    assert_eq!(code, 204);
    service.stop().await;
}

#[tokio::test]
async fn diagnostics_cleanup_and_the_otlp_check_report_what_happened() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, fake_engines(), "claude").await;
    let found = service.json("/api/diagnostics").await;
    assert_eq!(found["active_runs"], 0);
    assert_eq!(found["database"]["repair_suggested"], false);
    assert!(found["database"]["bytes"].as_u64().unwrap() > 0);
    let (code, _) = service.send("/api/diagnostics/repair", json!({})).await;
    assert_eq!(code, 204);
    let (_, closed) = service
        .send(
            "/api/diagnostics/otlp",
            json!({ "url": "http://127.0.0.1:9/v1/traces" }),
        )
        .await;
    assert_eq!(closed["ok"], false);
    let (_, bad) = service
        .send(
            "/api/diagnostics/otlp",
            json!({ "url": "file:///etc/passwd" }),
        )
        .await;
    assert_eq!(bad["ok"], false);
    let logs = dir.path().join("data/logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join("old.log"), "x").unwrap();
    put(
        &service,
        "/api/preferences",
        json!({ "values": { "storage_cleanup": { "logs_after_days": 0 } } }),
    )
    .await;
    let (code, dry) = service
        .send("/api/storage/cleanup?dry_run=true", json!({}))
        .await;
    assert_eq!(code, 200, "{dry}");
    assert_eq!(dry["entries"][0]["kind"], "log");
    assert_eq!(dry["entries"][0]["removed"], false);
    assert!(logs.join("old.log").exists(), "a dry run changes nothing");
    let (_, real) = service.send("/api/storage/cleanup", json!({})).await;
    assert_eq!(real["entries"][0]["removed"], true);
    assert!(!logs.join("old.log").exists());
    let report = service.json("/api/storage/cleanup").await;
    assert_eq!(report["dry_run"], false);
    let _ = thread;
    service.stop().await;
}

#[tokio::test]
async fn worktrees_follow_the_prefix_the_chosen_base_and_a_settled_one_is_cleaned() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, fake_engines(), "claude").await;
    let body = service.json(&format!("/api/threads/{thread}")).await;
    let project = body["project_id"].as_str().unwrap().to_owned();
    let cwd = std::path::PathBuf::from(body["cwd"].as_str().unwrap());
    run_git(&cwd, &["config", "user.email", "t@example.com"]);
    run_git(&cwd, &["config", "user.name", "T"]);
    std::fs::write(cwd.join("a.txt"), "one").unwrap();
    run_git(&cwd, &["add", "."]);
    run_git(&cwd, &["commit", "-q", "-m", "one"]);
    run_git(&cwd, &["branch", "older"]);
    std::fs::write(cwd.join("b.txt"), "two").unwrap();
    run_git(&cwd, &["add", "."]);
    run_git(&cwd, &["commit", "-q", "-m", "two"]);
    put(
        &service,
        &format!("/api/projects/{project}/preferences"),
        json!({ "values": { "branch_name_prefix": "wip" } }),
    )
    .await;
    let (code, made) = service
        .send(
            "/api/threads",
            json!({ "project_id": project, "engine": "claude", "model": null, "title": null,
                    "worktree": "topic", "skill_profile": null, "base_branch": "older" }),
        )
        .await;
    assert_eq!(code, 201, "{made}");
    assert_eq!(made["worktree"]["branch"], "wip/topic");
    let path = std::path::PathBuf::from(made["cwd"].as_str().unwrap());
    assert!(path.join("a.txt").exists());
    assert!(
        !path.join("b.txt").exists(),
        "it started from the chosen base"
    );
    let id = made["id"].as_str().unwrap();
    assert_eq!(service.patch(id, json!({ "settled": true })).await.0, 200);
    put(
        &service,
        "/api/preferences",
        json!({ "values": { "storage_cleanup": { "worktree_settled_after_days": 0 } } }),
    )
    .await;
    std::fs::write(path.join("unsaved.txt"), "keep").unwrap();
    let held = service.json("/api/storage/cleanup/preview").await;
    assert_eq!(held["count"], 0, "{held}");
    assert_eq!(held["groups"][0]["kind"], "worktree");
    assert_eq!(
        held["groups"][0]["held"], 1,
        "uncommitted work is held back"
    );
    let (_, kept) = service.send("/api/storage/cleanup", json!({})).await;
    assert_eq!(kept["entries"][0]["removed"], false, "{kept}");
    assert!(
        path.join("unsaved.txt").exists(),
        "Git keeps uncommitted work"
    );
    std::fs::remove_file(path.join("unsaved.txt")).unwrap();
    let ready = service.json("/api/storage/cleanup/preview").await;
    assert_eq!(ready["groups"][0]["count"], 1, "{ready}");
    assert!(ready["bytes"].as_u64().unwrap() > 0, "{ready}");
    assert!(path.exists(), "a preview removes nothing");
    let (_, gone) = service.send("/api/storage/cleanup", json!({})).await;
    assert_eq!(gone["entries"][0]["removed"], true, "{gone}");
    assert!(!path.exists());
    service.stop().await;
}

#[tokio::test]
async fn offline_mode_makes_no_health_request_and_still_lists_each_provider() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let health = service.json("/api/health/dependencies").await;
    assert_eq!(health["github"]["checked"], false, "{health}");
    assert_eq!(health["github"]["reachable"], false);
    let providers = health["providers"].as_array().unwrap();
    assert!(providers.iter().any(|p| p["engine"] == "codex"), "{health}");
    assert!(
        providers
            .iter()
            .all(|p| p["service"].is_null() || p["service"]["checked"] == false),
        "{health}"
    );
    service.stop().await;
}

#[tokio::test]
async fn the_network_list_names_each_switch_and_reports_it() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let row = |rows: &Value, key: &str| {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|row| row["setting"] == key)
            .unwrap_or_else(|| panic!("no row for {key}"))
            .clone()
    };
    let rows = service.json("/api/network").await;
    assert_eq!(row(&rows, "poll_pull_requests")["enabled"], true);
    assert_eq!(row(&rows, "auto_pull")["enabled"], false, "off by default");
    assert_eq!(
        row(&rows, "observability")["enabled"],
        false,
        "telemetry export is off without an endpoint"
    );
    assert_eq!(row(&rows, "background_update_checks")["enabled"], true);
    assert_eq!(row(&rows, "auto_thread_titles")["enabled"], true);
    assert_eq!(
        row(&rows, "branch_naming_mode")["enabled"],
        false,
        "the custom branch-name call needs custom mode and instructions"
    );
    let (code, _) = put_value(
        &service,
        "/api/preferences",
        json!({ "values": { "branch_naming_mode": "custom", "branch_name_instructions": "Use release/." } }),
    )
    .await;
    assert_eq!(code, 200);
    let rows = service.json("/api/network").await;
    assert_eq!(row(&rows, "branch_naming_mode")["enabled"], true);
    let (code, _) = put_value(
        &service,
        "/api/preferences",
        json!({ "values": { "branch_name_instructions": "" } }),
    )
    .await;
    assert_eq!(code, 200);
    let rows = service.json("/api/network").await;
    assert_eq!(
        row(&rows, "branch_naming_mode")["enabled"],
        false,
        "custom mode without instructions asks no engine"
    );
    let (code, _) = put_value(
        &service,
        "/api/preferences",
        json!({ "values": { "branch_naming_mode": "static", "branch_name_instructions": null, "poll_pull_requests": false, "auto_pull": true } }),
    )
    .await;
    assert_eq!(code, 200);
    let rows = service.json("/api/network").await;
    assert_eq!(row(&rows, "poll_pull_requests")["enabled"], false);
    assert_eq!(row(&rows, "auto_pull")["enabled"], true);
    let settings = service.json("/api/settings").await;
    let mut settings = settings;
    settings["background_update_checks"] = json!(false);
    let (code, _) = put_value(&service, "/api/settings", settings).await;
    assert_eq!(code, 200);
    let rows = service.json("/api/network").await;
    assert_eq!(row(&rows, "background_update_checks")["enabled"], false);
    let (code, _) = put_value(
        &service,
        "/api/preferences",
        json!({ "values": { "observability": { "traces_url": "http://127.0.0.1:4318/v1/traces" } } }),
    )
    .await;
    assert_eq!(code, 200);
    let rows = service.json("/api/network").await;
    assert_eq!(
        row(&rows, "observability")["enabled"],
        true,
        "a traces-only endpoint turns the exporter on"
    );
    assert!(
        rows.as_array()
            .unwrap()
            .iter()
            .any(|row| row["setting"].is_null()),
        "a request made only on demand has no switch"
    );
}

async fn put_value(service: &Service, path: &str, body: Value) -> (u16, Value) {
    let response = service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn concurrent_keybinding_edits_preserve_each_unrelated_command() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let mut edits = tokio::task::JoinSet::new();
    for index in 0..12 {
        let client = service.client.clone();
        let url = format!("{}/api/keybindings", service.url);
        let token = service.token.clone();
        edits.spawn(async move {
            let response = client.post(url).bearer_auth(token).json(&json!({
                "key":format!("ctrl+alt+f{}", index+1), "command":format!("script.fixture-{index}.run"), "when":null, "remove":false
            })).send().await.unwrap();
            assert_eq!(response.status(), 200);
        });
    }
    while let Some(result) = edits.join_next().await {
        result.unwrap();
    }
    let view = service.json("/api/keybindings").await;
    for index in 0..12 {
        assert!(
            view["rules"]
                .as_array()
                .unwrap()
                .iter()
                .any(|rule| rule["command"] == format!("script.fixture-{index}.run"))
        );
    }
    assert!(view["issues"].as_array().unwrap().is_empty());
    service.stop().await;
}

#[tokio::test]
async fn the_environment_theme_is_published_with_its_set_time() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let info = service.json("/api/info").await;
    assert!(info.get("environment_theme").is_none(), "{info}");
    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "default_theme": "paper" } }),
    )
    .await;
    assert_eq!(code, 200);
    let info = service.json("/api/info").await;
    assert_eq!(info["environment_theme"]["name"], "paper");
    assert!(info["environment_theme"]["set_at"].as_i64().unwrap() > 0);
    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "default_theme_set_at": 1 } }),
    )
    .await;
    assert_eq!(code, 400, "the set time belongs to the service");
    put(
        &service,
        "/api/preferences",
        json!({ "values": { "default_theme": null } }),
    )
    .await;
    assert!(
        service
            .json("/api/info")
            .await
            .get("environment_theme")
            .is_none()
    );
    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "environment_icon": "server" } }),
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(
        service.json("/api/info").await["environment_icon"],
        "server"
    );
    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "environment_icon": "toaster" } }),
    )
    .await;
    assert_eq!(code, 400);
    service.stop().await;
}

#[tokio::test]
async fn the_environment_theme_streams_to_open_windows() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    for path in ["/api/info", "/api/environment/events"] {
        let refused = service
            .client
            .get(format!("{}{path}", service.url))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), 401, "{path}");
    }
    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "default_theme": "paper" } }),
    )
    .await;
    assert_eq!(code, 200);
    let mut stream = service.sse("/api/environment/events").await;
    let first = stream.next().await.expect("the published theme");
    assert_eq!(first["name"], "paper");
    let first_set_at = first["set_at"].as_i64().unwrap();
    assert!(first_set_at > 0);

    // The service stamps milliseconds, so let the clock move before setting it again.
    next_ms().await;
    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "default_theme": "dusk" } }),
    )
    .await;
    assert_eq!(code, 200);
    let second = tokio::time::timeout(Duration::from_millis(300), stream.next())
        .await
        .expect("the changed theme arrives immediately (< 300ms) without polling")
        .expect("the stream stays open");
    assert_eq!(second["name"], "dusk");
    assert!(second["set_at"].as_i64().unwrap() > first_set_at);

    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "default_theme": null } }),
    )
    .await;
    assert_eq!(code, 200);
    assert!(
        tokio::time::timeout(Duration::from_millis(1500), stream.next())
            .await
            .is_err(),
        "clearing the theme sends no frame"
    );
    drop(stream);
    service.stop().await;
}

#[tokio::test]
async fn host_resources_read_this_machine_and_not_the_service_tree() {
    let dir = TempDir::new();
    let (service, _thread) = setup(&dir, fake_engines(), "claude").await;
    let host = service.json("/api/diagnostics/host").await;
    let total = host["total_memory_bytes"].as_u64().unwrap();
    assert!(total > 0);
    assert!(host["used_memory_bytes"].as_u64().unwrap() <= total);
    assert!(host["available_memory_bytes"].as_u64().unwrap() <= total);
    assert!(
        host["used_swap_bytes"].as_u64().unwrap() <= host["total_swap_bytes"].as_u64().unwrap()
    );
    assert!(host["cpu_count"].as_u64().unwrap() >= 1);
    assert!(host["uptime_seconds"].as_u64().unwrap() > 0);
    for key in ["load_one", "load_five", "load_fifteen"] {
        if cfg!(windows) {
            assert!(host[key].is_null(), "{key} is not measured on Windows");
        } else {
            assert!(host[key].as_f64().unwrap() >= 0.0, "{key}");
        }
    }
    // The whole machine holds far more than the service tree alone.
    let procs = service.json("/api/diagnostics").await;
    let own: u64 = procs["processes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["memory_bytes"].as_u64().unwrap())
        .sum();
    assert!(total > own);
    service.stop().await;
}

#[tokio::test]
async fn process_history_is_kept_per_process_for_the_service_tree() {
    let dir = TempDir::new();
    let (service, _thread) = setup(&dir, fake_engines(), "claude").await;
    let pid = service.json("/api/diagnostics").await["pid"]
        .as_u64()
        .unwrap();
    let series = support::poll_until(Duration::from_secs(5), || async {
        let found = service.json("/api/diagnostics/processes/history").await;
        found["processes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["pid"].as_u64() == Some(pid))
            .cloned()
    })
    .await
    .expect("the service's own process has no history");
    assert!(!series["name"].as_str().unwrap().is_empty());
    let samples = series["samples"].as_array().unwrap();
    assert!(!samples.is_empty());
    assert!(samples[0]["memory_bytes"].as_u64().unwrap() > 0);
    assert!(samples[0]["at"].as_str().unwrap().contains('T'));
    service.stop().await;
}

#[tokio::test]
async fn trace_diagnostics_summarise_the_local_timings_and_refuse_a_bad_window() {
    let dir = TempDir::new();
    let (service, _thread) = setup(&dir, fake_engines(), "claude").await;
    service.json("/api/diagnostics").await;
    service.json("/api/diagnostics").await;
    let trace = service
        .json("/api/diagnostics/trace?since_minutes=525600")
        .await;
    assert!(trace["span_count"].as_u64().unwrap() >= 2, "{trace}");
    let span = trace["spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|span| span["name"] == "GET /api/diagnostics")
        .unwrap_or_else(|| panic!("no span for the diagnostics read: {trace}"));
    assert!(span["count"].as_u64().unwrap() >= 2);
    assert_eq!(span["failed"], 0);
    assert!(span["p50_ms"].as_f64().unwrap() <= span["max_ms"].as_f64().unwrap());
    let recent = service.json("/api/diagnostics/trace?since_minutes=5").await;
    assert!(recent["span_count"].as_u64().unwrap() >= 2);
    for bad in ["0", "abc", "-3", "525601"] {
        let response = service
            .get(&format!("/api/diagnostics/trace?since_minutes={bad}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "since_minutes={bad}");
        let body: Value = response.json().await.unwrap();
        assert!(body.to_string().contains("525600"), "{body}");
    }
    let widest = service
        .get("/api/diagnostics/trace?since_minutes=525600")
        .send()
        .await
        .unwrap();
    assert_eq!(widest.status(), 200);
    service.stop().await;
}

#[tokio::test]
async fn recent_trace_reads_newest_first_caps_at_100_and_an_absent_file_is_empty() {
    let dir = TempDir::new();
    let service = traced_service(&dir, 105);
    let recent = service.json("/api/diagnostics/trace?limit=2").await;
    let requests = recent["requests"].as_array().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["name"], "GET /api/recent/104");
    assert_eq!(requests[1]["name"], "GET /api/recent/103");
    assert_eq!(requests[0]["outcome"], "succeeded");
    assert_eq!(requests[1]["outcome"], "failed");
    assert!(requests[0]["ended_at"].as_str().unwrap().contains('T'));
    service.stop().await;

    // Each service makes its first read against the pre-written file alone; a read makes its
    // own span only after the answer.
    for limit in ["0", "garbage", "1000"] {
        let dir = TempDir::new();
        let service = traced_service(&dir, 105);
        let recent = service
            .json(&format!("/api/diagnostics/trace?limit={limit}"))
            .await;
        let requests = recent["requests"].as_array().unwrap();
        assert_eq!(requests.len(), 100, "limit={limit}");
        assert_eq!(requests[0]["name"], "GET /api/recent/104", "limit={limit}");
        assert_eq!(requests[99]["name"], "GET /api/recent/5", "limit={limit}");
        service.stop().await;
    }

    // A missing active file and backups read as no requests; the service still holds the
    // removed file on Windows, so that half runs where the file can be removed.
    let absent = TempDir::new();
    let absent_data = absent.path().join("data");
    let service = Service::start(&absent_data, fake_engines());
    let trace_path = orbyn_core::operations::local_trace::trace_path(&absent_data);
    if std::fs::remove_file(&trace_path).is_ok() {
        let recent = service.json("/api/diagnostics/trace").await;
        assert_eq!(recent["requests"], json!([]));
    }
    service.stop().await;
}

/// A service on a data folder whose trace file already holds `lines` finished requests, oldest first.
fn traced_service(dir: &TempDir, lines: usize) -> Service {
    let data = dir.path().join("data");
    {
        let trace = orbyn_core::operations::local_trace::LocalTrace::open(&data).unwrap();
        for index in 0..lines {
            trace
                .span(&format!("GET /api/recent/{index}"))
                .finish(index % 2 == 0);
        }
    }
    Service::start(&data, fake_engines())
}

#[tokio::test]
async fn the_triage_playbook_names_this_build_and_stop_refuses_what_it_did_not_start() {
    let dir = TempDir::new();
    let (service, _thread) = setup(&dir, fake_engines(), "claude").await;
    let playbook = service.json("/api/triage/playbook").await;
    assert!(
        playbook["prompt"]
            .as_str()
            .unwrap()
            .contains(&format!("Service version: {}", env!("CARGO_PKG_VERSION")))
    );
    assert!(
        playbook["source_url"]
            .as_str()
            .unwrap()
            .starts_with("https://")
    );
    let own = service.json("/api/diagnostics").await["pid"]
        .as_u64()
        .unwrap();
    let (itself, _) = service
        .send(&format!("/api/diagnostics/processes/{own}/stop"), json!({}))
        .await;
    assert_eq!(itself, 400, "the service cannot stop itself");
    // Pid 1 is never below the service, so it is not on offer.
    let (stranger, _) = service
        .send("/api/diagnostics/processes/1/stop", json!({}))
        .await;
    assert_eq!(stranger, 404);
    service.stop().await;
}

/// K34: a build made in this repository's own checkout names its exact commit, so the playbook's source link is that commit
/// and not the main branch. `ORBYN_SOURCE_REVISION` set in the build's environment wins (a release sets it), so the test
/// only requires a 40-character commit id in the link, whichever of the two named it. A copy of the source with no `.git`
/// (a tarball) names none, and then the link is the main branch and says so.
#[tokio::test]
async fn a_build_from_a_git_checkout_links_the_playbook_to_its_exact_commit() {
    let dir = TempDir::new();
    let (service, _thread) = setup(&dir, fake_engines(), "claude").await;
    let playbook = service.json("/api/triage/playbook").await;
    let url = playbook["source_url"].as_str().unwrap();
    let in_checkout = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.git")
        .exists();
    if in_checkout || option_env!("ORBYN_SOURCE_REVISION").is_some() {
        assert_eq!(playbook["source_exact"], true, "{playbook}");
        let revision = url
            .strip_prefix("https://github.com/orbyn-dev/orbyn-engineering/tree/")
            .unwrap_or_else(|| panic!("an unexpected source link: {url}"));
        assert!(
            revision.len() == 40 && revision.chars().all(|c| c.is_ascii_hexdigit()),
            "the link names a commit, not a branch: {url}"
        );
        // And it is the build's own revision: the environment's when it was set, else this checkout's HEAD.
        let expected = option_env!("ORBYN_SOURCE_REVISION")
            .map(str::to_owned)
            .unwrap_or_else(|| {
                let head = std::process::Command::new("git")
                    .args(["rev-parse", "HEAD"])
                    .current_dir(env!("CARGO_MANIFEST_DIR"))
                    .output()
                    .expect("git runs in the checkout");
                String::from_utf8(head.stdout).unwrap().trim().to_owned()
            });
        assert_eq!(revision, expected, "the link names another revision");
        assert!(
            playbook["prompt"]
                .as_str()
                .unwrap()
                .contains("the source of this exact build"),
            "{playbook}"
        );
    } else {
        assert_eq!(playbook["source_exact"], false, "{playbook}");
        assert!(url.ends_with("/tree/main"), "{url}");
    }
    service.stop().await;
}

#[tokio::test]
async fn an_unrelated_preference_write_sends_no_theme_frame() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "default_theme": "paper" } }),
    )
    .await;
    assert_eq!(code, 200);
    let mut stream = service.sse("/api/environment/events").await;
    assert_eq!(
        stream.next().await.expect("the published theme")["name"],
        "paper"
    );

    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "branch_name_prefix": "team" } }),
    )
    .await;
    assert_eq!(code, 200);
    assert!(
        tokio::time::timeout(Duration::from_millis(2000), stream.next())
            .await
            .is_err(),
        "a write to another preference sends no theme frame"
    );

    // The theme itself still arrives on the same open stream.
    next_ms().await;
    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "default_theme": "dusk" } }),
    )
    .await;
    assert_eq!(code, 200);
    let next = tokio::time::timeout(Duration::from_millis(300), stream.next())
        .await
        .expect("the changed theme arrives immediately (< 300ms)")
        .expect("the stream stays open");
    assert_eq!(next["name"], "dusk");
    drop(stream);
    service.stop().await;
}

#[tokio::test]
async fn the_settings_write_returns_and_keeps_the_document_and_a_refusal_changes_nothing() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let mut accepted = service.json("/api/settings").await;
    accepted["title_instructions"] = json!("Sentence case");
    accepted["auto_settle"]["after_days"] = json!(10);
    accepted["snooze_presets"] = json!([{ "label": "Soon", "minutes": 15 }]);
    accepted["background_update_checks"] = json!(false);
    let (code, echoed) = put_value(&service, "/api/settings", accepted.clone()).await;
    assert_eq!(code, 200, "{echoed}");
    assert_eq!(echoed, accepted, "the write returns the stored document");
    assert_eq!(service.json("/api/settings").await, accepted);

    // The write needs the service token, and a refused one changes nothing.
    let mut other = accepted.clone();
    other["title_instructions"] = json!("Other");
    let anonymous = service
        .client
        .put(format!("{}/api/settings", service.url))
        .json(&other)
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);

    let long = "x".repeat(2_001);
    let refusals = [
        (
            "a snooze of zero minutes",
            "/snooze_presets/0/minutes",
            json!(0),
        ),
        (
            "a snooze past 30 days",
            "/snooze_presets/0/minutes",
            json!(30 * 24 * 60 + 1),
        ),
        (
            "auto-settle after zero days",
            "/auto_settle/after_days",
            json!(0),
        ),
        (
            "auto-settle past a year",
            "/auto_settle/after_days",
            json!(366),
        ),
        (
            "overlong title instructions",
            "/title_instructions",
            json!(long),
        ),
        (
            "a field of the wrong type",
            "/auto_settle/after_days",
            json!("soon"),
        ),
        ("a negative snooze", "/snooze_presets/0/minutes", json!(-5)),
    ];
    for (what, pointer, bad) in refusals {
        let mut document = accepted.clone();
        *document.pointer_mut(pointer).unwrap() = bad;
        let (code, body) = put_value(&service, "/api/settings", document).await;
        assert_eq!(code, 400, "{what}: {body}");
        assert_eq!(
            service.json("/api/settings").await,
            accepted,
            "{what} left the stored settings unchanged"
        );
    }
    let mut missing = accepted.clone();
    missing.as_object_mut().unwrap().remove("auto_settle");
    let (code, body) = put_value(&service, "/api/settings", missing).await;
    assert_eq!(code, 400, "a document without a required field: {body}");
    assert_eq!(service.json("/api/settings").await, accepted);

    // The limits themselves are allowed, and the stored document survives a restart.
    let mut edge = accepted.clone();
    edge["snooze_presets"] = json!(vec![json!({ "label": "x", "minutes": 30 * 24 * 60 }); 8]);
    edge["auto_settle"]["after_days"] = json!(365);
    edge["title_instructions"] = json!("y".repeat(2_000));
    let (code, body) = put_value(&service, "/api/settings", edge.clone()).await;
    assert_eq!(code, 200, "{body}");
    let service = service.restart();
    assert_eq!(service.json("/api/settings").await, edge);
    service.stop().await;
}

#[tokio::test]
async fn reset_app_rejects_missing_or_wrong_confirmation_without_touching_data() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, fake_engines(), "claude").await;
    let marker = dir.path().join("data/custom-cache.txt");
    std::fs::write(&marker, "still here").unwrap();

    for bad_body in [
        json!({}),
        json!({ "confirm": "" }),
        json!({ "confirm": "reset" }),
        json!({ "confirm": "RESET " }),
    ] {
        let (code, body) = service
            .send("/api/settings/reset-app", bad_body.clone())
            .await;
        assert_eq!(code, 400, "body {bad_body} must return 400: {body}");
        assert_eq!(body["code"], "invalid_input", "{body}");
    }

    // Database and files remain untouched.
    assert!(marker.exists());
    let projects = service.json("/api/projects").await;
    assert!(!projects.as_array().unwrap().is_empty());
    let thread_view = service.json(&format!("/api/threads/{thread}")).await;
    assert_eq!(thread_view["id"], thread);
    service.stop().await;
}

#[tokio::test]
async fn reset_app_requires_person_key_when_enforced() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--parent-stdin".into()],
            env: vec![("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into())],
        },
    );

    // Without x-orbyn-person header, the service token alone is refused with 403.
    let refused = service
        .client
        .post(format!("{}/api/settings/reset-app", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "confirm": "RESET" }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status().as_u16(), 403);

    // With x-orbyn-person header, the reset succeeds.
    let person_key = service
        .person_key
        .as_deref()
        .expect("desktop launch emits person_key");
    let ok = service
        .client
        .post(format!("{}/api/settings/reset-app", service.url))
        .bearer_auth(&service.token)
        .header("x-orbyn-person", person_key)
        .json(&json!({ "confirm": "RESET" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status().as_u16(), 200);
    let body: Value = ok.json().await.unwrap();
    assert_eq!(body["reset"], true);
    assert_eq!(body["preserved_repos"], false);
    service.stop().await;
}

#[tokio::test]
async fn reset_app_erases_local_app_data_preserves_user_repos_and_never_follows_symlinks() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, fake_engines(), "claude").await;

    // External project registered by `setup()`.
    let thread_view = service.json(&format!("/api/threads/{thread}")).await;
    let external_project_dir = std::path::PathBuf::from(thread_view["cwd"].as_str().unwrap());
    let external_file = external_project_dir.join("user-work.txt");
    std::fs::write(&external_file, "external user repository content").unwrap();

    // Custom preference and app cache/log files in data_dir.
    let (code, _) = put(
        &service,
        "/api/preferences",
        json!({ "values": { "branch_name_prefix": "custom-before-reset" } }),
    )
    .await;
    assert_eq!(code, 200);
    let cache_file = dir.path().join("data/model-cache/cached.json");
    std::fs::create_dir_all(cache_file.parent().unwrap()).unwrap();
    std::fs::write(&cache_file, "{}").unwrap();
    let log_file = dir.path().join("data/logs/extra.log");
    std::fs::create_dir_all(log_file.parent().unwrap()).unwrap();
    std::fs::write(&log_file, "log line").unwrap();

    // Nested user Git repository inside data_dir/workspace/repo/my-user-repo.
    let nested_repo = dir.path().join("data/workspace/repo/my-user-repo");
    std::fs::create_dir_all(&nested_repo).unwrap();
    run_git(&nested_repo, &["init", "-q", "-b", "main"]);
    std::fs::write(nested_repo.join("main.rs"), "fn main() {}\n").unwrap();

    // Symlink inside data_dir pointing to an external user folder.
    let external_symlink_target = dir.path().join("external-linked-folder");
    std::fs::create_dir_all(&external_symlink_target).unwrap();
    std::fs::write(external_symlink_target.join("keep.txt"), "must survive").unwrap();
    let symlink_path = dir.path().join("data/linked-user-dir");
    #[cfg(unix)]
    let symlink_created =
        std::os::unix::fs::symlink(&external_symlink_target, &symlink_path).is_ok();
    #[cfg(windows)]
    let symlink_created =
        std::os::windows::fs::symlink_dir(&external_symlink_target, &symlink_path).is_ok();

    let (code, body) = service
        .send("/api/settings/reset-app", json!({ "confirm": "RESET" }))
        .await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["reset"], true);
    assert_eq!(body["preserved_repos"], true);

    // Service stays reachable with a clean, empty database and reset preferences.
    let projects = service.json("/api/projects").await;
    assert!(projects.as_array().unwrap().is_empty(), "{projects}");
    let threads = service.json("/api/threads").await;
    assert!(threads.as_array().unwrap().is_empty(), "{threads}");
    let prefs = service.json("/api/preferences").await;
    assert_eq!(value(&prefs, "branch_name_prefix")["source"], "default");

    // App cache and log files were erased.
    assert!(!cache_file.exists());
    assert!(!log_file.exists());

    // External registered user project directory was NEVER touched.
    assert_eq!(
        std::fs::read_to_string(&external_file).unwrap(),
        "external user repository content"
    );

    // Nested user Git repository inside data_dir/workspace/repo was preserved intact.
    assert_eq!(
        std::fs::read_to_string(nested_repo.join("main.rs")).unwrap(),
        "fn main() {}\n"
    );
    assert!(nested_repo.join(".git").exists());

    // Symlink in data_dir was removed without following or modifying its target.
    if symlink_created {
        assert!(std::fs::symlink_metadata(&symlink_path).is_err());
        assert_eq!(
            std::fs::read_to_string(external_symlink_target.join("keep.txt")).unwrap(),
            "must survive"
        );
    }

    service.stop().await;
}
