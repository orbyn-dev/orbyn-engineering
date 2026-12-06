//! `POST /api/crew/tasks/{id}/prove-head` over HTTP: the Preview gate, the credential, the remote refusal and the answers that come
//! before the forge is asked (an unknown task, a task with no pull request). What the proof itself does, with a real pull request
//! head and real checks, is `orbyn-core`'s `crew::tests::prove_head`.

use std::path::PathBuf;
use std::sync::Arc;

use orbyn_core::crew::fixtures::git;
use orbyn_core::crew::rerun::fixtures::task_in;
use orbyn_core::{Core, CoreConfig};
use serde_json::Value;
use tokio::net::TcpListener;

use super::router;
use crate::http::AppState;
use crate::http::access::Access;

struct Served {
    port: u16,
    core: Arc<Core>,
    dir: PathBuf,
}

async fn serve(name: &str, preview: bool, remote: bool) -> Served {
    let dir = std::env::temp_dir().join(format!("orbynd-prove-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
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
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    Served { port, core, dir }
}

impl Served {
    /// A repository with one commit, as a checkout.
    fn checkout(&self, name: &str) -> PathBuf {
        let repo = self.dir.join(name);
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "base"]);
        repo
    }

    async fn prove_as(&self, id: &str, token: Option<&str>) -> (u16, Value) {
        let url = format!(
            "http://127.0.0.1:{}/api/crew/tasks/{id}/prove-head",
            self.port
        );
        let mut request = reqwest::Client::new().post(url);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn prove(&self, id: &str) -> (u16, Value) {
        self.prove_as(id, Some("token")).await
    }

    fn audit(&self, prefix: &str) -> Vec<String> {
        let mut rows = self.core.store.list_audit(None, 200).unwrap();
        rows.reverse();
        rows.into_iter()
            .map(|row| row.action)
            .filter(|action| action.starts_with(prefix))
            .collect()
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test]
async fn runpage_stale_with_the_flag_off_the_route_is_not_found_and_writes_nothing() {
    let app = serve("off", false, false).await;
    let (status, body) = app.prove("task-1").await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    assert!(app.audit("crew.task").is_empty());
}

#[tokio::test]
async fn runpage_stale_the_credential_is_needed_and_a_remote_viewer_is_refused() {
    let app = serve("who", true, false).await;
    let repo = app.checkout("repo");
    let id = task_in(&app.core, &repo, &["touch ran"], "passed").await;
    assert_eq!(app.prove_as(&id, None).await.0, 401);
    assert_eq!(app.prove_as(&id, Some("wrong")).await.0, 401);

    let remote = serve("remote", true, true).await;
    let repo = remote.checkout("repo");
    let id = task_in(&remote.core, &repo, &["touch ran"], "passed").await;
    let (status, body) = remote.prove(&id).await;
    assert_eq!((status, body["code"].as_str()), (403, Some("local_only")));
    assert!(!repo.join("ran").exists(), "a remote caller ran a command");
    assert!(remote.audit("crew.task").is_empty());
}

#[tokio::test]
async fn runpage_stale_an_unknown_task_and_a_task_with_no_pull_request_are_refused_before_anything_is_written()
 {
    let app = serve("input", true, false).await;
    let (status, body) = app.prove("no-such-task").await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let repo = app.checkout("repo");
    let id = task_in(&app.core, &repo, &["touch ran"], "passed").await;
    let (status, body) = app.prove(&id).await;
    assert_eq!((status, body["code"].as_str()), (422, Some("unsupported")));
    assert!(!repo.join("ran").exists(), "a command ran");
    assert!(
        app.audit("crew.task").is_empty(),
        "a refused request wrote a row"
    );
}
