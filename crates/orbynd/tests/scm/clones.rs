//! The background clone list through the real service (`GET /api/clones`, R13 ProjectClones). The list is the stream's
//! stand-in: the web client polls it while a job runs, so the read has to answer a started job, then the finished one with
//! its project, and a clone that cannot run as failed with a sentence. A cancelled clone is read as cancelled.

use crate::support;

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

async fn settled(service: &Service, id: &str) -> Value {
    for _ in 0..400 {
        let read = job(service, id).await;
        if read["state"] != "running" {
            return read;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the clone never settled: {}", job(service, id).await);
}

#[tokio::test]
async fn a_started_clone_is_listed_and_settles_with_its_project_or_its_error() {
    let dir = TempDir::new();
    let source = dir.path().join("upstream");
    upstream(&source);
    let service = Service::start(&dir.path().join("data"), Options::default());
    assert_eq!(service.json("/api/clones").await, json!([]));

    let chosen = dir.path().join("chosen");
    let (status, started) = service
        .send(
            "/api/clones",
            json!({ "url": source.to_string_lossy(), "path": chosen.to_string_lossy() }),
        )
        .await;
    assert_eq!(status, 202, "{started}");
    let id = started["id"].as_str().expect("a job id").to_owned();
    // The job is listed from the moment it starts, under the id the start answered.
    assert_eq!(
        job(&service, &id).await["url"],
        source.to_string_lossy().as_ref()
    );
    let done = settled(&service, &id).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["error"], Value::Null, "{done}");
    assert!(chosen.join("a.txt").exists(), "the clone wrote its files");
    assert_eq!(
        support::canonical(done["project"]["path"].as_str().unwrap()),
        support::canonical(&chosen),
        "{done}"
    );

    // A source that is not a repository fails with a sentence and no project.
    let missing = dir.path().join("not-a-repo");
    std::fs::create_dir_all(&missing).unwrap();
    let (status, failing) = service
        .send(
            "/api/clones",
            json!({ "url": missing.to_string_lossy(), "path": dir.path().join("other").to_string_lossy() }),
        )
        .await;
    assert_eq!(status, 202, "{failing}");
    let failed = settled(&service, failing["id"].as_str().unwrap()).await;
    assert_eq!(failed["state"], "failed", "{failed}");
    assert!(failed["error"].is_string(), "{failed}");
    assert_eq!(failed["project"], Value::Null, "{failed}");
    service.stop().await;
}
