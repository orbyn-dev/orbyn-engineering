//! Server core routes (parity row R8) through the real service: the provider refresh answer, the typed database
//! read in diagnostics, the settings read gate, and a rebinding that outlives a restart.

use crate::support;

use serde_json::{Value, json};
use support::{FAKE, Options, TempDir, setup};

fn fake_engines() -> Options {
    Options {
        env: vec![("ORBYN_CLAUDE_BIN".to_owned(), FAKE.to_owned())],
        ..Options::default()
    }
}

#[tokio::test]
async fn refreshing_providers_answers_every_engine_status_and_needs_the_token() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, fake_engines(), "claude").await;
    let response = service.post("/api/engines/refresh").send().await.unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let refreshed: Value = response.json().await.unwrap();
    let rows = refreshed.as_array().expect("a list of engine statuses");
    let claude = rows
        .iter()
        .find(|row| row["id"] == "claude")
        .expect("the claude row");
    assert_eq!(claude["installed"], true);
    let ids = |list: &Value| -> Vec<Value> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].clone())
            .collect()
    };
    assert_eq!(ids(&refreshed), ids(&service.json("/api/engines").await));
    let bare = service
        .client
        .post(format!("{}/api/engines/refresh", service.url))
        .send()
        .await
        .unwrap();
    assert_eq!(bare.status().as_u16(), 401);
    service.stop().await;
}

#[tokio::test]
async fn diagnostics_reads_the_database_size_and_what_a_repair_would_reclaim() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, fake_engines(), "claude").await;
    let found = service.json("/api/diagnostics").await;
    let bytes = found["database"]["bytes"].as_u64().expect("typed bytes");
    let reclaimable = found["database"]["reclaimable_bytes"]
        .as_u64()
        .expect("typed reclaimable bytes");
    assert!(bytes > 0 && reclaimable <= bytes, "{found}");
    assert!(found["database"]["repair_suggested"].is_boolean());
    let bare = service
        .client
        .get(format!("{}/api/diagnostics", service.url))
        .send()
        .await
        .unwrap();
    assert_eq!(bare.status().as_u16(), 401);
    service.stop().await;
}

#[tokio::test]
async fn the_settings_read_needs_the_token_and_returns_the_stored_document() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, fake_engines(), "claude").await;
    let bare = service
        .client
        .get(format!("{}/api/settings", service.url))
        .send()
        .await
        .unwrap();
    assert_eq!(bare.status().as_u16(), 401);
    let settings = service.json("/api/settings").await;
    assert!(settings.is_object() && !settings.as_object().unwrap().is_empty());
    assert_eq!(service.json("/api/settings").await, settings);
    service.stop().await;
}

#[tokio::test]
async fn a_rebinding_posted_to_keybindings_is_still_there_after_a_restart() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, fake_engines(), "claude").await;
    let (code, view) = service
        .send(
            "/api/keybindings",
            json!({ "key": "mod+y", "command": "sidebar.toggle" }),
        )
        .await;
    assert_eq!(code, 200, "{view}");
    let service = service.restart();
    let after = service.json("/api/keybindings").await;
    let rule = after["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| rule["key"] == "mod+y")
        .expect("the rebinding survives the restart");
    assert_eq!(rule["command"], "sidebar.toggle");
    assert_eq!(rule["custom"], true);
    service.stop().await;
}
