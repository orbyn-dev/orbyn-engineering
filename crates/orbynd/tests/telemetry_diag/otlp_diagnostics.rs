//! The diagnostics journey for the person's own OTLP collector, through the real service: check a traces URL, save it,
//! restart, and see the request spans arrive at the collector, the send attempts in the history and the same requests in
//! the local trace summary. The collector is a small in-test HTTP server, not a real backend.

use crate::support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use support::{Options, Service, TempDir};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// Answers 200 to everything except `/refuse`, which answers 503, and keeps each request's path and body.
async fn collector() -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut chunk = [0u8; 8192];
                let mut path = String::new();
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
                            path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                            log.lock().unwrap().push((path.clone(), rest.to_owned()));
                            break;
                        }
                    }
                    if read == 0 {
                        break;
                    }
                }
                let status = if path == "/refuse" {
                    "503 Service Unavailable"
                } else {
                    "200 OK"
                };
                let _ = stream
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    (base, seen)
}

fn fast() -> Options {
    Options {
        env: vec![("ORBYN_TELEMETRY_INTERVAL_MS".to_owned(), "100".to_owned())],
        ..Options::default()
    }
}

async fn check(service: &Service, url: &str) -> Value {
    let response = service
        .post("/api/diagnostics/otlp")
        .json(&json!({ "url": url }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

#[tokio::test]
async fn a_checked_traces_url_exports_request_spans_and_the_summary_matches() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (base, seen) = collector().await;
    let traces = format!("{base}/v1/traces");

    // Check the traces URL before saving it: the collector's own answer comes back, and a bad address is refused.
    let setup = Service::start(&data, fast());
    let ok = check(&setup, &traces).await;
    assert_eq!(ok["ok"], true, "{ok}");
    assert_eq!(ok["status"], 200);
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|(path, body)| path == "/v1/traces" && body == "{}"),
        "the check posts an empty JSON object to the traces URL"
    );
    let refused = check(&setup, &format!("{base}/refuse")).await;
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["status"], 503);
    let credentials = check(&setup, &format!("http://user:pw@{}/v1/traces", &base[7..])).await;
    assert_eq!(credentials["ok"], false);
    assert!(credentials["status"].is_null());
    assert!(
        credentials["message"]
            .as_str()
            .unwrap()
            .contains("without credentials")
    );
    // Checking sends nothing from the exporter, and with no endpoint saved none runs.
    let idle = setup.json("/api/diagnostics/telemetry").await;
    assert_eq!(idle["active"], false);
    assert_eq!(idle["attempts"].as_array().unwrap().len(), 0);

    // Save the traces and metrics URLs; they apply at the next start.
    let saved = setup
        .client
        .put(format!("{}/api/preferences", setup.url))
        .bearer_auth(&setup.token)
        .json(&json!({ "values": { "observability": {
            "traces_url": traces,
            "metrics_url": format!("{base}/v1/metrics"),
        } } }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    setup.stop().await;
    seen.lock().unwrap().clear();

    let live = Service::start(&data, fast());
    for _ in 0..3 {
        assert_eq!(live.get("/api/info").send().await.unwrap().status(), 200);
    }

    // Spans reach the collector and the history records an accepted traces batch and a metrics sample.
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut history = Value::Null;
    let mut info_spans = 0;
    let mut trace = Value::Null;
    while Instant::now() < deadline {
        history = live.json("/api/diagnostics/telemetry").await;
        info_spans = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == "/v1/traces")
            .filter_map(|(_, body)| serde_json::from_str::<Value>(body).ok())
            .filter_map(|body| {
                body["resourceSpans"][0]["scopeSpans"][0]["spans"]
                    .as_array()
                    .cloned()
            })
            .flatten()
            .filter(|span| span["name"] == "GET /api/info")
            .count();
        let signals: Vec<&str> = history["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|attempt| attempt["accepted"] == true)
            .filter_map(|attempt| attempt["signal"].as_str())
            .collect();
        trace = live.json("/api/diagnostics/trace?since_minutes=60").await;
        let summary_count = trace["spans"]
            .as_array()
            .and_then(|spans| spans.iter().find(|span| span["name"] == "GET /api/info"))
            .and_then(|span| span["count"].as_u64())
            .unwrap_or(0);
        // The collector may lag the local recording, so wait until the two agree.
        if info_spans >= 3
            && summary_count == info_spans as u64
            && signals.contains(&"traces")
            && signals.contains(&"metrics")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(history["active"], true, "{history}");
    assert!(
        info_spans >= 3,
        "spans at the collector: {info_spans}; {history}"
    );
    let signals: Vec<&str> = history["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|attempt| attempt["signal"].as_str())
        .collect();
    assert!(
        signals.contains(&"traces") && signals.contains(&"metrics"),
        "{history}"
    );
    assert!(
        history["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|attempt| attempt["accepted"] == true && attempt["records"].as_u64().unwrap() >= 1),
        "{history}"
    );

    // The local trace summary counts the same requests the collector received.
    let span = trace["spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|span| span["name"] == "GET /api/info")
        .unwrap_or_else(|| panic!("no GET /api/info in the summary: {trace}"));
    assert_eq!(
        span["count"].as_u64().unwrap(),
        info_spans as u64,
        "the summary and the collector count the same requests: {trace}"
    );
    assert_eq!(span["failed"], 0);
    assert!(span["p50_ms"].as_f64().unwrap() <= span["max_ms"].as_f64().unwrap());
    live.stop().await;
}
