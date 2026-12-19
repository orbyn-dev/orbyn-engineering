use std::sync::Arc;

use orbyn_core::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use super::super::fixture::{self, TempDir};

const KEY: &str = "the-key";

struct Served {
    inner: fixture::Served,
}

async fn serve(name: &str, remote: bool) -> Served {
    let folder = TempDir::new(&format!("orbynd-provider-executable-{name}"));
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    config.engines.claude_program = folder
        .path()
        .join("no-claude")
        .to_string_lossy()
        .into_owned();
    config.engines.codex_program = folder
        .path()
        .join("no-codex")
        .to_string_lossy()
        .into_owned();
    let memory = Arc::new(MemoryBackend::default());
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_credentials(Credentials::new(memory, DEV_SERVICE)),
    );
    let inner =
        fixture::serve_with_core(core, folder, fixture::person_access(KEY), remote, "token");
    Served { inner }
}

impl Served {
    async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        person: bool,
    ) -> (u16, Value, String) {
        self.inner
            .call_raw(
                method,
                path,
                body,
                Some("token"),
                person.then_some(KEY),
                None,
            )
            .await
    }

    fn abs(&self, name: &str) -> String {
        self.inner.dir.join(name).to_string_lossy().into_owned()
    }

    async fn engine(&self, id: &str) -> Value {
        let (code, list, raw) = self.call("GET", "/api/engines", None, false).await;
        assert_eq!(code, 200, "{raw}");
        list.as_array()
            .expect("engine list")
            .iter()
            .find(|entry| entry["id"] == id)
            .unwrap_or_else(|| panic!("no engine {id} in {list}"))
            .clone()
    }
}

#[tokio::test]
async fn an_override_is_saved_validated_and_explained_in_provider_status() {
    let s = serve("missing", false).await;
    let missing = s.abs("no-such-claude");

    let (code, view, raw) = s
        .call(
            "PUT",
            "/api/engines/claude/executable",
            Some(json!({ "path": missing })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["engine"], "claude");
    assert_eq!(view["runtime"]["source"], "external");
    assert_eq!(view["runtime"]["path"], missing);
    assert_eq!(view["override_path"], missing);
    assert_eq!(view["validation"], "missing");
    assert!(view["explanation"].as_str().unwrap().contains(&missing));

    // The provider list says why the chosen program failed, naming the path.
    let claude = s.engine("claude").await;
    assert_eq!(claude["installed"], false);
    let problem = claude["problem"]
        .as_str()
        .expect("a broken override explains itself");
    assert!(problem.contains(&missing), "{problem}");

    // A changed override needs the path the caller read.
    let other = s.abs("other-claude");
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/claude/executable",
            Some(json!({ "path": other, "expected_current": "some-other" })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "executable_conflict");
    assert_eq!(body["detail"]["current"], missing);
    let (_, still, _) = s
        .call("GET", "/api/engines/claude/executable", None, false)
        .await;
    assert_eq!(still["override_path"], missing);

    // A file that exists but is not a program is kept and reported, not ignored.
    let plain = s.abs("not-a-program.txt");
    std::fs::write(&plain, "not a program").unwrap();
    let (code, view, raw) = s
        .call(
            "PUT",
            "/api/engines/claude/executable",
            Some(json!({ "path": plain, "expected_current": missing })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["override_path"], plain);
    assert_eq!(view["validation"], "not_executable");
    assert!(view["explanation"].as_str().unwrap().contains("not"));

    // A relative or empty path is refused before anything is saved.
    for bad in ["relative/claude", ""] {
        let (code, body, raw) = s
            .call(
                "PUT",
                "/api/engines/claude/executable",
                Some(json!({ "path": bad })),
                true,
            )
            .await;
        assert_eq!(code, 422, "{raw}");
        assert_eq!(body["code"], "invalid_executable");
    }

    // Clearing returns the connection to Orbyn's default location.
    let (code, cleared, raw) = s
        .call("DELETE", "/api/engines/claude/executable", None, true)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert!(cleared.get("override_path").is_none());
    assert_eq!(cleared["validation"], "missing");
    let claude = s.engine("claude").await;
    assert!(
        claude["problem"]
            .as_str()
            .is_none_or(|problem| !problem.contains(&plain)),
        "the old override is no longer explained: {}",
        claude["problem"]
    );
}

#[tokio::test]
async fn a_connection_override_wins_over_its_base_and_clearing_falls_back_to_it() {
    let s = serve("precedence", false).await;
    let (code, _, raw) = s
        .call(
            "PUT",
            "/api/preferences",
            Some(json!({ "values": { "provider_instances": [{
                "id": "claude-work",
                "driver": "claude",
                "base_url": "http://127.0.0.1:1",
            }] } })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    let base = s.abs("base-claude");
    let work = s.abs("work-claude");

    let (code, view, raw) = s
        .call(
            "PUT",
            "/api/engines/claude/executable",
            Some(json!({ "path": base })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["override_path"], base);

    // The named connection inherits the base override until it has its own.
    let (code, view, raw) = s
        .call("GET", "/api/engines/claude-work/executable", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["engine"], "claude-work");
    assert_eq!(view["override_path"], base);
    assert_eq!(view["runtime"]["path"], base);

    let (code, view, raw) = s
        .call(
            "PUT",
            "/api/engines/claude-work/executable",
            Some(json!({ "path": work, "expected_current": base })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["override_path"], work);
    let (_, view, _) = s
        .call("GET", "/api/engines/claude/executable", None, false)
        .await;
    assert_eq!(
        view["override_path"], base,
        "the base override is unchanged"
    );
    let instance = s.engine("claude-work").await;
    assert!(
        instance["problem"]
            .as_str()
            .is_some_and(|problem| problem.contains(&work)),
        "the connection's own override is what the probe ran: {}",
        instance["problem"]
    );

    // Deleting the connection override falls back to its base, then deleting the base clears it.
    let (code, view, raw) = s
        .call("DELETE", "/api/engines/claude-work/executable", None, true)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["override_path"], base);
    let (code, view, raw) = s
        .call("DELETE", "/api/engines/claude/executable", None, true)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert!(view.get("override_path").is_none());
    let (_, view, _) = s
        .call("GET", "/api/engines/claude-work/executable", None, false)
        .await;
    assert!(view.get("override_path").is_none());
}

#[tokio::test]
async fn deepseek_accepts_an_override_and_writes_are_local_person_only() {
    let s = serve("guards", false).await;
    let path = s.abs("some-dsh");
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/deepseek/executable",
            Some(json!({ "path": path })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(body["engine"], "deepseek");
    assert_eq!(body["runtime"]["source"], "external");
    assert_eq!(body["override_path"], path);
    assert_eq!(body["validation"], "missing");
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/deepseek/executable",
            Some(json!({ "path": path })),
            false,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "person_required");

    let remote = serve("remote", true).await;
    let (code, body, raw) = remote
        .call(
            "PUT",
            "/api/engines/claude/executable",
            Some(json!({ "path": remote.abs("x") })),
            true,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "local_only");

    let (code, body, raw) = s
        .call("GET", "/api/engines/not-an-engine/executable", None, false)
        .await;
    assert_eq!(code, 404, "{raw}");
    assert_eq!(body["code"], "not_found");
}
