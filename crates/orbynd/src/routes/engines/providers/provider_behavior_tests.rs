use std::sync::Arc;

use orbyn_core::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
use orbyn_core::store::NewProject;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use super::super::fixture::{self, TempDir};

const KEY: &str = "the-key";

struct Served {
    inner: fixture::Served,
}

async fn serve(name: &str, remote: bool) -> Served {
    let folder = TempDir::new(&format!("orbynd-provider-behavior-{name}"));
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
    config.provider_home = Some(folder.path().join("provider-home"));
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

    fn add_project(&self, name: &str) -> String {
        let work = self.inner.dir.join(name);
        std::fs::create_dir_all(&work).unwrap();
        let path = work.to_string_lossy().into_owned();
        let project = self
            .inner
            .core
            .store
            .add_project(NewProject {
                path: &path,
                name,
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        project.id
    }
}

fn option<'a>(view: &'a Value, id: &str) -> &'a Value {
    view["options"]
        .as_array()
        .expect("options")
        .iter()
        .find(|option| option["id"] == id)
        .unwrap_or_else(|| panic!("no option {id} in {view}"))
}

fn layer(view: &Value, name: &str) -> Value {
    view["layers"]
        .as_array()
        .expect("layers")
        .iter()
        .find(|layer| layer["layer"] == name)
        .unwrap_or_else(|| panic!("no layer {name}"))
        .clone()
}

#[tokio::test]
async fn account_default_roundtrips_and_a_model_switch_invalidates_effort() {
    let s = serve("roundtrip", false).await;

    let (code, written, raw) = s
        .call(
            "PUT",
            "/api/engines/claude/behavior",
            Some(json!({ "model": "claude-sonnet-4", "effort": "high" })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(written["selection"]["model"], "claude-sonnet-4");
    assert_eq!(written["selection"]["effort"]["id"], "high");
    assert_eq!(written["selection"]["provider"], "claude");
    assert_eq!(written["requested"]["model"], "claude-sonnet-4");
    assert_eq!(written["requested"]["effort"], "high");
    assert!(
        written.get("confirmed").is_none(),
        "no turn has confirmed the new value yet"
    );
    let generation = written["generation"].as_str().unwrap().to_owned();
    assert!(generation.starts_with("sha256:"), "{generation}");

    let (code, view, raw) = s
        .call("GET", "/api/engines/claude/behavior", None, false)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(view["engine"], "claude");
    assert!(
        view.get("account").is_none(),
        "the built-in account has no instance id"
    );
    assert_eq!(view["model"], "claude-sonnet-4");
    assert_eq!(view["generation"], generation);
    assert_eq!(view["readback"], "unconfirmed");
    assert_eq!(view["applies"], "next_turn");
    assert_eq!(view["saved_unavailable"].as_array().map(Vec::len), None);
    let model = option(&view, "model");
    assert_eq!(model["requested"], "claude-sonnet-4");
    assert!(
        model.get("sent").is_none(),
        "no turn has run for this connection yet"
    );
    assert!(model.get("confirmed").is_none());
    assert_eq!(model["readback"], "unconfirmed");
    assert_eq!(model["applies"], "next_turn");
    let effort = option(&view, "effort");
    assert_eq!(effort["requested"], "high");
    assert_eq!(layer(&view, "account_default")["applied"], true);
    assert_eq!(layer(&view, "harness_default")["applied"], false);

    // A stale generation is refused and leaves the saved default untouched.
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/engines/claude/behavior",
            Some(json!({
                "model": "claude-opus-4",
                "expected_generation": "sha256:stale",
            })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "model_generation_stale");
    let (_, view, _) = s
        .call("GET", "/api/engines/claude/behavior", None, false)
        .await;
    assert_eq!(view["model"], "claude-sonnet-4");

    // Switching the model drops the old effort because effort belongs to a model.
    let (code, switched, raw) = s
        .call(
            "PUT",
            "/api/engines/claude/behavior",
            Some(json!({
                "model": "claude-opus-4",
                "expected_generation": generation,
            })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(switched["selection"]["model"], "claude-opus-4");
    assert!(
        switched["selection"].get("effort").is_none(),
        "the old effort was invalidated"
    );
    assert!(switched["requested"].get("effort").is_none());
    let (_, view, _) = s
        .call("GET", "/api/engines/claude/behavior", None, false)
        .await;
    assert_eq!(view["model"], "claude-opus-4");
    assert!(option(&view, "effort").get("requested").is_none());

    // Explicit Off is kept as Off, distinct from Default (an absent effort).
    let (code, off, raw) = s
        .call(
            "PUT",
            "/api/engines/claude/behavior",
            Some(json!({ "effort": "off" })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(off["selection"]["effort"]["id"], "off");
    let (_, view, _) = s
        .call("GET", "/api/engines/claude/behavior", None, false)
        .await;
    assert_eq!(option(&view, "effort")["requested"], "off");
    let (code, default, raw) = s
        .call(
            "PUT",
            "/api/engines/claude/behavior",
            Some(json!({ "effort": "default" })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert!(
        default["selection"].get("effort").is_none(),
        "Default is absent"
    );

    // Clearing returns the connection to the harness default.
    let (code, cleared, raw) = s
        .call("DELETE", "/api/engines/claude/behavior", None, true)
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(cleared["cleared"], true);
    let (_, view, _) = s
        .call("GET", "/api/engines/claude/behavior", None, false)
        .await;
    assert_eq!(view["generation"], "none");
    assert!(option(&view, "model").get("requested").is_none());
    assert_eq!(layer(&view, "harness_default")["applied"], true);
    assert_eq!(
        layer(&view, "harness_default")["selection"]["model"],
        option(&view, "model")["default"],
        "the harness default comes from the engine's own default model"
    );
}

#[tokio::test]
async fn project_role_defaults_resolve_in_the_precedence_chain() {
    let s = serve("roles", false).await;
    let project_id = s.add_project("project");

    let (code, saved, raw) = s
        .call(
            "PUT",
            &format!("/api/projects/{project_id}/behavior/role-defaults/reviewer"),
            Some(json!({ "selection": {
                "version": 2,
                "provider": "claude",
                "model": "claude-opus-4",
                "effort": { "id": "high" },
            } })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(saved["project_id"], project_id);
    assert_eq!(saved["roles"]["reviewer"]["model"], "claude-opus-4");
    assert_eq!(saved["roles"]["reviewer"]["effort"]["id"], "high");

    let (code, read, raw) = s
        .call(
            "GET",
            &format!("/api/projects/{project_id}/behavior/role-defaults"),
            None,
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(read["roles"]["reviewer"]["model"], "claude-opus-4");

    // Project role default applies when no turn override or pinned assignment exists.
    let (code, resolved, raw) = s
        .call(
            "POST",
            "/api/engines/claude/behavior/resolve",
            Some(json!({ "project_id": project_id, "role": "reviewer" })),
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(resolved["layer"], "project_role");
    assert_eq!(resolved["selected"]["model"], "claude-opus-4");
    assert_eq!(resolved["requested"]["effort"], "high");
    assert_eq!(layer(&resolved, "project_role")["applied"], true);

    // An account default is a lower layer than the project role.
    let (code, _, raw) = s
        .call(
            "PUT",
            "/api/engines/claude/behavior",
            Some(json!({ "model": "claude-haiku-4", "effort": "low" })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    let (_, resolved, _) = s
        .call(
            "POST",
            "/api/engines/claude/behavior/resolve",
            Some(json!({ "project_id": project_id, "role": "reviewer" })),
            false,
        )
        .await;
    assert_eq!(resolved["layer"], "project_role");
    assert_eq!(resolved["selected"]["model"], "claude-opus-4");
    let (_, resolved, _) = s
        .call(
            "POST",
            "/api/engines/claude/behavior/resolve",
            Some(json!({})),
            false,
        )
        .await;
    assert_eq!(resolved["layer"], "account_default");
    assert_eq!(resolved["selected"]["model"], "claude-haiku-4");
    assert_eq!(resolved["requested"]["effort"], "low");

    // A turn override with a new model does not inherit the role's effort.
    let (code, resolved, raw) = s
        .call(
            "POST",
            "/api/engines/claude/behavior/resolve",
            Some(json!({
                "project_id": project_id,
                "role": "reviewer",
                "turn_override": {
                    "version": 2,
                    "provider": "claude",
                    "model": "claude-sonnet-4",
                },
            })),
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(resolved["layer"], "turn_override");
    assert_eq!(resolved["selected"]["model"], "claude-sonnet-4");
    assert!(
        resolved["requested"].get("effort").is_none(),
        "a model switch invalidates the role's effort"
    );
    assert_eq!(resolved["applies"], "now");

    // A running turn takes a turn override next.
    let (_, resolved, _) = s
        .call(
            "POST",
            "/api/engines/claude/behavior/resolve",
            Some(json!({
                "project_id": project_id,
                "role": "reviewer",
                "running": true,
                "turn_override": {
                    "version": 2,
                    "provider": "claude",
                    "model": "claude-sonnet-4",
                },
            })),
            false,
        )
        .await;
    assert_eq!(resolved["applies"], "next_turn");

    // A pinned assignment outranks the project role and keeps its explicit Off.
    let (code, resolved, raw) = s
        .call(
            "POST",
            "/api/engines/claude/behavior/resolve",
            Some(json!({
                "project_id": project_id,
                "role": "reviewer",
                "pinned": {
                    "version": 2,
                    "provider": "claude",
                    "model": "claude-sonnet-4",
                    "effort": { "id": "off" },
                },
            })),
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(resolved["layer"], "pinned_assignment");
    assert_eq!(resolved["selected"]["effort"]["id"], "off");
    assert_eq!(resolved["requested"]["effort"], "off");

    // Invalid role slugs and records are refused with their explanation.
    let (code, body, raw) = s
        .call(
            "PUT",
            &format!("/api/projects/{project_id}/behavior/role-defaults/Bad-Role"),
            Some(json!({ "selection": { "version": 2, "provider": "claude", "model": "m" } })),
            true,
        )
        .await;
    assert_eq!(code, 400, "{raw}");
    assert_eq!(body["code"], "invalid_input");
    let (code, body, raw) = s
        .call(
            "PUT",
            &format!("/api/projects/{project_id}/behavior/role-defaults/reviewer"),
            Some(json!({ "selection": { "version": 1, "provider": "claude", "model": "m" } })),
            true,
        )
        .await;
    assert_eq!(code, 400, "{raw}");
    assert_eq!(body["code"], "invalid_input");

    let (code, cleared, raw) = s
        .call(
            "DELETE",
            &format!("/api/projects/{project_id}/behavior/role-defaults/reviewer"),
            None,
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(cleared["roles"], json!({}));

    let (code, body, raw) = s
        .call(
            "GET",
            "/api/projects/not-a-project/behavior/role-defaults",
            None,
            false,
        )
        .await;
    assert_eq!(code, 404, "{raw}");
    assert_eq!(body["code"], "not_found");
}

#[tokio::test]
async fn behavior_writes_are_local_and_person_only() {
    let remote = serve("remote", true).await;
    let (code, body, raw) = remote
        .call(
            "PUT",
            "/api/engines/claude/behavior",
            Some(json!({ "model": "claude-sonnet-4" })),
            true,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "local_only");

    let local = serve("guards", false).await;
    let (code, body, raw) = local
        .call(
            "PUT",
            "/api/engines/claude/behavior",
            Some(json!({ "model": "claude-sonnet-4" })),
            false,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "person_required");
    let (code, _, raw) = local
        .call("DELETE", "/api/engines/claude/behavior", None, false)
        .await;
    assert_eq!(code, 403, "{raw}");
    let (code, body, raw) = local
        .call("GET", "/api/engines/not-an-engine/behavior", None, false)
        .await;
    assert_eq!(code, 404, "{raw}");
    assert_eq!(body["code"], "not_found");
}

#[tokio::test]
async fn behavior_reports_read_only_native_policy_for_codex_and_claude() {
    let served = serve("native-policy", false).await;
    let project_id = served.add_project("project");
    let home = served.inner.dir.join("provider-home");
    let project = served.inner.dir.join("project");
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".codex/config.toml"),
        r#"approval_policy = "on-request"
[mcp_servers.alpha]
command = "server-command-secret"
args = ["--secret-arg"]
"#,
    )
    .unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"permissions": {"defaultMode": "acceptEdits", "allow": ["Bash(ls)"], "deny": ["Bash(rm)"], "ask": []}}"#,
    )
    .unwrap();
    std::fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers": {"beta": {"type": "http", "url": "https://secret.example"}}}"#,
    )
    .unwrap();

    let (code, body, raw) = served
        .call(
            "GET",
            &format!("/api/engines/codex/behavior?project_id={project_id}"),
            None,
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    let policy = &body["native_policy"];
    assert_eq!(policy["owner"], "user", "{raw}");
    assert_eq!(policy["read_only"], true);
    assert_eq!(policy["config_pointer"], true);
    assert_eq!(policy["source"], "Codex config.toml");
    assert_eq!(policy["permissions"]["approval_policy"], "on-request");
    assert_eq!(policy["mcp"]["source"], "Codex config.toml");
    assert_eq!(policy["mcp"]["servers"][0]["name"], "alpha");
    assert_eq!(policy["mcp"]["servers"][0]["transport"], "stdio");
    assert!(!raw.contains("server-command-secret") && !raw.contains("secret-arg"));
    assert!(!raw.contains("https://") && !raw.contains("/Users/") && !raw.contains("~/"));

    let (code, body, raw) = served
        .call(
            "GET",
            &format!("/api/engines/claude/behavior?project_id={project_id}"),
            None,
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    let policy = &body["native_policy"];
    assert_eq!(policy["owner"], "user", "{raw}");
    assert_eq!(policy["source"], "Claude settings.json");
    assert_eq!(policy["permissions"]["default_mode"], "acceptEdits");
    assert_eq!(policy["permissions"]["allow_count"], 1);
    assert_eq!(policy["permissions"]["deny_count"], 1);
    assert_eq!(policy["permissions"]["ask_count"], 0);
    assert_eq!(policy["mcp"]["scope"], "project");
    assert_eq!(policy["mcp"]["source"], "Project .mcp.json");
    assert_eq!(policy["mcp"]["servers"][0]["name"], "beta");
    assert_eq!(policy["mcp"]["servers"][0]["transport"], "http");
    assert!(!raw.contains("Bash") && !raw.contains("https://") && !raw.contains("/Users/"));
}
