//! Antigravity routes: person-key & local-only enforcement, non-secret status,
//! keychain API-key save/clear without echoing secrets, logout, and managed runtime control.

use std::collections::HashMap;
use std::ops::Deref;
use std::sync::{Arc, Mutex};

use orbyn_core::agents::antigravity::profile::resolve_instance_dirs;
use orbyn_core::agents::antigravity::runtime::{
    cli_executable_name, managed_root_dir, resolve_managed,
};
use orbyn_core::credentials::{Credentials, DEV_SERVICE, Failure, SecretBackend};
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::super::fixture::{self, TempDir};

const BASE: &str = "/api/engines/antigravity";
const GEMINI_KEY: &str = "sk-gemini-0123456789abcdef";
const VERTEX_KEY: &str = "sk-vertex-fedcba9876543210";

#[derive(Default)]
struct MemoryKeychain {
    items: Mutex<HashMap<(String, String), Vec<u8>>>,
}

impl SecretBackend for MemoryKeychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        Ok(self
            .items
            .lock()
            .unwrap()
            .get(&(service.into(), account.into()))
            .cloned()
            .map(Zeroizing::new))
    }

    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        self.items
            .lock()
            .unwrap()
            .insert((service.into(), account.into()), bytes.to_vec());
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        self.items
            .lock()
            .unwrap()
            .remove(&(service.into(), account.into()));
        Ok(())
    }
}

struct Served {
    inner: fixture::Served,
    memory: Arc<MemoryKeychain>,
}

impl Deref for Served {
    type Target = fixture::Served;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

fn serve(name: &str, remote: bool) -> Served {
    let folder = TempDir::new(&format!("orbynd-agy-{name}"));
    let dir = folder.path().to_owned();
    let memory = Arc::new(MemoryKeychain::default());
    let mut config = CoreConfig::new(dir, "http://127.0.0.1:1".into());
    config.engines.known_engine_ids = Some(Vec::new());
    config.engines.lookup_latest = false;
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_credentials(Credentials::new(memory.clone(), DEV_SERVICE)),
    );
    let inner = fixture::serve_with_core(
        core,
        folder,
        fixture::person_access("the-key"),
        remote,
        "token",
    );
    Served { inner, memory }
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
                person.then_some("the-key"),
                None,
            )
            .await
    }

    async fn status(&self, query: &str) -> Value {
        let (code, body, _) = self
            .call("GET", &format!("{BASE}/status{query}"), None, false)
            .await;
        assert_eq!(code, 200);
        body
    }
}

#[tokio::test]
async fn status_is_local_and_all_seven_writes_require_person_key() {
    let app = serve("class", false);
    let initial = app.status("").await;
    assert_eq!(initial["instance_id"], json!("antigravity"));
    assert_eq!(initial["auth_method"], json!("oauth-personal"));
    assert_eq!(initial["signed_in"], json!(false));
    assert_eq!(initial["gcp_project"], json!(null));
    assert_eq!(initial["gcp_location"], json!(null));
    assert_eq!(initial["gemini_key_saved"], json!(false));
    assert_eq!(initial["vertex_key_saved"], json!(false));
    assert_eq!(initial["auth_flow"]["phase"], json!("idle"));

    let custom = app.status("?instance_id=work-agy").await;
    assert_eq!(custom["instance_id"], json!("work-agy"));

    for (method, path, body) in [
        (
            "PUT",
            format!("{BASE}/config"),
            Some(json!({ "auth_method": "gemini-api-key", "api_key": GEMINI_KEY })),
        ),
        ("POST", format!("{BASE}/auth/start"), Some(json!({}))),
        (
            "POST",
            format!("{BASE}/auth/submit"),
            Some(json!({ "code_or_url": "secret-oauth-code" })),
        ),
        ("POST", format!("{BASE}/auth/cancel"), Some(json!({}))),
        ("POST", format!("{BASE}/auth/logout"), Some(json!({}))),
        ("POST", format!("{BASE}/runtime/install"), Some(json!({}))),
        ("DELETE", format!("{BASE}/runtime"), Some(json!({}))),
    ] {
        let (code, reply, text) = app.call(method, &path, body, false).await;
        assert_eq!(
            (code, &reply["code"]),
            (403, &json!("person_required")),
            "{method} {path}"
        );
        assert!(!text.contains(GEMINI_KEY));
        assert!(!text.contains("secret-oauth-code"));
    }
}

#[tokio::test]
async fn remote_viewer_can_read_status_but_cannot_mutate() {
    let app = serve("remote", true);
    assert_eq!(app.status("").await["instance_id"], json!("antigravity"));

    for (method, path, body) in [
        (
            "PUT",
            format!("{BASE}/config"),
            Some(json!({ "auth_method": "oauth-personal" })),
        ),
        ("POST", format!("{BASE}/auth/start"), Some(json!({}))),
        (
            "POST",
            format!("{BASE}/auth/submit"),
            Some(json!({ "code_or_url": "abc" })),
        ),
        ("POST", format!("{BASE}/auth/cancel"), Some(json!({}))),
        ("POST", format!("{BASE}/auth/logout"), Some(json!({}))),
        ("POST", format!("{BASE}/runtime/install"), Some(json!({}))),
        ("DELETE", format!("{BASE}/runtime"), Some(json!({}))),
    ] {
        let (code, reply, _) = app.call(method, &path, body, true).await;
        assert_eq!(
            (code, &reply["code"]),
            (403, &json!("local_only")),
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn config_saves_and_clears_api_keys_without_echoing_and_redacts_errors() {
    let app = serve("config", false);

    // Save Gemini API key -> never echoed in response or subsequent status.
    let (code, reply, text) = app
        .call(
            "PUT",
            &format!("{BASE}/config"),
            Some(json!({
                "auth_method": "gemini-api-key",
                "api_key": GEMINI_KEY
            })),
            true,
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(reply["auth_method"], json!("gemini-api-key"));
    assert_eq!(reply["signed_in"], json!(true));
    assert_eq!(reply["gemini_key_saved"], json!(true));
    assert_eq!(reply["vertex_key_saved"], json!(false));
    assert!(!text.contains("sk-gemini") && !text.contains("0123456789"));

    let status = app.status("").await;
    assert_eq!(status["signed_in"], json!(true));
    assert_eq!(status["gemini_key_saved"], json!(true));

    // Invalid key (contains whitespace) and wrong JSON type never echo secret text.
    let (code, _, text) = app
        .call(
            "PUT",
            &format!("{BASE}/config"),
            Some(json!({
                "auth_method": "gemini-api-key",
                "api_key": "sk-gemini with space-987654"
            })),
            true,
        )
        .await;
    assert_eq!(code, 400);
    assert!(!text.contains("sk-gemini") && !text.contains("987654"));

    let (code, _, text) = app
        .call(
            "PUT",
            &format!("{BASE}/config"),
            Some(json!({
                "auth_method": "gemini-api-key",
                "api_key": 48190273
            })),
            true,
        )
        .await;
    assert_eq!(code, 400);
    assert!(!text.contains("48190273"));

    // Save Agent Platform with GCP project/location + Vertex key, then clear only the key.
    let (code, reply, text) = app
        .call(
            "PUT",
            &format!("{BASE}/config"),
            Some(json!({
                "auth_method": "agent-platform",
                "gcp_project": "vertex-proj",
                "gcp_location": "us-central1",
                "api_key": VERTEX_KEY
            })),
            true,
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(reply["vertex_key_saved"], json!(true));
    assert_eq!(reply["gcp_project"], json!("vertex-proj"));
    assert_eq!(reply["gcp_location"], json!("us-central1"));
    assert!(!text.contains("sk-vertex") && !text.contains("fedcba"));

    let (code, reply, _) = app
        .call(
            "PUT",
            &format!("{BASE}/config"),
            Some(json!({
                "auth_method": "agent-platform",
                "gcp_project": "vertex-proj",
                "gcp_location": "us-central1",
                "clear_api_key": true
            })),
            true,
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(reply["vertex_key_saved"], json!(false));
    assert_eq!(reply["signed_in"], json!(true));

    // Switch back to oauth-personal and clear remaining Gemini key.
    let (code, reply, _) = app
        .call(
            "PUT",
            &format!("{BASE}/config"),
            Some(json!({
                "auth_method": "oauth-personal",
                "clear_api_key": true
            })),
            true,
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(reply["auth_method"], json!("oauth-personal"));
    assert_eq!(reply["gemini_key_saved"], json!(false));
    assert!(app.memory.items.lock().unwrap().is_empty());
}

#[tokio::test]
async fn logout_clears_tokens_and_keychain_and_accepts_empty_body() {
    let app = serve("logout", false);

    let (code, _, _) = app
        .call(
            "PUT",
            &format!("{BASE}/config"),
            Some(json!({
                "instance_id": "inst-a",
                "auth_method": "gemini-api-key",
                "api_key": GEMINI_KEY
            })),
            true,
        )
        .await;
    assert_eq!(code, 200);

    let dirs = resolve_instance_dirs(app.core.antigravity.data_dir(), "inst-a");
    std::fs::create_dir_all(&dirs.acp_dir).unwrap();
    std::fs::write(&dirs.token_path, r#"{"access_token":"secret"}"#).unwrap();
    assert!(dirs.token_path.is_file());

    // Send POST with JSON instance_id first, plus verify empty-body logout works cleanly.
    let (code, reply, _) = app
        .call(
            "POST",
            &format!("{BASE}/auth/logout"),
            Some(json!({ "instance_id": "inst-a" })),
            true,
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(reply["instance_id"], json!("inst-a"));
    assert_eq!(reply["signed_in"], json!(false));
    assert_eq!(reply["gemini_key_saved"], json!(false));
    assert_eq!(reply["vertex_key_saved"], json!(false));
    assert_eq!(reply["auth_flow"]["phase"], json!("idle"));
    assert!(!dirs.token_path.exists());
    assert!(app.memory.items.lock().unwrap().is_empty());

    // Empty body (no Content-Type) also defaults to "antigravity" and succeeds.
    let resp = reqwest::Client::new()
        .post(app.url(&format!("{BASE}/auth/logout")))
        .bearer_auth("token")
        .header("x-orbyn-person", "the-key")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["instance_id"], json!("antigravity"));
    assert_eq!(body["auth_flow"]["phase"], json!("idle"));
}

#[tokio::test]
async fn auth_start_rejects_non_browser_method_and_cancel_is_idempotent() {
    let app = serve("auth-guards", false);

    let (code, _, _) = app
        .call(
            "PUT",
            &format!("{BASE}/config"),
            Some(json!({
                "auth_method": "gemini-api-key",
                "api_key": GEMINI_KEY
            })),
            true,
        )
        .await;
    assert_eq!(code, 200);

    let (code, reply, _) = app
        .call("POST", &format!("{BASE}/auth/start"), Some(json!({})), true)
        .await;
    assert_eq!(code, 400);
    assert_eq!(reply["code"], json!("invalid_input"));

    let (code, reply, _) = app
        .call(
            "POST",
            &format!("{BASE}/auth/submit"),
            Some(json!({ "code_or_url": "some-code" })),
            true,
        )
        .await;
    assert_eq!(code, 400);
    assert_eq!(reply["code"], json!("invalid_input"));

    let (code, reply, _) = app
        .call("POST", &format!("{BASE}/auth/cancel"), None, true)
        .await;
    assert_eq!(code, 200);
    assert_eq!(reply["auth_flow"]["phase"], json!("idle"));
}

#[tokio::test]
async fn managed_runtime_status_and_delete_endpoint() {
    let app = serve("runtime", false);
    let data_dir = app.core.antigravity.data_dir().to_path_buf();
    let managed_dir = managed_root_dir(&data_dir);
    let release_id = "b".repeat(64);
    let release_dir = managed_dir.join("versions").join(&release_id);
    std::fs::create_dir_all(&release_dir).unwrap();

    let exe_name = cli_executable_name();
    let body = b"#!/bin/sh\necho 1.5.22\n";
    let exe_path = release_dir.join(exe_name);
    std::fs::write(&exe_path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe_path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let record = json!({
        "releaseId": release_id,
        "version": "1.5.22",
        "executable": { "name": exe_name, "bytes": body.len() }
    });
    std::fs::write(
        release_dir.join(".install-complete.json"),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    std::fs::write(
        managed_dir.join("active.json"),
        serde_json::to_vec(&json!({ "releaseId": release_id })).unwrap(),
    )
    .unwrap();

    let status = app.status("").await;
    assert_eq!(status["runtime"]["managed_installed"], json!(true));
    assert_eq!(status["runtime"]["managed_version"], json!("1.5.22"));
    assert_eq!(status["runtime"]["installed"], json!(true));

    let (code, reply, _) = app
        .call(
            "DELETE",
            &format!("{BASE}/runtime?instance_id=work-agy"),
            None,
            true,
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(reply["instance_id"], json!("work-agy"));
    assert_eq!(reply["runtime"]["managed_installed"], json!(false));
    assert_eq!(reply["runtime"]["managed_version"], json!(null));
    assert!(resolve_managed(&data_dir).unwrap().is_none());
}
