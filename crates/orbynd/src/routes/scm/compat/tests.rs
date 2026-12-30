//! HTTP route tests for cross-repository compatibility matrices (#6090).

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use crate::routes::fixture;

fn run_git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repo(path: &Path, file: &str, content: &str) {
    std::fs::create_dir_all(path).unwrap();
    run_git(path, &["init", "-q", "-b", "main"]);
    run_git(path, &["config", "user.email", "t@example.com"]);
    run_git(path, &["config", "user.name", "T"]);
    run_git(path, &["config", "core.autocrlf", "false"]);
    let file_path = path.join(file);
    if let Some(parent) = file_path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&file_path, content).unwrap();
    run_git(path, &["add", "."]);
    run_git(path, &["commit", "-q", "-m", "init"]);
}

fn node_program() -> String {
    for candidate in ["node", "node.exe"] {
        if Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return candidate.to_owned();
        }
    }
    panic!("node executable is required");
}

#[tokio::test]
async fn compat_routes_enforce_person_key_and_round_trip_two_repos() {
    let app = fixture::serve_configured(
        "orbynd-compat",
        false,
        fixture::person_access("person-key"),
        "token",
        |_, config| {
            config.multi_repo = true;
            config.repo_compatibility = true;
        },
    );

    let lib = orbyn_util::testing::library(&app.dir().join("library"));
    let (status, ws) = app
        .call_person(
            "POST",
            "/api/workspace/setup",
            Some(json!({ "adopt_path": lib.to_string_lossy() })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{ws}");

    let repos_dir = fixture::TempDir::new("orbynd-compat-repos");
    let svc = repos_dir.path().join("service");
    let cli = repos_dir.path().join("client");
    init_repo(&svc, "svc.txt", "v1\n");
    init_repo(&cli, "cli.txt", "v1\n");

    let (status, project) = app
        .call_person(
            "POST",
            "/api/projects/add",
            Some(json!({ "path": svc.to_string_lossy() })),
            true,
        )
        .await;
    assert_eq!(status, 201, "{project}");
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (status, _) = app
        .call_person(
            "POST",
            &format!("/api/projects/{project_id}/trust"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(status, 200);

    let (status, added) = app
        .call_person(
            "POST",
            &format!("/api/projects/{project_id}/repos/add-folder"),
            Some(json!({ "path": cli.to_string_lossy() })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{added}");
    let cli_id = added["id"].as_str().unwrap().to_owned();
    let (status, _) = app
        .call_person(
            "POST",
            &format!("/api/projects/{project_id}/repos/{cli_id}/trust"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(status, 200);

    let create_body = json!({
        "service_repo_id": project_id,
        "client_repo_id": cli_id,
        "service_current_ref": "main",
        "service_candidate_ref": "main",
        "client_current_ref": "main",
        "client_candidate_ref": "main",
        "check": {
            "name": "Route check",
            "command": [node_program(), "-e", "process.exit(0)"],
            "timeout_secs": 15,
            "stateful_changes": false
        }
    });

    // Person-key enforcement on create (no key -> 403).
    let (status, refused) = app
        .call_person(
            "POST",
            &format!("/api/projects/{project_id}/compat"),
            Some(create_body.clone()),
            false,
        )
        .await;
    assert_eq!(status, 403, "{refused}");

    // Local GET works without person key.
    let (status, empty_list) = app
        .call_person(
            "GET",
            &format!("/api/projects/{project_id}/compat"),
            None,
            false,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(empty_list, json!([]));

    // Create with person key succeeds.
    let (status, created) = app
        .call_person(
            "POST",
            &format!("/api/projects/{project_id}/compat"),
            Some(create_body),
            true,
        )
        .await;
    assert_eq!(status, 200, "{created}");
    let matrix_id = created["id"].as_str().unwrap().to_owned();

    // Person-key enforcement on run/update/cancel/delete.
    for (method, path, body) in [
        (
            "POST",
            format!("/api/projects/{project_id}/compat/{matrix_id}/run"),
            None,
        ),
        (
            "POST",
            format!("/api/projects/{project_id}/compat/{matrix_id}/update"),
            Some(json!({})),
        ),
        (
            "POST",
            format!("/api/projects/{project_id}/compat/{matrix_id}/cancel"),
            None,
        ),
        (
            "DELETE",
            format!("/api/projects/{project_id}/compat/{matrix_id}"),
            None,
        ),
    ] {
        let (st, resp) = app.call_person(method, &path, body, false).await;
        assert_eq!(st, 403, "{method} {path}: {resp}");
    }

    // Run with person key and poll Local GET until complete.
    let (status, running) = app
        .call_person(
            "POST",
            &format!("/api/projects/{project_id}/compat/{matrix_id}/run"),
            None,
            true,
        )
        .await;
    assert_eq!(status, 200, "{running}");

    let mut finished = Value::Null;
    let mut ticker = tokio::time::interval(Duration::from_millis(25));
    for _ in 0..200 {
        ticker.tick().await;
        let (st, got) = app
            .call_person(
                "GET",
                &format!("/api/projects/{project_id}/compat/{matrix_id}"),
                None,
                false,
            )
            .await;
        assert_eq!(st, 200, "{got}");
        let busy = got["pairs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| matches!(p["outcome"].as_str(), Some("pending" | "running")));
        if !busy {
            finished = got;
            break;
        }
    }
    assert_eq!(
        finished["recommendation"]["rollout_order"], "either_order",
        "{finished}"
    );

    // Update with person key increments generation.
    let (status, updated) = app
        .call_person(
            "POST",
            &format!("/api/projects/{project_id}/compat/{matrix_id}/update"),
            Some(json!({ "service_candidate_ref": "HEAD" })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["generation"], 2);

    // Delete with person key returns 204.
    let (status, _) = app
        .call_person(
            "DELETE",
            &format!("/api/projects/{project_id}/compat/{matrix_id}"),
            None,
            true,
        )
        .await;
    assert_eq!(status, 204);
}

#[tokio::test]
async fn compat_routes_answer_404_when_repo_compatibility_flag_is_off() {
    let app = fixture::serve_configured(
        "orbynd-compat-off",
        false,
        fixture::person_access("person-key"),
        "token",
        |_, config| {
            config.multi_repo = true;
            config.repo_compatibility = false;
        },
    );

    let (status, body) = app
        .call_person("GET", "/api/projects/p1/compat", None, false)
        .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["code"], "not_found");

    let (status, body) = app
        .call_person(
            "POST",
            "/api/projects/p1/compat",
            Some(json!({
                "service_repo_id": "p1",
                "client_repo_id": "r2",
                "service_current_ref": "main",
                "service_candidate_ref": "main",
                "client_current_ref": "main",
                "client_candidate_ref": "main",
                "check": {
                    "name": "Check",
                    "command": ["true"],
                    "timeout_secs": 10,
                    "stateful_changes": false
                }
            })),
            true,
        )
        .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["code"], "not_found");

    for (method, path, payload) in [
        ("GET", "/api/projects/p1/compat/m1", None),
        ("POST", "/api/projects/p1/compat/m1/run", None),
        ("POST", "/api/projects/p1/compat/m1/update", Some(json!({}))),
        ("POST", "/api/projects/p1/compat/m1/cancel", None),
        ("DELETE", "/api/projects/p1/compat/m1", None),
    ] {
        let (st, resp) = app.call_person(method, path, payload, true).await;
        assert_eq!(st, 404, "{method} {path}: {resp}");
    }
}
