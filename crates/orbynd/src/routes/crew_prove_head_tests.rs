//! `POST /api/crew/tasks/{id}/prove-head` over HTTP: the Preview gate, the credential, the remote refusal and the answers that come
//! before the forge is asked (an unknown task, a task with no pull request). What the proof itself does, with a real pull request
//! head and real checks, is `orbyn-core`'s `crew::tests::prove_head`.

use std::ops::Deref;
use std::path::PathBuf;

use orbyn_core::CoreConfig;
use orbyn_core::crew::fixtures::git;
use orbyn_core::crew::rerun::fixtures::task_in;
use serde_json::Value;

use super::fixture;

struct Served {
    inner: fixture::Served,
}

impl Deref for Served {
    type Target = fixture::Served;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

async fn serve(name: &str, preview: bool, remote: bool) -> Served {
    let inner = fixture::serve_configured(
        &format!("orbynd-prove-{name}"),
        remote,
        fixture::default_access(),
        "token",
        |dir, config| {
            *config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
            config.crew_preview = preview;
            config.crew_confine_workers = false;
        },
    );
    Served { inner }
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

    async fn prove(&self, id: &str) -> (u16, Value) {
        self.inner
            .post(&format!("/api/crew/tasks/{id}/prove-head"))
            .await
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
