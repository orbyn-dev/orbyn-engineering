//! `POST /api/diagnostics/telemetry/retry` through the real service: it sends what is waiting to the saved collector now, and
//! with no collector saved it sends nothing and says the exporter is not running.

mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use support::{Options, Service, TempDir};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A collector that answers 200 to everything and keeps each request's path.
async fn collector() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut chunk = [0u8; 8192];
                loop {
                    let read = stream.read(&mut chunk).await.unwrap_or(0);
                    raw.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&raw).into_owned();
                    if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|n| n.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if rest.len() >= length {
                            let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                            log.lock().unwrap().push(path);
                            break;
                        }
                    }
                    if read == 0 {
                        break;
                    }
                }
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                    .await;
            });
        }
    });
    (base, seen)
}

/// A pass every ten minutes, so nothing is sent unless the retry sends it.
fn slow() -> Options {
    Options {
        env: vec![(
            "ORBYN_TELEMETRY_INTERVAL_MS".to_owned(),
            "600000".to_owned(),
        )],
        ..Options::default()
    }
}

async fn save(service: &Service, value: Value) {
    let response = service
        .client
        .put(format!("{}/api/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "values": { "observability": value } }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn a_retry_sends_the_waiting_metrics_now_and_answers_the_history() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (base, seen) = collector().await;
    let setup = Service::start(&data, slow());
    save(
        &setup,
        json!({ "metrics_url": format!("{base}/v1/metrics") }),
    )
    .await;
    setup.stop().await;

    let live = Service::start(&data, slow());
    let before = live.json("/api/diagnostics/telemetry").await;
    assert_eq!(before["active"], true);
    assert_eq!(before["attempts"].as_array().unwrap().len(), 0);
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing is sent before the first pass"
    );

    // The first resource sample is taken as the service starts; a retry before it exists has nothing to send, so ask again.
    let deadline = Instant::now() + Duration::from_secs(10);
    let after = loop {
        let response = live
            .post("/api/diagnostics/telemetry/retry")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body: Value = response.json().await.unwrap();
        if !body["attempts"].as_array().unwrap().is_empty() || Instant::now() > deadline {
            break body;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(after["active"], true);
    assert_eq!(after["attempts"][0]["signal"], "metrics", "{after}");
    assert_eq!(after["attempts"][0]["accepted"], true);
    assert_eq!(seen.lock().unwrap().as_slice(), ["/v1/metrics"]);
    // The read answers the same history.
    assert_eq!(live.json("/api/diagnostics/telemetry").await, after);
    live.stop().await;
}

#[tokio::test]
async fn with_no_collector_saved_a_retry_sends_nothing_and_says_it_is_not_running() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), slow());
    let response = service
        .post("/api/diagnostics/telemetry/retry")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["active"], false);
    assert_eq!(body["attempts"].as_array().unwrap().len(), 0);
    service.stop().await;
}
