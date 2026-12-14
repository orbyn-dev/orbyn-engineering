//! R13 clone and publish routes through the real service: a synchronous clone (`POST /api/projects/clone`), a background
//! clone stopped and tried again (`POST /api/clones/{id}/cancel` and `/retry`), and the refusals of
//! `POST /api/projects/{id}/publish` that are decided before any forge is asked. The listing and the settled states
//! are in `clones.rs`. A real publish needs the person's forge sign-in and is not exercised here.

use crate::support;

use std::net::TcpListener;
use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git};

fn upstream(path: &std::path::Path) {
    std::fs::create_dir_all(path).unwrap();
    run_git(path, &["init", "-q", "-b", "main"]);
    run_git(path, &["config", "user.email", "t@example.com"]);
    run_git(path, &["config", "user.name", "T"]);
    run_git(path, &["config", "commit.gpgsign", "false"]);
    std::fs::write(path.join("a.txt"), "a\n").unwrap();
    run_git(path, &["add", "."]);
    run_git(path, &["commit", "-q", "-m", "first"]);
}

async fn job(service: &Service, id: &str) -> Value {
    service
        .json("/api/clones")
        .await
        .as_array()
        .expect("the clone list is an array")
        .iter()
        .find(|job| job["id"] == id)
        .unwrap_or_else(|| panic!("job {id} is not listed"))
        .clone()
}

async fn until(service: &Service, id: &str, state: &str) -> Value {
    for _ in 0..400 {
        let read = job(service, id).await;
        if read["state"] == state {
            return read;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "the clone never reached {state}: {}",
        job(service, id).await
    );
}

/// A remote that takes the request and never answers, so a clone from it stays running.
fn stalled() -> (
    String,
    std::thread::JoinHandle<()>,
    std::sync::mpsc::Sender<()>,
    std::sync::mpsc::Receiver<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let (accepted, connections) = std::sync::mpsc::channel::<()>();
    let handle = std::thread::spawn(move || {
        let mut held = Vec::new();
        while stopped.try_recv().is_err() {
            if let Ok((stream, _)) = listener.accept() {
                held.push(stream);
                let _ = accepted.send(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    (
        format!("http://127.0.0.1:{port}/stalled.git"),
        handle,
        stop,
        connections,
    )
}

#[tokio::test]
async fn a_synchronous_clone_answers_with_its_project_and_refuses_a_bad_url() {
    let dir = TempDir::new();
    let source = dir.path().join("upstream");
    upstream(&source);
    let service = Service::start(&dir.path().join("data"), Options::default());

    let chosen = dir.path().join("here");
    let (status, project) = service
        .send(
            "/api/projects/clone",
            json!({ "url": source.to_string_lossy(), "path": chosen.to_string_lossy() }),
        )
        .await;
    assert_eq!(status, 201, "{project}");
    assert!(chosen.join("a.txt").exists(), "the clone wrote its files");
    assert_eq!(
        support::canonical(project["path"].as_str().unwrap()),
        support::canonical(&chosen),
        "{project}"
    );
    // The new project is registered, not just returned.
    let listed = service.json("/api/projects").await;
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|each| each["id"] == project["id"]),
        "{listed}"
    );

    // A URL that is blank or reads as an option is refused before anything runs.
    for url in ["", "   ", "--upload-pack=touch x"] {
        let (status, body) = service
            .send("/api/projects/clone", json!({ "url": url }))
            .await;
        assert_eq!(status, 400, "{url:?}: {body}");
        let (status, body) = service.send("/api/clones", json!({ "url": url })).await;
        assert_eq!(status, 400, "{url:?}: {body}");
    }
    assert_eq!(
        service.json("/api/clones").await,
        json!([]),
        "a refused start leaves no job"
    );
    service.stop().await;
}

#[tokio::test]
async fn a_running_clone_is_cancelled_then_retried_and_the_others_are_refused() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let (url, server, stop, connections) = stalled();
    let chosen = dir.path().join("stalled-dest");

    let (status, started) = service
        .send(
            "/api/clones",
            json!({ "url": url, "path": chosen.to_string_lossy() }),
        )
        .await;
    assert_eq!(status, 202, "{started}");
    let id = started["id"].as_str().unwrap().to_owned();
    assert_eq!(job(&service, &id).await["state"], "running");

    // A running clone cannot be retried; an unknown one is not found for both actions.
    let (status, body) = service
        .send(&format!("/api/clones/{id}/retry"), json!({}))
        .await;
    assert_eq!(status, 400, "{body}");
    for action in ["cancel", "retry"] {
        let (status, body) = service
            .send(&format!("/api/clones/nope/{action}"), json!({}))
            .await;
        assert_eq!(status, 404, "{action}: {body}");
    }

    // Git connects only after the staging folder exists, so cancelling after this exercises its cleanup.
    connections
        .recv_timeout(Duration::from_secs(20))
        .expect("the clone never reached the remote");
    let (status, _) = service
        .send(&format!("/api/clones/{id}/cancel"), json!({}))
        .await;
    assert_eq!(status, 202);
    let cancelled = until(&service, &id, "cancelled").await;
    assert_eq!(cancelled["project"], Value::Null, "{cancelled}");
    assert!(!chosen.exists(), "a cancelled clone leaves no folder");
    // Nothing is left half-written beside it either.
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".incoming-")
        })
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // A cancelled clone is not running, so it cannot be cancelled again.
    let (status, body) = service
        .send(&format!("/api/clones/{id}/cancel"), json!({}))
        .await;
    assert_eq!(status, 400, "{body}");

    // Retry runs the same job again: it is running under the same id, with no error.
    let (status, again) = service
        .send(&format!("/api/clones/{id}/retry"), json!({}))
        .await;
    assert_eq!(status, 202, "{again}");
    assert_eq!(again["id"], id.as_str());
    assert_eq!(again["state"], "running");
    assert_eq!(
        service.json("/api/clones").await.as_array().unwrap().len(),
        1
    );
    // Git connects only after the staging folder exists, so cancelling the retried attempt after this exercises its cleanup.
    connections
        .recv_timeout(Duration::from_secs(20))
        .expect("the clone never reached the remote");
    let (status, _) = service
        .send(&format!("/api/clones/{id}/cancel"), json!({}))
        .await;
    assert_eq!(status, 202);
    until(&service, &id, "cancelled").await;

    stop.send(()).unwrap();
    server.join().unwrap();
    service.stop().await;
}

#[tokio::test]
async fn a_failed_clone_retries_to_done_once_its_source_is_a_repository_and_a_done_one_cannot() {
    let dir = TempDir::new();
    let source = dir.path().join("upstream");
    std::fs::create_dir_all(&source).unwrap();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let chosen = dir.path().join("later");

    let (status, started) = service
        .send(
            "/api/clones",
            json!({ "url": source.to_string_lossy(), "path": chosen.to_string_lossy() }),
        )
        .await;
    assert_eq!(status, 202, "{started}");
    let id = started["id"].as_str().unwrap().to_owned();
    let failed = until(&service, &id, "failed").await;
    assert!(failed["error"].is_string(), "{failed}");
    assert!(!chosen.exists(), "a failed clone leaves no folder");

    upstream(&source);
    let (status, again) = service
        .send(&format!("/api/clones/{id}/retry"), json!({}))
        .await;
    assert_eq!(status, 202, "{again}");
    assert_eq!(again["error"], Value::Null, "{again}");
    let done = until(&service, &id, "done").await;
    assert_eq!(done["error"], Value::Null, "{done}");
    assert!(chosen.join("a.txt").exists());
    assert_eq!(
        support::canonical(done["project"]["path"].as_str().unwrap()),
        support::canonical(&chosen)
    );

    let (status, body) = service
        .send(&format!("/api/clones/{id}/retry"), json!({}))
        .await;
    assert_eq!(status, 400, "{body}");
    let (status, body) = service
        .send(&format!("/api/clones/{id}/cancel"), json!({}))
        .await;
    assert_eq!(status, 400, "{body}");
    service.stop().await;
}

#[tokio::test]
async fn publishing_is_refused_before_any_forge_is_asked() {
    let dir = TempDir::new();
    let repo = dir.path().join("work");
    upstream(&repo);
    let service = Service::start(&dir.path().join("data"), Options::default());
    let untrusted = service.project(&repo, false).await;
    let publish = |id: String, body: Value| {
        let service = &service;
        async move {
            service
                .send(&format!("/api/projects/{id}/publish"), body)
                .await
        }
    };

    let (status, body) = publish("nope".into(), json!({ "private": true })).await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = publish(untrusted.clone(), json!({ "private": true })).await;
    assert_eq!(status, 403, "{body}");

    let (status, body) = service
        .send(&format!("/api/projects/{untrusted}/trust"), json!({}))
        .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = publish(
        untrusted.clone(),
        json!({ "private": true, "name": "-bad" }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    let (status, body) = publish(
        untrusted.clone(),
        json!({ "private": true, "forge": "bitbucket" }),
    )
    .await;
    assert_eq!(status, 422, "{body}");

    // A project that already has a remote is not published again.
    run_git(
        &repo,
        &["remote", "add", "origin", "https://example.invalid/x.git"],
    );
    let (status, body) = publish(untrusted.clone(), json!({ "private": false })).await;
    assert_eq!(status, 400, "{body}");
    assert!(body.to_string().contains("already has a remote"), "{body}");
    service.stop().await;
}
