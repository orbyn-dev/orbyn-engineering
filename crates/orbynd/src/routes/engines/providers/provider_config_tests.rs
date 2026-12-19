use std::path::PathBuf;
use std::sync::Arc;

use orbyn_core::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use super::super::fixture::{self, TempDir};

const KEY: &str = "the-key";
const SECRET: &str = "sk-ant-very-secret-value";

struct Served {
    inner: fixture::Served,
    provider_home: PathBuf,
}

async fn serve(name: &str, remote: bool) -> Served {
    let folder = TempDir::new(&format!("orbynd-provider-config-{name}"));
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
    let inner =
        fixture::serve_with_core(core, folder, fixture::person_access(KEY), remote, "token");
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

    fn codex_config(&self) -> PathBuf {
        self.provider_home.join(".codex").join("config.toml")
    }

    fn temp_files(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut stack = vec![self.provider_home.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if entry.file_name().to_string_lossy().ends_with(".tmp") {
                    found.push(path.to_string_lossy().into_owned());
                }
            }
        }
        found
    }
}

const CODEX_FILE: &str = "# Codex profile, kept by hand.\n\
model = \"gpt-6-astra\" # base model\n\
model_reasoning_effort = \"medium\"\n\
profile = \"work\"\n\
custom_setting = true\n\n[profiles.work]\nmodel = \"gpt-6-mini\"\n";
#[tokio::test]
async fn codex_config_read_preview_write_conflict_and_reset_over_http() {
    let s = serve("codex", false).await;
    std::fs::create_dir_all(s.codex_config().parent().unwrap()).unwrap();
    std::fs::write(s.codex_config(), CODEX_FILE).unwrap();

    let (code, view, raw) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["engine"], "codex");
    assert_eq!(view["supported"], true);
    assert_eq!(view["format"], "toml");
    assert_eq!(view["active_profile"], "work");
    assert_eq!(
        view["preserved_fields"], 2,
        "custom_setting and the profiles table"
    );
    assert_eq!(view["applies"], "restart");
    let generation = view["generation"].as_str().expect("generation").to_owned();
    assert!(generation.starts_with("sha256:"), "{generation}");
    let model = view["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["key"] == "model")
        .unwrap();
    assert_eq!(model["effective"], "gpt-6-mini");
    assert_eq!(model["effective_source"], "harness_profile_named");
    assert_eq!(model["profile_base"], "gpt-6-astra");

    let preview_body = json!({ "edits": [{ "key": "model", "value": "gpt-6-max" }] });
    let (code, preview, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/preview",
            Some(preview_body.clone()),
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(preview["config"]["generation"], generation);
    assert_eq!(preview["changes"][0]["before"], "gpt-6-mini");
    assert_eq!(preview["changes"][0]["after"], "gpt-6-max");
    assert_eq!(preview["preserves_comments"], true);
    assert_eq!(preview["preserves_unknown_fields"], true);
    assert_eq!(
        std::fs::read_to_string(s.codex_config()).unwrap(),
        CODEX_FILE
    );

    // A write is the person's and needs the desktop key.
    let write_body = json!({
        "edits": [{ "key": "model", "value": "gpt-6-max" }],
        "expected_generation": generation,
    });
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/codex/config",
            Some(write_body.clone()),
            false,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "person_required");

    // A stale generation is refused and writes nothing.
    let stale = json!({
        "edits": [{ "key": "model", "value": "gpt-6-max" }],
        "expected_generation": "sha256:stale",
    });
    let (code, body, raw) = s
        .call("PUT", "/api/engines/codex/config", Some(stale), true)
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "config_conflict");
    assert_eq!(
        std::fs::read_to_string(s.codex_config()).unwrap(),
        CODEX_FILE
    );

    let (code, result, raw) = s
        .call("PUT", "/api/engines/codex/config", Some(write_body), true)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(result["unchanged"], false);
    assert_eq!(result["prior_generation"], generation);
    let after = std::fs::read_to_string(s.codex_config()).unwrap();
    assert!(after.contains("# Codex profile, kept by hand."), "{after}");
    assert!(after.contains("custom_setting = true"), "{after}");
    assert!(after.contains("model = \"gpt-6-max\""), "{after}");
    assert!(s.temp_files().is_empty(), "{:?}", s.temp_files());

    // Reset returns managed keys to defaults, keeping comments and unknown fields.
    let next = result["config"]["generation"].as_str().unwrap().to_owned();
    let (code, reset, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/reset",
            Some(json!({ "expected_generation": next })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(reset["unchanged"], false);
    let reset_file = std::fs::read_to_string(s.codex_config()).unwrap();
    assert!(!reset_file.contains("gpt-6"), "{reset_file}");
    assert!(reset_file.contains("custom_setting = true"), "{reset_file}");
    assert!(
        reset_file.contains("# Codex profile, kept by hand."),
        "{reset_file}"
    );
    let model = reset["config"]["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["key"] == "model")
        .unwrap();
    assert_eq!(model["effective_source"], "provider_default");
    assert!(
        model.get("effective").is_none(),
        "no effective model after reset: {model}"
    );
}
#[tokio::test]
async fn claude_instance_config_preserves_unknown_fields_and_refuses_a_locked_value() {
    let s = serve("claude", false).await;
    let config_dir = s.provider_home.join("claude-work");
    std::fs::create_dir_all(&config_dir).unwrap();
    let settings = config_dir.join("settings.json");
    let original = json!({
        "model": "claude-sonnet-4",
        "env": { "ANTHROPIC_API_KEY": SECRET },
        "permissions": { "allow": ["Bash(ls)"] }
    });
    std::fs::write(&settings, serde_json::to_string_pretty(&original).unwrap()).unwrap();
    let (code, _, raw) = s
        .call(
            "PUT",
            "/api/preferences",
            Some(json!({ "values": { "provider_instances": [{
                "id": "claude-work",
                "driver": "claude",
                "config_dir": config_dir.to_string_lossy(),
            }] } })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");

    let (code, view, raw) = s
        .call("GET", "/api/engines/claude-work/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["supported"], true);
    assert_eq!(view["format"], "json");
    assert_eq!(view["connection"], "claude-work");
    assert_eq!(view["preserved_fields"], 2);
    assert!(
        !raw.contains(SECRET),
        "a secret in the profile never leaves: {raw}"
    );
    assert!(
        !raw.contains("permissions"),
        "unknown keys stay out of the view: {raw}"
    );
    let generation = view["generation"].as_str().unwrap().to_owned();

    // A managed policy file locks the value, and an edit is refused without touching the file.
    let managed = s.provider_home.join("managed-settings.json");
    std::fs::write(&managed, json!({ "model": "managed-model" }).to_string()).unwrap();
    let (code, locked, raw) = s
        .call("GET", "/api/engines/claude-work/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    let model = locked["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["key"] == "model")
        .unwrap();
    assert_eq!(model["effective"], "managed-model");
    assert_eq!(model["effective_source"], "managed_policy");
    assert_eq!(locked["managed_keys"][0]["editable"], false);
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/claude-work/config",
            Some(json!({
                "edits": [{ "key": "model", "value": "claude-opus-4" }],
                "expected_generation": generation,
            })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "config_locked");
    let on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(on_disk["model"], "claude-sonnet-4");

    std::fs::remove_file(&managed).unwrap();
    let (code, result, raw) = s
        .call(
            "PUT",
            "/api/engines/claude-work/config",
            Some(json!({
                "edits": [{ "key": "model", "value": "claude-opus-4" }],
                "expected_generation": generation,
            })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(result["unchanged"], false);
    let written: Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(written["model"], "claude-opus-4");
    assert_eq!(written["env"]["ANTHROPIC_API_KEY"], SECRET);
    assert_eq!(written["permissions"]["allow"][0], "Bash(ls)");
}
#[tokio::test]
async fn unsupported_providers_report_reopen_native_and_refuse_edits() {
    let s = serve("unsupported", false).await;
    let (code, deepseek, raw) = s
        .call("GET", "/api/engines/deepseek/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(deepseek["supported"], false);
    assert_eq!(deepseek["unsupported"]["reopen_native"], true);
    assert!(
        deepseek["unsupported"]["reason"]
            .as_str()
            .unwrap()
            .contains("does not edit DeepSeek Harness's configuration yet")
    );

    let (code, opencode, raw) = s
        .call("GET", "/api/engines/opencode/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(opencode["supported"], false);
    assert_eq!(opencode["unsupported"]["reopen_native"], true);
    assert!(opencode["unsupported"]["reopen_hint"].is_string());
    assert!(opencode.get("path").is_none());

    let body =
        json!({ "edits": [{ "key": "model", "value": "x" }], "expected_generation": "absent" });
    let (code, refused, raw) = s
        .call("PUT", "/api/engines/opencode/config", Some(body), true)
        .await;
    assert_eq!(code, 422, "{raw}");
    assert_eq!(refused["code"], "unsupported");
    let (code, refused, raw) = s
        .call(
            "POST",
            "/api/engines/opencode/config/reset",
            Some(json!({ "expected_generation": "absent" })),
            true,
        )
        .await;
    assert_eq!(code, 422, "{raw}");
    assert_eq!(refused["code"], "unsupported");
    let (code, refused, raw) = s
        .call(
            "POST",
            "/api/engines/opencode/config/preview",
            Some(json!({ "edits": [] })),
            false,
        )
        .await;
    assert_eq!(code, 422, "{raw}");
    assert_eq!(refused["code"], "unsupported");

    let (code, missing, raw) = s
        .call("GET", "/api/engines/not-an-engine/config", None, false)
        .await;
    assert_eq!(code, 404, "{raw}");
    assert_eq!(missing["code"], "not_found");
}
#[tokio::test]
async fn remote_writes_are_refused_and_an_unreadable_profile_is_reported() {
    let remote = serve("remote", true).await;
    std::fs::create_dir_all(remote.codex_config().parent().unwrap()).unwrap();
    std::fs::write(remote.codex_config(), CODEX_FILE).unwrap();
    let (code, body, raw) = remote
        .call(
            "PUT",
            "/api/engines/codex/config",
            Some(json!({ "edits": [], "expected_generation": "absent" })),
            true,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "local_only");

    let local = serve("unreadable", false).await;
    std::fs::create_dir_all(local.codex_config().parent().unwrap()).unwrap();
    std::fs::write(local.codex_config(), "model = [not valid").unwrap();
    let (code, view, raw) = local
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["supported"], false);
    assert_eq!(view["unsupported"]["reopen_native"], true);
    assert!(
        view["unsupported"]["reason"]
            .as_str()
            .unwrap()
            .contains("not valid TOML")
    );
    let (code, refused, raw) = local
        .call(
            "PUT",
            "/api/engines/codex/config",
            Some(json!({ "edits": [{ "key": "model", "value": "x" }], "expected_generation": "absent" })),
            true,
        )
        .await;
    assert_eq!(code, 422, "{raw}");
    assert_eq!(refused["code"], "unsupported");
    assert_eq!(
        std::fs::read_to_string(local.codex_config()).unwrap(),
        "model = [not valid"
    );
}
#[tokio::test]
async fn a_previous_version_is_shown_restored_and_refused_when_stale_or_unsupported() {
    let s = serve("restore", false).await;
    std::fs::create_dir_all(s.codex_config().parent().unwrap()).unwrap();
    std::fs::write(s.codex_config(), CODEX_FILE).unwrap();
    let (code, before, raw) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert!(
        before.get("previous").is_none(),
        "nothing has been replaced yet"
    );
    let gen0 = before["generation"].as_str().unwrap().to_owned();

    // A write keeps the replaced version and reports it as metadata only.
    let (code, written, raw) = s
        .call(
            "PUT",
            "/api/engines/codex/config",
            Some(json!({
                "edits": [{ "key": "model", "value": "gpt-6-max" }],
                "expected_generation": gen0,
            })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    let gen1 = written["config"]["generation"].as_str().unwrap().to_owned();
    let previous = &written["config"]["previous"];
    assert_eq!(previous["generation"], gen1);
    assert!(previous["written_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        previous["sha256"].as_str().unwrap(),
        orbyn_core::util::sha256_hex(CODEX_FILE.as_bytes()),
        "the hash names the replaced bytes"
    );
    let (_, shown, _) = s
        .call("GET", "/api/engines/codex/config", None, false)
        .await;
    assert_eq!(shown["previous"]["sha256"], previous["sha256"]);
    let shown_text = shown.to_string();
    assert!(
        !shown_text.contains("kept by hand"),
        "prior bytes are not returned"
    );
    assert!(
        !shown_text.contains("work profile"),
        "prior bytes are not returned"
    );

    // The restore route is the person's and local only.
    let (code, body, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/restore",
            Some(json!({ "expected_generation": gen1 })),
            false,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "person_required");
    let remote = serve("restore-remote", true).await;
    std::fs::create_dir_all(remote.codex_config().parent().unwrap()).unwrap();
    std::fs::write(remote.codex_config(), CODEX_FILE).unwrap();
    let (code, body, raw) = remote
        .call(
            "POST",
            "/api/engines/codex/config/restore",
            Some(json!({ "expected_generation": "absent" })),
            true,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "local_only");

    // A stale generation is a conflict: nothing is restored and the snapshot stays.
    let (code, body, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/restore",
            Some(json!({ "expected_generation": gen0 })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "config_conflict");
    assert_eq!(body["detail"]["current_generation"], gen1);
    assert_eq!(body["detail"]["expected_generation"], gen0);
    let after_conflict = std::fs::read_to_string(s.codex_config()).unwrap();
    assert!(after_conflict.contains("gpt-6-max"), "{after_conflict}");
    assert!(!after_conflict.contains("gpt-6-mini"));

    // Restoring writes the exact prior file back and consumes the snapshot.
    let (code, restored, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/restore",
            Some(json!({ "expected_generation": gen1 })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(restored["unchanged"], false);
    assert_eq!(restored["prior_generation"], gen1);
    assert_eq!(restored["config"]["generation"], gen0);
    assert!(restored["config"].get("previous").is_none());
    assert_eq!(
        std::fs::read_to_string(s.codex_config()).unwrap(),
        CODEX_FILE
    );
    let model = restored["config"]["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["key"] == "model")
        .unwrap();
    assert_eq!(
        model["effective"], "gpt-6-mini",
        "the restored active profile applies"
    );
    assert_eq!(
        std::fs::read_to_string(s.codex_config())
            .unwrap()
            .matches("kept by hand")
            .count(),
        1,
        "comments survive the restore"
    );
    // Nothing is left to restore; an unsupported provider names itself instead.
    let (code, body, raw) = s
        .call(
            "POST",
            "/api/engines/codex/config/restore",
            Some(json!({ "expected_generation": gen0 })),
            true,
        )
        .await;
    assert_eq!(code, 404, "{raw}");
    assert_eq!(body["code"], "no_previous_version");
    let (code, body, raw) = s
        .call(
            "POST",
            "/api/engines/deepseek/config/restore",
            Some(json!({ "expected_generation": "absent" })),
            true,
        )
        .await;
    assert_eq!(code, 422, "{raw}");
    assert_eq!(body["code"], "unsupported");
}
#[tokio::test]
async fn a_codex_connection_endpoint_is_noted_in_config_readback() {
    let s = serve("codex-endpoint", false).await;
    std::fs::create_dir_all(s.codex_config().parent().unwrap()).unwrap();
    std::fs::write(s.codex_config(), CODEX_FILE).unwrap();
    let (code, _, raw) = s
        .call(
            "PUT",
            "/api/preferences",
            Some(json!({ "values": { "provider_instances": [{
                "id": "codex-work",
                "driver": "codex",
                "server_url": "https://codex.example",
            }] } })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    let (code, view, raw) = s
        .call("GET", "/api/engines/codex-work/config", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["connection"], "codex-work");
    assert!(
        view["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note.as_str().unwrap().contains("openai_base_url")),
        "the readback explains that the declared endpoint overrides the profile's endpoint: {raw}"
    );
}
