//! The two reads behind the Repository row's tracker choice, at the real HTTP edge: `GET /api/projects/{id}/issue-tracker` (the
//! project's current binding from stored state, or none) and `GET /api/issues/trackers/{tracker}/scopes` (the scopes a binding may
//! name, filtered and capped). The stand-in `gh` exits 1 when run, so a read that succeeds asked no tracker anything.

#![cfg(unix)]

mod support;

use std::path::Path;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git};

fn repo(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    run_git(path, &["init", "-q", "-b", "main"]);
    run_git(path, &["config", "user.email", "t@example.com"]);
    run_git(path, &["config", "user.name", "T"]);
    std::fs::write(path.join("a.txt"), "one\n").unwrap();
    run_git(path, &["add", "."]);
    run_git(path, &["commit", "-q", "-m", "first"]);
    run_git(
        path,
        &["remote", "add", "origin", "https://github.com/acme/app.git"],
    );
}

fn options(dir: &TempDir, issues: bool) -> Options {
    Options {
        args: vec![],
        env: vec![
            (
                "PATH".into(),
                format!(
                    "{}:{}",
                    dir.path().join("bin").display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            ),
            ("ORBYN_ISSUES".into(), if issues { "1" } else { "0" }.into()),
        ],
    }
}

#[cfg(unix)]
fn stand_in_gh(dir: &TempDir) {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("gh"), "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(bin.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A service with one trusted Git project whose origin names `acme/app`, and GitHub counted as connected.
#[cfg(unix)]
async fn fixture(issues: bool) -> (TempDir, Service, String) {
    let dir = TempDir::new();
    stand_in_gh(&dir);
    let service = Service::start(&dir.path().join("data"), options(&dir, issues));
    let folder = dir.path().join("app");
    repo(&folder);
    let project = service.project(&folder, true).await;
    (dir, service, project)
}

#[cfg(unix)]
#[tokio::test]
async fn the_binding_read_answers_none_then_the_stored_binding_and_never_asks_the_tracker() {
    let (_dir, service, project) = fixture(true).await;
    let path = format!("/api/projects/{project}/issue-tracker");
    assert_eq!(service.json(&path).await, json!({ "binding": null }));

    let (status, body) = service
        .send(&path, json!({ "tracker": "github", "scope": "acme/app" }))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        service.json(&path).await,
        json!({ "binding": { "tracker": "github", "scope": "acme/app", "host": null, "connected": true } })
    );

    let (status, _) = service.send(&path, json!({ "tracker": null })).await;
    assert_eq!(status, 204);
    assert_eq!(service.json(&path).await, json!({ "binding": null }));

    let missing = service
        .client
        .get(format!(
            "{}/api/projects/no-such/issue-tracker",
            service.url
        ))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    service.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_scopes_read_lists_what_a_binding_takes_filtered_and_capped() {
    let (_dir, service, project) = fixture(true).await;
    let all = service.json("/api/issues/trackers/github/scopes").await;
    assert_eq!(
        all,
        json!({ "tracker": "github", "scopes": ["acme/app"], "can_list": true, "truncated": false })
    );
    let hit = service
        .json("/api/issues/trackers/github/scopes?search=APP")
        .await;
    assert_eq!(hit["scopes"], json!(["acme/app"]), "case does not matter");
    let miss = service
        .json("/api/issues/trackers/github/scopes?search=zzz")
        .await;
    assert_eq!(miss["scopes"], json!([]));
    assert_eq!(miss["can_list"], true);

    // Every listed scope is one the bind route takes.
    let (status, body) = service
        .send(
            &format!("/api/projects/{project}/issue-tracker"),
            json!({ "tracker": "github", "scope": all["scopes"][0] }),
        )
        .await;
    assert_eq!(status, 200, "{body}");

    let long = "x".repeat(65);
    for bad in [long.as_str(), "a%0Ab"] {
        let response = service
            .client
            .get(format!(
                "{}/api/issues/trackers/github/scopes?search={bad}",
                service.url
            ))
            .bearer_auth(&service.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{bad}");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["code"], "invalid_input");
    }
    service.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_tracker_that_is_not_connected_and_the_flag_off_answer_like_the_other_issue_reads() {
    let (_dir, service, project) = fixture(true).await;
    let response = service
        .client
        .get(format!("{}/api/issues/trackers/gitlab/scopes", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 409);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "tracker_not_connected");
    assert_eq!(body["message"], "GitLab is not connected.");
    service.stop().await;

    let (_dir, off, project_off) = fixture(false).await;
    for path in [
        "/api/issues/trackers/github/scopes".to_owned(),
        format!("/api/projects/{project_off}/issue-tracker"),
    ] {
        let response = off
            .client
            .get(format!("{}{path}", off.url))
            .bearer_auth(&off.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404, "{path}");
    }
    off.stop().await;
    let _ = project;
}
