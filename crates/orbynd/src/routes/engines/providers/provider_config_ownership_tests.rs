use std::path::PathBuf;
use std::sync::Arc;

use orbyn_core::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use super::super::fixture::{self, TempDir};

const KEY: &str = "the-key";

struct Served {
    inner: fixture::Served,
    provider_home: PathBuf,
}

async fn serve(name: &str) -> Served {
    let folder = TempDir::new(&format!("orbynd-codex-ownership-{name}"));
    let dir = folder.path().to_owned();
    let provider_home = dir.join("provider-home");
    std::fs::create_dir_all(&provider_home).unwrap();
    let mut config = CoreConfig::new(dir, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    config.provider_home = Some(provider_home.clone());
    let memory = Arc::new(MemoryBackend::default());
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_credentials(Credentials::new(memory, DEV_SERVICE)),
    );
    let inner = fixture::serve_with_core(core, folder, fixture::person_access(KEY), false, "token");
    Served {
        inner,
        provider_home,
    }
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

    fn shared_config(&self) -> PathBuf {
        self.provider_home.join(".codex").join("config.toml")
    }

    fn instance_config(&self, id: &str) -> PathBuf {
        self.provider_home
            .parent()
            .unwrap()
            .join("codex-homes")
            .join(id)
            .join("config.toml")
    }

    async fn add_codex_instance(&self, id: &str) {
        let (code, _, raw) = self
            .call(
                "PUT",
                "/api/preferences",
                Some(json!({ "values": { "provider_instances": [{
                    "id": id,
                    "driver": "codex",
                    "name": "Codex work",
                }] } })),
                true,
            )
            .await;
        assert_eq!(code, 200, "{raw}");
    }
}

const CODEX_FILE: &str = "model = \"gpt-6-astra\"\nmodel_reasoning_effort = \"medium\"\n";

#[tokio::test]
async fn a_codex_instance_edits_its_own_home_and_never_the_shared_file() {
    let s = serve("isolated").await;
    std::fs::create_dir_all(s.shared_config().parent().unwrap()).unwrap();
    std::fs::write(s.shared_config(), CODEX_FILE).unwrap();
    s.add_codex_instance("codex-work").await;

    let (code, view, raw) = s
        .call("GET", "/api/engines/codex-work/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["connection"], "codex-work");
    assert_eq!(view["shared"], false);
    assert!(
        view.get("shared_warning").is_none(),
        "an isolated instance has no shared warning: {raw}"
    );
    let path = view["path"].as_str().unwrap();
    assert!(
        std::path::Path::new(path).ends_with(
            std::path::Path::new("codex-homes")
                .join("codex-work")
                .join("config.toml")
        ),
        "{path}"
    );
    assert!(
        view["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note.as_str().unwrap().contains("own isolated Codex home")),
        "{raw}"
    );
    let generation = view["generation"].as_str().unwrap().to_owned();
    assert_eq!(view["managed_keys"][0]["editable"], true);

    let (code, applied, raw) = s
        .call(
            "PUT",
            "/api/engines/codex-work/config",
            Some(json!({
                "edits": [{ "key": "model", "value": "instance-model" }],
                "expected_generation": generation,
            })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(
        applied["config"]["values"][0]["effective"],
        "instance-model"
    );
    assert_eq!(
        std::fs::read_to_string(s.shared_config()).unwrap(),
        CODEX_FILE,
        "the shared file must not change"
    );
    let instance = std::fs::read_to_string(s.instance_config("codex-work")).unwrap();
    assert!(instance.contains("instance-model"), "{instance}");
    assert!(!instance.contains("gpt-6-astra"), "{instance}");

    // The base engine still reads and writes the shared file, now with a shared warning.
    let (code, base, raw) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(base["shared"], true);
    assert!(
        base["shared_warning"]
            .as_str()
            .unwrap()
            .contains("shared Codex config"),
        "{raw}"
    );
    assert_eq!(
        base["path"].as_str().unwrap(),
        s.shared_config().to_string_lossy()
    );
    assert_eq!(base["shared"], true);
}

#[tokio::test]
async fn a_codex_instance_that_cannot_be_isolated_is_read_only_and_never_edits_the_shared_file() {
    let s = serve("fallback").await;
    std::fs::create_dir_all(s.shared_config().parent().unwrap()).unwrap();
    std::fs::write(s.shared_config(), CODEX_FILE).unwrap();
    s.add_codex_instance("codex-work").await;
    let data_dir = s.provider_home.parent().unwrap();
    std::fs::create_dir_all(data_dir.join("codex-homes")).unwrap();
    // A file where the instance home should be makes materializing the shadow home fail.
    std::fs::write(
        data_dir.join("codex-homes").join("codex-work"),
        "not a folder",
    )
    .unwrap();

    let (code, view, raw) = s
        .call("GET", "/api/engines/codex-work/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["shared"], true);
    assert_eq!(view["read_only"], true);
    assert!(
        view["shared_warning"]
            .as_str()
            .unwrap()
            .contains("could not be isolated"),
        "{raw}"
    );
    assert!(
        view["read_only_reason"]
            .as_str()
            .unwrap()
            .contains("could not be isolated"),
        "{raw}"
    );
    assert!(
        view["managed_keys"]
            .as_array()
            .unwrap()
            .iter()
            .all(|key| key["editable"] == false)
    );
    let generation = view["generation"].as_str().unwrap().to_owned();
    let before = std::fs::read(s.shared_config()).unwrap();
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/codex-work/config",
            Some(json!({
                "edits": [{ "key": "model", "value": "other-model" }],
                "expected_generation": generation,
            })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "config_read_only");
    assert_eq!(
        std::fs::read(s.shared_config()).unwrap(),
        before,
        "the shared file must not change"
    );
}

#[tokio::test]
async fn codex_admin_locks_and_unreadable_requirements_over_http() {
    let s = serve("admin").await;
    std::fs::create_dir_all(s.shared_config().parent().unwrap()).unwrap();
    std::fs::write(s.shared_config(), CODEX_FILE).unwrap();
    let requirements = s.provider_home.join("codex-requirements.toml");
    std::fs::write(&requirements, "model = \"admin-model\"\n").unwrap();

    let (code, view, raw) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["shared"], true);
    assert!(
        view["shared_warning"]
            .as_str()
            .unwrap()
            .contains("shared Codex config"),
        "{raw}"
    );
    let model = view["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["key"] == "model")
        .unwrap();
    assert_eq!(model["effective"], "admin-model");
    assert_eq!(model["locked_by"], "Codex admin requirements");
    assert_eq!(view["managed_keys"][0]["editable"], false);
    assert_eq!(view["managed_keys"][1]["editable"], true);
    assert_eq!(view["read_only"], false);
    let generation = view["generation"].as_str().unwrap().to_owned();
    let before = std::fs::read(s.shared_config()).unwrap();
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/codex/config",
            Some(json!({
                "edits": [{ "key": "model", "value": "other-model" }],
                "expected_generation": generation,
            })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "config_locked");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("Codex admin requirements"),
        "{raw}"
    );
    assert_eq!(std::fs::read(s.shared_config()).unwrap(), before);

    // An unreadable admin file makes every lock unknown and refuses all edits.
    std::fs::write(&requirements, "[not toml").unwrap();
    let (code, view, raw) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["locks_unknown"], true);
    assert_eq!(view["read_only"], true);
    assert!(
        view["read_only_reason"]
            .as_str()
            .unwrap()
            .contains("could not be read"),
        "{raw}"
    );
    assert!(
        view["managed_keys"]
            .as_array()
            .unwrap()
            .iter()
            .all(|key| key["editable"] == false)
    );
    let generation = view["generation"].as_str().unwrap().to_owned();
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/codex/config",
            Some(json!({
                "edits": [{ "key": "model_reasoning_effort", "value": "high" }],
                "expected_generation": generation,
            })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "config_locks_unknown");
    assert_eq!(std::fs::read(s.shared_config()).unwrap(), before);

    std::fs::remove_file(&requirements).unwrap();
    let (code, view, raw) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["read_only"], false);
    assert!(
        view.get("locks_unknown").is_none(),
        "false is omitted on the wire: {raw}"
    );
    assert!(
        view["managed_keys"]
            .as_array()
            .unwrap()
            .iter()
            .all(|key| key["editable"] == true)
    );
}

#[tokio::test]
async fn model_favorites_are_per_account_keep_custom_and_stale_ids_and_clear_honestly() {
    let s = serve("model-favorites").await;
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/codex/models/favorites",
            Some(json!({ "favorites": ["gpt-6-astra", "custom-1", "stale-id"] })),
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(body["engine"], "codex");
    assert_eq!(
        body["favorites"],
        json!(["gpt-6-astra", "custom-1", "stale-id"])
    );
    let (code, body, raw) = s
        .call("GET", "/api/engines/codex/models/favorites", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(
        body["favorites"],
        json!(["gpt-6-astra", "custom-1", "stale-id"])
    );

    // A named connection keeps its own favourites; neither account borrows the other's.
    s.add_codex_instance("codex-work").await;
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/codex-work/models/favorites",
            Some(json!({ "favorites": ["instance-fav"] })),
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(body["favorites"], json!(["instance-fav"]));
    let (_, base, _) = s
        .call("GET", "/api/engines/codex/models/favorites", None, false)
        .await;
    assert_eq!(
        base["favorites"],
        json!(["gpt-6-astra", "custom-1", "stale-id"])
    );
    let (_, instance, _) = s
        .call(
            "GET",
            "/api/engines/codex-work/models/favorites",
            None,
            false,
        )
        .await;
    assert_eq!(instance["favorites"], json!(["instance-fav"]));

    // An empty list clears one account only; another account stays.
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/codex/models/favorites",
            Some(json!({ "favorites": [] })),
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(body["favorites"], json!([]));
    let (_, base, _) = s
        .call("GET", "/api/engines/codex/models/favorites", None, false)
        .await;
    assert_eq!(base["favorites"], json!([]));
    let (_, instance, _) = s
        .call(
            "GET",
            "/api/engines/codex-work/models/favorites",
            None,
            false,
        )
        .await;
    assert_eq!(instance["favorites"], json!(["instance-fav"]));

    // Limits and unusable IDs are refused without changing the saved list.
    let many: Vec<String> = (0..=100).map(|n| format!("model-{n}")).collect();
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/codex-work/models/favorites",
            Some(json!({ "favorites": many })),
            false,
        )
        .await;
    assert_eq!(code, 400, "{raw}");
    assert!(
        body["message"].as_str().unwrap().contains("at most 100"),
        "{raw}"
    );
    for bad in [json!(["  "]), json!(["a\u{0007}b"])] {
        let (code, _, raw) = s
            .call(
                "PUT",
                "/api/engines/codex-work/models/favorites",
                Some(json!({ "favorites": bad })),
                false,
            )
            .await;
        assert_eq!(code, 400, "{raw}");
    }
    let (_, instance, _) = s
        .call(
            "GET",
            "/api/engines/codex-work/models/favorites",
            None,
            false,
        )
        .await;
    assert_eq!(instance["favorites"], json!(["instance-fav"]));
}
