//! `/api/usage` and `/api/usage/refresh` with a Cursor account, against a local fake dashboard.
//! No real Cursor account, key or network is used: the Cursor endpoint points at a loopback server
//! that answers canned JSON, and the keychain is in memory.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::Uri;
use axum::response::Json;
use orbyn_core::agents::usage::UsageCenter;
use orbyn_core::credentials::{Credentials, DEV_SERVICE, Failure, SecretBackend};
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

use super::fixture::{Server, TempDir};
use super::router;
use crate::http::AppState;
use crate::http::access::Access;

const API_KEY: &str = "cursor-API-KEY-never-in-an-answer";
const DASHBOARD_TOKEN: &str = "dashboard-ACCESS-token-456";

#[derive(Default)]
struct Memory(Mutex<HashMap<(String, String), Vec<u8>>>);

impl SecretBackend for Memory {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        let items = self.0.lock().unwrap();
        Ok(items
            .get(&(service.into(), account.into()))
            .cloned()
            .map(Zeroizing::new))
    }
    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        self.0
            .lock()
            .unwrap()
            .insert((service.into(), account.into()), bytes.to_vec());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        self.0
            .lock()
            .unwrap()
            .remove(&(service.into(), account.into()));
        Ok(())
    }
}

type Seen = Arc<Mutex<Vec<String>>>;

/// A fake Cursor dashboard: it trades the key, names no team, and bills one event an hour ago.
async fn fake_dashboard(billed_ms: u64) -> (String, Seen) {
    async fn answer(State((billed_ms, seen)): State<(u64, Seen)>, uri: Uri) -> Json<Value> {
        let path = uri.path().to_owned();
        seen.lock().unwrap().push(path.clone());
        if path.ends_with("/auth/exchange_user_api_key") {
            Json(json!({ "accessToken": DASHBOARD_TOKEN }))
        } else if path.ends_with("/GetTeams") {
            Json(json!({ "teams": [] }))
        } else if path.ends_with("/GetMe") {
            Json(json!({ "userId": 42 }))
        } else {
            Json(json!({
                "usageEventsDisplay": [{
                    "timestamp": billed_ms.to_string(),
                    "model": "claude-4.5",
                    "conversationId": "conversation-a",
                    "tokenUsage": {
                        "inputTokens": 321,
                        "outputTokens": 2,
                        "cacheReadTokens": 3,
                        "cacheWriteTokens": 4,
                        "totalCents": 5,
                    },
                }],
                "totalUsageEventsCount": 1,
            }))
        }
    }
    let seen: Seen = Arc::default();
    let app = Router::new()
        .fallback(answer)
        .with_state((billed_ms, seen.clone()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (base, seen)
}

struct Served {
    port: u16,
    core: Arc<Core>,
    _served: Server,
}

async fn serve(name: &str, base: &str) -> Served {
    let folder = TempDir::new(&format!("orbynd-cursor-usage-{name}"));
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir.clone(), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    let mut core = Core::open(config)
        .unwrap()
        .with_credentials(Credentials::new(Arc::new(Memory::default()), DEV_SERVICE));
    core.usage = Arc::new(UsageCenter::new(&dir).unwrap().with_cursor_endpoint(base));
    let core = Arc::new(core);
    let app = router(AppState {
        core: core.clone(),
        access: Arc::new(Access::new("token", vec![], None)),
        remote: false,
        ui_dir: None,
        images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
    });
    let served = Server::start(app, folder);
    let port = served.port();
    Served {
        port,
        core,
        _served: served,
    }
}

async fn call(port: u16, method: &str, path: &str) -> (u16, String) {
    let response = reqwest::Client::new()
        .request(
            method.parse().unwrap(),
            format!("http://127.0.0.1:{port}{path}"),
        )
        .bearer_auth("token")
        .send()
        .await
        .unwrap();
    (response.status().as_u16(), response.text().await.unwrap())
}

fn cursor_row(text: &str) -> Option<Value> {
    let report: Value = serde_json::from_str(text).unwrap();
    report["engines"]
        .as_array()?
        .iter()
        .find(|row| row["engine"] == "cursor")
        .cloned()
}

#[tokio::test]
async fn usage_routes_read_the_cursor_account_only_with_the_setting_on_and_a_key_saved() {
    let now =
        u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap();
    let (base, seen) = fake_dashboard(now - 3_600_000).await;
    let served = serve("route", &base).await;

    // Setting off, nothing saved: the route answers and Cursor is asked for nothing.
    let (status, text) = call(served.port, "GET", "/api/usage?days=7").await;
    assert_eq!(status, 200, "{text}");
    assert!(cursor_row(&text).is_none());
    assert!(seen.lock().unwrap().is_empty());

    // Setting on, no key: still nothing is asked.
    served
        .core
        .set_engine_credentials_opt_in("cursor", true)
        .unwrap();
    let (status, text) = call(served.port, "GET", "/api/usage?days=7").await;
    assert_eq!(status, 200, "{text}");
    assert!(seen.lock().unwrap().is_empty());

    // Key saved: the route trades the key, reads the window and the report carries the spend.
    served
        .core
        .save_engine_credentials_key("cursor", API_KEY)
        .unwrap();
    let (status, text) = call(served.port, "GET", "/api/usage?days=7").await;
    assert_eq!(status, 200, "{text}");
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|path| path.ends_with("/auth/exchange_user_api_key"))
    );
    let row = cursor_row(&text).expect("the account was read");
    assert_eq!(row["models"][0]["input_tokens"], 321);
    assert!(!text.contains(API_KEY) && !text.contains(DASHBOARD_TOKEN));

    // The refresh route answers the same report, with no secret in it either.
    let (status, text) = call(served.port, "POST", "/api/usage/refresh?days=7").await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(cursor_row(&text).unwrap()["models"][0]["input_tokens"], 321);
    assert!(!text.contains(API_KEY) && !text.contains(DASHBOARD_TOKEN));

    // A bad period is refused before Cursor is asked anything more.
    let asked = seen.lock().unwrap().len();
    let (status, _) = call(served.port, "GET", "/api/usage?days=soon").await;
    assert_eq!(status, 400);
    assert_eq!(seen.lock().unwrap().len(), asked);
}
