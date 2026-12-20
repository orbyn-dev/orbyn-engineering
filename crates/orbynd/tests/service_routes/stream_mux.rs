//! The one-stream-per-window route through the real service (`GET /api/stream` with POST subscribe and unsubscribe): the capability,
//! the hello, the connection count, the topics' own refusals, `resync`, an explorer topic's first frames and the hub's limits.

use crate::support;

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git, setup};

/// One open `GET /api/stream`, read frame by frame.
struct Open {
    response: reqwest::Response,
    buffer: String,
}

impl Open {
    async fn start(service: &Service) -> Self {
        let response = service.get("/api/stream").send().await.unwrap();
        assert_eq!(response.status(), 200);
        Self {
            response,
            buffer: String::new(),
        }
    }

    /// The next frame as `(event, id, data)`; keep-alive comments are skipped.
    async fn frame(&mut self) -> (String, Option<String>, Value) {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(end) = self.buffer.find("\n\n") {
                    let block: String = self.buffer.drain(..end + 2).collect();
                    let (mut event, mut id, mut data) = (String::new(), None, String::new());
                    for line in block.lines() {
                        if let Some(rest) = line.strip_prefix("event:") {
                            event = rest.trim().to_owned();
                        } else if let Some(rest) = line.strip_prefix("id:") {
                            id = Some(rest.trim().to_owned());
                        } else if let Some(rest) = line.strip_prefix("data:") {
                            data.push_str(rest.trim());
                        }
                    }
                    if data.is_empty() {
                        continue;
                    }
                    return (event, id, serde_json::from_str(&data).unwrap());
                }
                let chunk = self
                    .response
                    .chunk()
                    .await
                    .unwrap()
                    .expect("the stream ended");
                self.buffer
                    .push_str(&String::from_utf8_lossy(&chunk).replace("\r\n", "\n"));
            }
        })
        .await
        .expect("a frame within 20 seconds")
    }

    async fn hello(&mut self) -> String {
        let (event, _, data) = self.frame().await;
        assert_eq!(event, "hello");
        assert_eq!(data["version"], 1);
        data["stream_id"].as_str().unwrap().to_owned()
    }
}

/// The options of a service that answers the connection count (a debug-only hook).
fn counting() -> Options {
    let mut options = Options::default();
    options
        .env
        .push(("ORBYN_E2E_STREAM_CONNECTIONS".into(), "1".into()));
    options
}

async fn open_count(service: &Service) -> i64 {
    service.json("/api/stream/connections").await["open"]
        .as_i64()
        .unwrap()
}

async fn open_count_settles_at(service: &Service, want: i64) {
    for _ in 0..100 {
        if open_count(service).await == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(open_count(service).await, want);
}

fn repo(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    run_git(path, &["init", "-q", "-b", "main"]);
    run_git(path, &["config", "user.email", "t@example.com"]);
    run_git(path, &["config", "user.name", "T"]);
    std::fs::write(path.join("a.txt"), "one\n").unwrap();
    run_git(path, &["add", "."]);
    run_git(path, &["commit", "-q", "-m", "first"]);
}

#[tokio::test]
async fn the_service_advertises_the_stream_and_each_window_holds_one_connection() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), counting());
    assert_eq!(service.json("/api/info").await["stream"], 1);
    assert_eq!(open_count(&service).await, 0);

    let mut first = Open::start(&service).await;
    let mut second = Open::start(&service).await;
    let (a, b) = (first.hello().await, second.hello().await);
    assert_ne!(a, b, "each stream has its own id");
    assert_eq!(open_count(&service).await, 2);

    // Subscribing every kind of topic opens no further connection.
    for topic in [
        "environment",
        "shell",
        "engine-updates",
        "usage-scan",
        "engine-host",
    ] {
        let (status, body) = service
            .send(
                &format!("/api/stream/{a}/subscribe"),
                json!({ "topic": topic }),
            )
            .await;
        assert_eq!(status, 204, "{topic}: {body}");
    }
    assert_eq!(
        open_count(&service).await,
        2,
        "topics share the window's one connection"
    );

    drop(first);
    open_count_settles_at(&service, 1).await;
    // The closed stream is gone: its id is not found any more.
    let (status, body) = service
        .send(
            &format!("/api/stream/{a}/subscribe"),
            json!({ "topic": "shell" }),
        )
        .await;
    assert_eq!(status, 410, "{body}");
    assert_eq!(body["code"], "gone");
    drop(second);
    open_count_settles_at(&service, 0).await;
}

#[tokio::test]
async fn engine_host_topic_sends_the_same_list_as_the_route() {
    let dir = TempDir::new();
    let mut options = Options::default();
    options.env.push((
        "ORBYN_ENGINE_HOST".into(),
        "/no/such/orbyn-engine-host".into(),
    ));
    let service = Service::start(&dir.path().join("data"), options);
    let route = service.json("/api/engine-host").await;
    assert!(route.as_array().is_some_and(|list| !list.is_empty()));
    let mut open = Open::start(&service).await;
    let id = open.hello().await;
    let (status, body) = service
        .send(
            &format!("/api/stream/{id}/subscribe"),
            json!({ "topic": "engine-host" }),
        )
        .await;
    assert_eq!(status, 204, "{body}");
    let (event, _, data) = open.frame().await;
    assert_eq!(event, "topic");
    assert_eq!(data["topic"], "engine-host");
    assert_eq!(data["seq"], Value::Null);
    assert_eq!(data["event"], route);
}

#[tokio::test]
async fn a_subscribe_is_refused_with_the_topics_own_answer() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let mut open = Open::start(&service).await;
    let id = open.hello().await;
    let path = format!("/api/stream/{id}/subscribe");
    for topic in ["", "nope", "thread:", "explorer:", "thread", "x:y"] {
        let (status, body) = service.send(&path, json!({ "topic": topic })).await;
        assert_eq!(status, 400, "{topic:?}: {body}");
        assert_eq!(body["code"], "invalid_input");
        assert_eq!(body["message"], "That topic is not valid.", "{topic:?}");
    }
    let (status, body) = service
        .send(&path, json!({ "topic": "thread:no-such-thread" }))
        .await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = service
        .send(&path, json!({ "topic": "explorer:not json" }))
        .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["message"], "Expected project and worktree id pairs.");
    let (status, _) = service
        .send(&path, json!({ "topic": "shell", "extra": 1 }))
        .await;
    assert_eq!(status, 400, "an unknown field is refused");
    let (status, body) = service
        .send(
            &format!("/api/stream/{id}/subscribe"),
            json!({ "topic": format!("thread:{thread}") }),
        )
        .await;
    assert_eq!(status, 204, "{body}");
    let (status, body) = service
        .send(
            "/api/stream/not-a-stream/subscribe",
            json!({ "topic": "shell" }),
        )
        .await;
    assert_eq!(status, 410, "{body}");
    assert_eq!(body["code"], "gone");
}

#[tokio::test]
async fn a_thread_topic_from_beyond_the_log_answers_resync_and_unsubscribe_is_idempotent() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let mut open = Open::start(&service).await;
    let id = open.hello().await;
    let topic = format!("thread:{thread}");
    let (status, body) = service
        .send(
            &format!("/api/stream/{id}/subscribe"),
            json!({ "topic": topic, "last_seq": 999_999 }),
        )
        .await;
    assert_eq!(status, 204, "{body}");
    let (event, counter, data) = open.frame().await;
    assert_eq!(event, "topic");
    assert_eq!(
        counter.as_deref(),
        Some("1"),
        "frames carry the stream's own counter"
    );
    assert_eq!(data, json!({ "topic": topic, "control": "resync" }));
    for _ in 0..2 {
        let (status, body) = service
            .send(
                &format!("/api/stream/{id}/unsubscribe"),
                json!({ "topic": topic }),
            )
            .await;
        assert_eq!(status, 204, "{body}");
    }
}

#[tokio::test]
async fn an_explorer_topic_sends_its_ready_frame_with_the_worktree_filter_of_its_own_subscription()
{
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("app");
    repo(&folder);
    let project = service.project(&folder, true).await;
    let listed = service
        .json(&format!("/api/projects/{project}/worktrees"))
        .await;
    let worktree = listed["worktrees"][0]["id"].as_str().unwrap().to_owned();
    let mut open = Open::start(&service).await;
    let id = open.hello().await;
    let topic = format!("explorer:{}", json!([[project, worktree]]));
    let (status, body) = service
        .send(
            &format!("/api/stream/{id}/subscribe"),
            json!({ "topic": topic }),
        )
        .await;
    assert_eq!(status, 204, "{body}");
    let (_, _, data) = open.frame().await;
    assert_eq!(data["topic"], json!(topic));
    assert_eq!(data["seq"], Value::Null);
    assert!(
        data["event"]
            .to_string()
            .contains(&format!("explorer:{project}")),
        "{data}"
    );
}

#[tokio::test]
async fn the_connection_count_is_a_test_hook_that_answers_only_when_asked_for() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let response = service.get("/api/stream/connections").send().await.unwrap();
    assert_eq!(response.status(), 404);
}

#[tokio::test]
async fn a_vcs_branch_topic_sends_the_status_first_then_each_change_and_refuses_like_the_explorer()
{
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("app");
    repo(&folder);
    let project = service.project(&folder, true).await;
    let listed = service
        .json(&format!("/api/projects/{project}/worktrees"))
        .await;
    let worktree = listed["worktrees"][0]["id"].as_str().unwrap().to_owned();
    let mut open = Open::start(&service).await;
    let id = open.hello().await;
    let path = format!("/api/stream/{id}/subscribe");

    // The explorer's own refusals: an empty list, bad pairs, an unknown project.
    let (status, body) = service.send(&path, json!({ "topic": "vcs-branch:" })).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["message"], "That topic is not valid.");
    let (status, body) = service
        .send(&path, json!({ "topic": "vcs-branch:not json" }))
        .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["message"], "Expected project and worktree id pairs.");
    let unknown = format!("vcs-branch:{}", json!([["no-such-project", worktree]]));
    let (vcs, _) = service.send(&path, json!({ "topic": unknown })).await;
    let (explorer, _) = service
        .send(
            &path,
            json!({ "topic": format!("explorer:{}", json!([["no-such-project", worktree]])) }),
        )
        .await;
    assert_eq!(vcs, explorer);
    assert_eq!(vcs, 404);

    let topic = format!("vcs-branch:{}", json!([[project, worktree]]));
    let (status, body) = service.send(&path, json!({ "topic": topic })).await;
    assert_eq!(status, 204, "{body}");
    let (event, _, data) = open.frame().await;
    assert_eq!(event, "topic");
    assert_eq!(data["topic"], json!(topic));
    assert_eq!(data["seq"], Value::Null);
    assert_eq!(data["event"]["branch"], "main");
    assert_eq!(data["event"]["project_id"], json!(project));
    assert_eq!(data["event"]["worktree_id"], json!(worktree));
    assert_eq!(data["event"]["ahead"], 0);

    // A branch switch in the checkout touches a file, which the explorer's watch announces; the topic sends the new branch.
    run_git(&folder, &["switch", "-q", "-c", "feature"]);
    std::fs::write(folder.join("a.txt"), "two\n").unwrap();
    loop {
        let (_, _, data) = open.frame().await;
        if data["event"]["branch"] == "feature" {
            assert_eq!(data["topic"], json!(topic));
            break;
        }
    }
}

#[tokio::test]
async fn a_vcs_status_topic_sends_the_status_first_then_each_change_and_refuses_like_the_explorer()
{
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("app");
    repo(&folder);
    let project = service.project(&folder, true).await;
    let listed = service
        .json(&format!("/api/projects/{project}/worktrees"))
        .await;
    let worktree = listed["worktrees"][0]["id"].as_str().unwrap().to_owned();
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let (status, added) = service
        .send("/api/projects/add", json!({ "path": plain }))
        .await;
    assert_eq!(status, 201, "{added}");
    let plain_project = added["id"].as_str().unwrap().to_owned();
    let (status, _) = service
        .send(&format!("/api/projects/{plain_project}/trust"), json!({}))
        .await;
    assert_eq!(status, 200);
    let plain_listed = service
        .json(&format!("/api/projects/{plain_project}/worktrees"))
        .await;
    let plain_worktree = plain_listed["worktrees"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let mut open = Open::start(&service).await;
    let id = open.hello().await;
    let path = format!("/api/stream/{id}/subscribe");

    // Refusal parity with `explorer:` and `vcs-branch:`: empty list, bad pairs, unknown project/worktree, non-git folder.
    let (status, body) = service.send(&path, json!({ "topic": "vcs-status:" })).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["message"], "That topic is not valid.");
    let (status, body) = service
        .send(&path, json!({ "topic": "vcs-status:not json" }))
        .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["message"], "Expected project and worktree id pairs.");
    let unknown = format!("vcs-status:{}", json!([["no-such-project", worktree]]));
    let (vcs, _) = service.send(&path, json!({ "topic": unknown })).await;
    let (explorer, _) = service
        .send(
            &path,
            json!({ "topic": format!("explorer:{}", json!([["no-such-project", worktree]])) }),
        )
        .await;
    assert_eq!(vcs, explorer);
    assert_eq!(vcs, 404);
    let (status, body) = service
        .send(
            &path,
            json!({ "topic": format!("vcs-status:{}", json!([[project, "wt-0000000000000000"]])) }),
        )
        .await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = service
        .send(
            &path,
            json!({ "topic": format!("vcs-status:{}", json!([[plain_project, plain_worktree]])) }),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["code"], "invalid_input");

    let topic = format!("vcs-status:{}", json!([[project, worktree]]));
    let (status, body) = service.send(&path, json!({ "topic": topic })).await;
    assert_eq!(status, 204, "{body}");
    let (event, _, data) = open.frame().await;
    assert_eq!(event, "topic");
    assert_eq!(data["topic"], json!(topic));
    assert_eq!(data["seq"], Value::Null);
    assert_eq!(data["event"]["project_id"], json!(project));
    assert_eq!(data["event"]["worktree_id"], json!(worktree));
    assert_eq!(data["event"]["branch"], "main");
    assert_eq!(data["event"]["detached"], false);
    assert!(
        !data["event"]["head"].as_str().unwrap_or("").is_empty(),
        "{data}"
    );
    assert_eq!(data["event"]["upstream"], Value::Null);
    assert_eq!(data["event"]["ahead"], 0);
    assert_eq!(data["event"]["behind"], 0);
    assert_eq!(data["event"]["changed"], 0);
    assert_eq!(data["event"]["untracked"], 0);
    assert_eq!(data["event"]["conflicted"], 0);

    // An untracked file in the checkout triggers the explorer watch cue and updates `untracked`.
    std::fs::write(folder.join("loose.txt"), "loose\n").unwrap();
    loop {
        let (_, _, data) = open.frame().await;
        if data["event"]["untracked"] == 1 {
            assert_eq!(data["topic"], json!(topic));
            assert_eq!(data["event"]["changed"], 0);
            assert_eq!(data["event"]["conflicted"], 0);
            break;
        }
    }

    // Modifying a tracked file updates `changed` while preserving `untracked`.
    std::fs::write(folder.join("a.txt"), "two\n").unwrap();
    loop {
        let (_, _, data) = open.frame().await;
        if data["event"]["changed"] == 1 && data["event"]["untracked"] == 1 {
            assert_eq!(data["topic"], json!(topic));
            break;
        }
    }

    // A branch switch without touching working-tree files updates `branch` via the Git file watch.
    run_git(&folder, &["switch", "-q", "-c", "feature"]);
    loop {
        let (_, _, data) = open.frame().await;
        if data["event"]["branch"] == "feature" {
            assert_eq!(data["topic"], json!(topic));
            assert_eq!(data["event"]["changed"], 1);
            assert_eq!(data["event"]["untracked"], 1);
            break;
        }
    }
}
