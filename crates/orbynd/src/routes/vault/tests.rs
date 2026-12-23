//! HTTP integration tests for local encrypted Vault routes (#4638).

use std::sync::Arc;

use orbyn_core::credentials::MemoryVaultKeyProvider;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use super::fixture::{self, Served, TempDir};

const KEY: &str = "vault-test-person-key";

fn serve(name: &str, remote: bool) -> Served {
    let dir = TempDir::new(name);
    let cfg = CoreConfig::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
    let core = Core::open(cfg)
        .unwrap()
        .with_vault_key_provider(Arc::new(MemoryVaultKeyProvider::new()));
    fixture::serve_with_core(
        Arc::new(core),
        dir,
        fixture::person_access(KEY),
        remote,
        "token",
    )
}

async fn req(app: &Served, m: &str, p: &str, b: Option<Value>, k: Option<&str>) -> (u16, Value) {
    app.call_as(m, p, b, Some("token"), k).await
}

#[tokio::test]
async fn vault_crud_never_leaks_plaintext_in_list_and_gates_reveal_to_person() {
    let app = serve("orbynd-vault-crud", false);
    let raw = "sk-live-orbynd-http-secret-4k9a";
    let body = json!({"name": "OpenAI", "category": "env_secret", "env_var_name": "OPENAI_API_KEY", "secret_value": raw});
    assert_eq!(
        req(&app, "POST", "/api/vault/items", Some(body.clone()), None)
            .await
            .0,
        403
    );
    let (st, created) = req(&app, "POST", "/api/vault/items", Some(body), Some(KEY)).await;
    assert_eq!(
        (st, created["masked_preview"].as_str()),
        (201, Some("••••4k9a"))
    );
    assert!(!created.to_string().contains(raw));
    let id = created["id"].as_str().unwrap().to_owned();

    let (st, list) = app.get("/api/vault/items").await;
    assert_eq!(
        (st, list["items"][0]["masked_preview"].as_str()),
        (200, Some("••••4k9a"))
    );
    assert!(!list.to_string().contains(raw));

    let rev = format!("/api/vault/items/{id}/reveal");
    assert_eq!(req(&app, "POST", &rev, Some(json!({})), None).await.0, 403);
    let (st, r) = req(&app, "POST", &rev, Some(json!({})), Some(KEY)).await;
    assert_eq!((st, r["secret_value"].as_str()), (200, Some(raw)));

    let rot = "sk-live-orbynd-rotated-8m2p";
    let path = format!("/api/vault/items/{id}");
    let p = json!({ "name": "OpenAI Rotated", "secret_value": rot });
    let (st, upd) = req(&app, "PATCH", &path, Some(p), Some(KEY)).await;
    assert_eq!(
        (st, upd["masked_preview"].as_str()),
        (200, Some("••••8m2p"))
    );
    assert!(!upd.to_string().contains(rot));
    let (_, r2) = req(&app, "POST", &rev, Some(json!({})), Some(KEY)).await;
    assert_eq!(r2["secret_value"], rot);
    assert_eq!(req(&app, "DELETE", &path, None, Some(KEY)).await.0, 204);
    assert!(
        app.get("/api/vault/items").await.1["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn remote_viewer_cannot_mutate_or_reveal_vault_items() {
    let app = serve("orbynd-vault-remote", true);
    for (m, p) in [
        ("POST", "/api/vault/items"),
        ("PATCH", "/api/vault/items/x"),
        ("DELETE", "/api/vault/items/x"),
        ("POST", "/api/vault/items/x/reveal"),
    ] {
        let (st, b) = req(&app, m, p, Some(json!({})), Some(KEY)).await;
        assert_eq!(
            (st, b["code"].as_str()),
            (403, Some("local_only")),
            "{m} {p}"
        );
    }
}
