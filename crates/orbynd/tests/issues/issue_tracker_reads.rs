//! The two reads behind the Repository row's tracker choice, at the real HTTP edge: `GET /api/projects/{id}/issue-tracker` (the
//! project's current binding from stored state, or none) and `GET /api/issues/trackers/{tracker}/scopes` (the scopes a binding may
//! name, filtered and capped). The stand-in `gh` exits 1 when run, so a read that succeeds asked no tracker anything.

#![cfg(unix)]

use crate::support;

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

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

#[derive(Clone)]
struct Seen {
    method: String,
    target: String,
    body: String,
}

impl Seen {
    fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or_default()
    }

    fn query(&self) -> Option<&str> {
        self.target.split_once('?').map(|(_, q)| q)
    }

    fn json(&self) -> Option<Value> {
        serde_json::from_str(&self.body).ok()
    }
}

struct Reply {
    status: u16,
    body: Vec<u8>,
}

impl Reply {
    fn json(value: &Value) -> Self {
        Self {
            status: 200,
            body: value.to_string().into_bytes(),
        }
    }
}

struct StandIn {
    origin: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    task: tokio::task::JoinHandle<()>,
}

impl StandIn {
    async fn start(handler: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::new(Mutex::new(Vec::new()));
        let handler: Arc<dyn Fn(&Seen) -> Reply + Send + Sync> = Arc::new(handler);
        let log = seen.clone();
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let log = log.clone();
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut chunk = [0u8; 2048];
                    let header_end = loop {
                        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            break at + 4;
                        }
                        let count = stream.read(&mut chunk).await.unwrap_or(0);
                        if count == 0 {
                            return;
                        }
                        raw.extend_from_slice(&chunk[..count]);
                    };
                    let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
                    let mut lines = head.split("\r\n");
                    let request_line = lines.next().unwrap_or_default();
                    let mut parts = request_line.split(' ');
                    let method = parts.next().unwrap_or_default().to_owned();
                    let target = parts.next().unwrap_or_default().to_owned();
                    let length = lines
                        .take_while(|line| !line.is_empty())
                        .filter_map(|line| line.split_once(':'))
                        .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
                        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    while raw.len() < header_end + length {
                        let count = stream.read(&mut chunk).await.unwrap_or(0);
                        if count == 0 {
                            break;
                        }
                        raw.extend_from_slice(&chunk[..count]);
                    }
                    let end = (header_end + length).min(raw.len());
                    let body = String::from_utf8_lossy(&raw[header_end..end]).into_owned();
                    let request = Seen {
                        method,
                        target,
                        body,
                    };
                    log.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(request.clone());
                    let reply = handler(&request);
                    let response_head = format!(
                        "HTTP/1.1 {} OK\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                        reply.status,
                        reply.body.len(),
                    );
                    let _ = stream.write_all(response_head.as_bytes()).await;
                    let _ = stream.write_all(&reply.body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self { origin, seen, task }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn gitlab_issue_json(iid: u64, created_at: &str, updated_at: &str) -> Value {
    json!({
        "iid": iid,
        "id": 9000 + iid,
        "title": format!("Issue {iid}"),
        "state": "opened",
        "web_url": format!("https://gitlab.example.test/grp/proj/-/issues/{iid}"),
        "author": { "username": "ann" },
        "created_at": created_at,
        "updated_at": updated_at,
        "closed_at": null,
        "assignees": [],
        "labels": [],
        "user_notes_count": 0,
        "description": "Body",
    })
}

fn linear_issue_json(identifier: &str, created_at: &str, updated_at: &str) -> Value {
    json!({
        "identifier": identifier,
        "title": format!("Issue {identifier}"),
        "description": "Body",
        "url": format!("https://linear.app/orbyn/issue/{identifier}/issue-{identifier}"),
        "createdAt": created_at,
        "updatedAt": updated_at,
        "completedAt": null,
        "canceledAt": null,
        "state": { "name": "In Progress", "type": "started" },
        "creator": { "name": "ann", "displayName": "Ann" },
        "assignee": { "name": "bo", "displayName": "Bo" },
        "labels": { "nodes": [{ "name": "bug" }] },
    })
}

#[cfg(unix)]
#[tokio::test]
async fn the_list_route_forwards_sort_to_stand_in_trackers_and_returns_sorted_issues() {
    let dir = TempDir::new();
    stand_in_gh(&dir);

    let gitlab = StandIn::start(|req| match (req.method.as_str(), req.path()) {
        ("GET", "/api/v4/projects/grp%2Fproj/issues_statistics") => Reply::json(&json!({
            "statistics": { "counts": { "all": 2, "closed": 0, "opened": 2 } }
        })),
        ("GET", "/api/v4/projects/grp%2Fproj/issues") => Reply::json(&json!([
            gitlab_issue_json(1, "2026-11-01T00:00:00Z", "2026-11-10T00:00:00Z"),
            gitlab_issue_json(2, "2026-11-05T00:00:00Z", "2026-11-06T00:00:00Z"),
        ])),
        other => panic!("unexpected GitLab request: {other:?}"),
    })
    .await;

    let linear = StandIn::start(|req| {
        assert_eq!(req.method, "POST");
        assert_eq!(req.path(), "/graphql");
        let payload = req.json().unwrap();
        let query = payload["query"].as_str().unwrap_or_default();
        assert!(query.contains("query OrbynIssues("), "{query}");
        Reply::json(&json!({
            "data": {
                "issues": {
                    "nodes": [
                        linear_issue_json("ENG-1", "2026-11-08T00:00:00Z", "2026-11-09T00:00:00Z"),
                        linear_issue_json("ENG-2", "2026-11-03T00:00:00Z", "2026-11-12T00:00:00Z"),
                    ],
                    "pageInfo": { "hasNextPage": false, "endCursor": null }
                }
            }
        }))
    })
    .await;

    let mut opts = options(&dir, true);
    opts.env
        .push(("ORBYN_E2E_MEMORY_CREDENTIALS".into(), "1".into()));
    opts.env.push((
        "ORBYN_E2E_TRACKER_ORIGIN_GITLAB".into(),
        gitlab.origin.clone(),
    ));
    opts.env.push((
        "ORBYN_E2E_TRACKER_ORIGIN_LINEAR".into(),
        linear.origin.clone(),
    ));
    let service = Service::start(&dir.path().join("data"), opts);

    let (status, gl_connect) = service
        .send(
            "/api/issues/trackers/gitlab/connect",
            json!({
                "host": "https://gitlab.example.test",
                "scope": "grp/proj",
                "token": "glpat-test-token",
            }),
        )
        .await;
    assert_eq!(status, 200, "{gl_connect}");

    let (status, lin_connect) = service
        .send(
            "/api/issues/trackers/linear/connect",
            json!({
                "scope": "ENG",
                "token": "lin-test-token",
            }),
        )
        .await;
    assert_eq!(status, 200, "{lin_connect}");

    let created = service.json("/api/issues?sort=created").await;
    let created_keys: Vec<&str> = created["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["key"].as_str().unwrap())
        .collect();
    assert_eq!(created_keys, ["ENG-1", "2", "ENG-2", "1"]);

    let gl_created = gitlab
        .seen()
        .into_iter()
        .rev()
        .find(|r| r.path() == "/api/v4/projects/grp%2Fproj/issues")
        .unwrap();
    let gl_created_q = gl_created.query().unwrap_or_default();
    assert!(
        gl_created_q.contains("order_by=created_at") && gl_created_q.contains("sort=desc"),
        "{gl_created_q}"
    );
    let lin_created = linear.seen().pop().unwrap();
    let lin_created_q = lin_created.json().unwrap()["query"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        lin_created_q.contains("orderBy: createdAt"),
        "{lin_created_q}"
    );

    let updated = service.json("/api/issues?sort=updated").await;
    let updated_keys: Vec<&str> = updated["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["key"].as_str().unwrap())
        .collect();
    assert_eq!(updated_keys, ["ENG-2", "1", "ENG-1", "2"]);

    let gl_updated = gitlab
        .seen()
        .into_iter()
        .rev()
        .find(|r| r.path() == "/api/v4/projects/grp%2Fproj/issues")
        .unwrap();
    let gl_updated_q = gl_updated.query().unwrap_or_default();
    assert!(
        gl_updated_q.contains("order_by=updated_at") && gl_updated_q.contains("sort=desc"),
        "{gl_updated_q}"
    );
    let lin_updated = linear.seen().pop().unwrap();
    let lin_updated_q = lin_updated.json().unwrap()["query"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        lin_updated_q.contains("orderBy: updatedAt"),
        "{lin_updated_q}"
    );

    service.stop().await;
}
