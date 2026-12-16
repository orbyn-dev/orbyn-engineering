use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_core::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use super::super::fixture::{self, TempDir};

const KEY: &str = "the-key";
const TOKEN: &str = "sk-router-very-secret-0123456789";

struct Served {
    inner: fixture::Served,
}

async fn serve(name: &str, remote: bool) -> Served {
    let folder = TempDir::new(&format!("orbynd-provider-connections-{name}"));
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

    async fn set_instances(&self, instances: Value) -> (u16, Value, String) {
        self.call(
            "PUT",
            "/api/preferences",
            Some(json!({ "values": { "provider_instances": instances } })),
            true,
        )
        .await
    }

    async fn instance_endpoint(&self, id: &str) -> Option<Value> {
        let (_, prefs, _) = self.call("GET", "/api/preferences", None, false).await;
        prefs
            .as_array()?
            .iter()
            .find(|view| view["key"] == "provider_instances")?
            .get("value")?
            .as_array()?
            .iter()
            .find(|instance| instance["id"] == id)
            .cloned()
    }
}

#[tokio::test]
async fn endpoint_change_needs_explicit_rebind_and_stale_preference_write_is_withheld() {
    let s = serve("binding", false).await;
    let (code, _, raw) = s
        .set_instances(json!([{
            "id": "claude-work",
            "driver": "claude",
            "base_url": "http://127.0.0.1:1",
        }]))
        .await;
    assert_eq!(code, 200, "{raw}");

    let (code, binding, raw) = s
        .call(
            "GET",
            "/api/settings/provider-instances/claude-work/binding",
            None,
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(binding["instance_id"], "claude-work");
    assert_eq!(binding["endpoint"], "http://127.0.0.1:1");
    assert_eq!(binding["host"], "127.0.0.1:1");
    assert_eq!(binding["bound"], false);
    assert_eq!(binding["credential_aliases"], json!([]));
    assert_eq!(binding["saved_credential_aliases"], json!([]));
    assert!(binding.get("bound_at").is_none());

    // Saving the router token binds it to the current endpoint and never echoes it.
    let (code, saved, raw) = s
        .call(
            "PUT",
            "/api/engines/claude-work/router-token",
            Some(json!({ "token": TOKEN })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(saved["saved"], true);
    assert!(!raw.contains(TOKEN), "token must never be echoed: {raw}");
    let (code, binding, raw) = s
        .call(
            "GET",
            "/api/settings/provider-instances/claude-work/binding",
            None,
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(binding["bound"], true);
    assert_eq!(
        binding["credential_aliases"],
        json!(["ANTHROPIC_AUTH_TOKEN"])
    );
    assert_eq!(
        binding["saved_credential_aliases"],
        json!(["ANTHROPIC_AUTH_TOKEN"])
    );
    assert!(binding["bound_at"].is_string());

    // Changing the endpoint without listing every saved credential is refused.
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/settings/provider-instances/claude-work/endpoint",
            Some(json!({ "endpoint": "http://127.0.0.1:2" })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "endpoint_binding_required");
    assert_eq!(
        body["detail"]["required_aliases"],
        json!(["ANTHROPIC_AUTH_TOKEN"])
    );
    let instance = s.instance_endpoint("claude-work").await.unwrap();
    assert_eq!(
        instance["base_url"], "http://127.0.0.1:1",
        "the endpoint did not move"
    );

    // Naming a credential that is not saved is refused.
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/settings/provider-instances/claude-work/endpoint",
            Some(json!({
                "endpoint": "http://127.0.0.1:2",
                "credential_aliases": ["OPENAI_API_KEY"],
            })),
            true,
        )
        .await;
    assert_eq!(code, 404, "{raw}");
    assert_eq!(body["code"], "credential_not_found");

    // Naming every saved credential binds it explicitly to the new endpoint.
    let (code, result, raw) = s
        .call(
            "PUT",
            "/api/settings/provider-instances/claude-work/endpoint",
            Some(json!({
                "endpoint": "http://127.0.0.1:2",
                "credential_aliases": ["ANTHROPIC_AUTH_TOKEN"],
            })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(result["instance"]["base_url"], "http://127.0.0.1:2");
    assert_eq!(result["binding"]["endpoint"], "http://127.0.0.1:2");
    assert_eq!(result["binding"]["host"], "127.0.0.1:2");
    assert_eq!(result["binding"]["bound"], true);
    assert!(!raw.contains(TOKEN));

    // A direct preferences write can move the endpoint, but it cannot move the binding:
    // the credential is withheld and a test reports the required rebind.
    let (code, _, raw) = s
        .set_instances(json!([{
            "id": "claude-work",
            "driver": "claude",
            "base_url": "http://127.0.0.1:3",
        }]))
        .await;
    assert_eq!(code, 200, "{raw}");
    let (code, binding, raw) = s
        .call(
            "GET",
            "/api/settings/provider-instances/claude-work/binding",
            None,
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(
        binding["endpoint"], "http://127.0.0.1:2",
        "stored binding kept"
    );
    assert_eq!(
        binding["saved_credential_aliases"],
        json!(["ANTHROPIC_AUTH_TOKEN"])
    );
    let (code, body, raw) = s
        .call(
            "POST",
            "/api/settings/provider-instances/claude-work/test",
            None,
            false,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "endpoint_binding_required");

    // Explicit rebind moves the binding to the current endpoint; the test now runs and
    // reports only the unreachable endpoint, never a credential.
    let (code, result, raw) = s
        .call(
            "POST",
            "/api/settings/provider-instances/claude-work/rebind",
            Some(json!({ "credential_aliases": ["ANTHROPIC_AUTH_TOKEN"] })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(result["binding"]["endpoint"], "http://127.0.0.1:3");
    let (code, tested, raw) = s
        .call(
            "POST",
            "/api/settings/provider-instances/claude-work/test",
            None,
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(tested["ok"], false);
    assert_eq!(tested["stage"], "reachable");
    assert_eq!(tested["sends_no_paid_traffic"], true);
    assert!(tested["message"].as_str().unwrap().contains("127.0.0.1"));
    assert!(!raw.contains(TOKEN));

    // Removing the only credential clears the binding.
    let (code, _, raw) = s
        .call(
            "DELETE",
            "/api/engines/claude-work/router-token",
            None,
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    let (code, binding, _) = s
        .call(
            "GET",
            "/api/settings/provider-instances/claude-work/binding",
            None,
            false,
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(binding["bound"], false);
    assert_eq!(binding["credential_aliases"], json!([]));
}

#[tokio::test]
async fn connection_test_checks_the_endpoint_without_a_credential_and_sends_no_prompt() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let saw_credential = Arc::new(AtomicBool::new(false));
    let seen = saw_credential.clone();
    let server = std::thread::spawn(move || {
        for stream in listener.incoming().take(1) {
            let Ok(mut stream) = stream else { break };
            let mut buffer = [0u8; 4096];
            let read = stream.read(&mut buffer).unwrap_or(0);
            let request = String::from_utf8_lossy(&buffer[..read]).to_ascii_lowercase();
            if request.contains("authorization") || request.contains("sk-router") {
                seen.store(true, Ordering::SeqCst);
            }
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    let s = serve("test", false).await;
    let (code, _, raw) = s
        .set_instances(json!([{
            "id": "claude-work",
            "driver": "claude",
            "base_url": format!("http://127.0.0.1:{port}"),
        }]))
        .await;
    assert_eq!(code, 200, "{raw}");
    let (code, _, raw) = s
        .call(
            "PUT",
            "/api/engines/claude-work/router-token",
            Some(json!({ "token": TOKEN })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");

    let (code, tested, raw) = s
        .call(
            "POST",
            "/api/settings/provider-instances/claude-work/test",
            None,
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(tested["sends_no_paid_traffic"], true);
    assert_eq!(tested["ok"], false);
    assert_eq!(
        tested["stage"], "reachable",
        "endpoint answered; runtime is not installed"
    );
    let message = tested["message"].as_str().unwrap();
    assert!(message.contains("runtime is not ready"), "{message}");
    assert!(tested["checked_at"].is_string());
    assert!(!raw.contains(TOKEN));
    server.join().unwrap();
    assert!(
        !saw_credential.load(Ordering::SeqCst),
        "no credential was sent to the endpoint"
    );
}

#[tokio::test]
async fn secret_writes_bind_to_the_endpoint_and_refuse_while_the_binding_is_stale() {
    let s = serve("secrets", false).await;
    let (code, _, raw) = s
        .set_instances(json!([{
            "id": "work",
            "driver": "opencode",
            "server_url": "https://api.example.com",
        }]))
        .await;
    assert_eq!(code, 200, "{raw}");
    let (code, status, raw) = s
        .call(
            "PUT",
            "/api/settings/provider-instances/work/secrets/OPENAI_API_KEY",
            Some(json!({ "value": "sk-live-secret-value" })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(status["keys"], json!(["OPENAI_API_KEY"]));
    assert!(!raw.contains("sk-live-secret-value"));

    let (code, binding, raw) = s
        .call(
            "GET",
            "/api/settings/provider-instances/work/binding",
            None,
            false,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(binding["endpoint"], "https://api.example.com");
    assert_eq!(binding["host"], "api.example.com");
    assert_eq!(binding["bound"], true);
    assert_eq!(binding["credential_aliases"], json!(["OPENAI_API_KEY"]));

    // A direct preference edit moves server_url; saving another secret must not silently
    // rebind the first credential.
    let (code, _, raw) = s
        .set_instances(json!([{
            "id": "work",
            "driver": "opencode",
            "server_url": "https://other.example.com",
        }]))
        .await;
    assert_eq!(code, 200, "{raw}");
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/settings/provider-instances/work/secrets/SECOND_KEY",
            Some(json!({ "value": "sk-second-secret" })),
            true,
        )
        .await;
    assert_eq!(code, 409, "{raw}");
    assert_eq!(body["code"], "endpoint_binding_required");
    let (_, keys, _) = s
        .call(
            "GET",
            "/api/settings/provider-instances/work/secrets",
            None,
            false,
        )
        .await;
    assert_eq!(keys["keys"], json!(["OPENAI_API_KEY"]));

    let (code, result, raw) = s
        .call(
            "PUT",
            "/api/settings/provider-instances/work/endpoint",
            Some(json!({
                "endpoint": "https://other.example.com",
                "credential_aliases": ["OPENAI_API_KEY"],
            })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    assert_eq!(result["binding"]["endpoint"], "https://other.example.com");

    // Removing the only credential clears the binding; a later save binds to the new endpoint.
    let (code, _, raw) = s
        .call(
            "DELETE",
            "/api/settings/provider-instances/work/secrets/OPENAI_API_KEY",
            None,
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    let (_, binding, _) = s
        .call(
            "GET",
            "/api/settings/provider-instances/work/binding",
            None,
            false,
        )
        .await;
    assert_eq!(binding["bound"], false);
    let (code, _, raw) = s
        .call(
            "PUT",
            "/api/settings/provider-instances/work/secrets/SECOND_KEY",
            Some(json!({ "value": "sk-second-secret" })),
            true,
        )
        .await;
    assert_eq!(code, 200, "{raw}");
    let (_, binding, _) = s
        .call(
            "GET",
            "/api/settings/provider-instances/work/binding",
            None,
            false,
        )
        .await;
    assert_eq!(binding["endpoint"], "https://other.example.com");
    assert_eq!(binding["credential_aliases"], json!(["SECOND_KEY"]));
}

#[tokio::test]
async fn writes_are_local_and_person_only_and_bad_endpoints_explain_themselves() {
    let remote = serve("remote", true).await;
    let (code, body, raw) = remote
        .call(
            "PUT",
            "/api/settings/provider-instances/work/endpoint",
            Some(json!({ "endpoint": "https://api.example.com", "credential_aliases": [] })),
            true,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "local_only");
    let (code, body, raw) = remote
        .call(
            "POST",
            "/api/settings/provider-instances/work/rebind",
            Some(json!({ "credential_aliases": [] })),
            true,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "local_only");

    let s = serve("guards", false).await;
    let (code, _, raw) = s
        .set_instances(json!([{
            "id": "claude-work",
            "driver": "claude",
        }, {
            "id": "work",
            "driver": "opencode",
        }]))
        .await;
    assert_eq!(code, 200, "{raw}");
    let (code, body, raw) = s
        .call(
            "PUT",
            "/api/settings/provider-instances/claude-work/endpoint",
            Some(json!({ "endpoint": "https://api.example.com", "credential_aliases": [] })),
            false,
        )
        .await;
    assert_eq!(code, 403, "{raw}");
    assert_eq!(body["code"], "person_required");

    for (id, endpoint) in [
        ("claude-work", "http://api.example.com"),
        ("claude-work", "ftp://api.example.com"),
        ("claude-work", "https://user:pass@api.example.com"),
        ("work", "not a url"),
        ("work", "file:///etc/passwd"),
    ] {
        let (code, body, raw) = s
            .call(
                "PUT",
                &format!("/api/settings/provider-instances/{id}/endpoint"),
                Some(json!({ "endpoint": endpoint, "credential_aliases": [] })),
                true,
            )
            .await;
        assert_eq!(code, 422, "{endpoint}: {raw}");
        assert_eq!(body["code"], "invalid_endpoint", "{endpoint}");
    }

    for (method, path, body) in [
        (
            "GET",
            "/api/settings/provider-instances/missing/binding",
            None,
        ),
        (
            "POST",
            "/api/settings/provider-instances/missing/test",
            None,
        ),
        (
            "PUT",
            "/api/settings/provider-instances/missing/endpoint",
            Some(json!({ "endpoint": "https://api.example.com", "credential_aliases": [] })),
        ),
        (
            "POST",
            "/api/settings/provider-instances/missing/rebind",
            Some(json!({ "credential_aliases": [] })),
        ),
    ] {
        let (code, body, raw) = s.call(method, path, body, true).await;
        assert_eq!(code, 404, "{method} {path}: {raw}");
        assert_eq!(body["code"], "not_found");
    }
}
