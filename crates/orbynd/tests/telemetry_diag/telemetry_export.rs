//! OTLP export through the real service: endpoints apply at the next start, and an
//! unset or unusable endpoint sends nothing.

use crate::support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn collector() -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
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
                            let body = serde_json::from_str(rest).unwrap_or(Value::Null);
                            log.lock().unwrap().push((path, body));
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

fn fast() -> Options {
    Options {
        env: vec![("ORBYN_TELEMETRY_INTERVAL_MS".to_owned(), "100".to_owned())],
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

async fn first_attempt(service: &Service) -> Value {
    support::poll_until(Duration::from_secs(10), || async {
        let found = service.json("/api/diagnostics/telemetry").await;
        (!found["attempts"].as_array().unwrap().is_empty()).then_some(found)
    })
    .await
    .expect("no telemetry attempt was recorded")
}

#[tokio::test]
async fn saved_endpoints_apply_on_the_next_start_and_never_before() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (base, seen) = collector().await;
    let first = Service::start(&data, fast());
    save(
        &first,
        json!({ "metrics_url": format!("{base}/v1/metrics"), "logs_url": format!("{base}/v1/logs") }),
    )
    .await;
    assert!(
        support::poll_until(Duration::from_millis(600), || async {
            (!seen.lock().unwrap().is_empty()).then_some(())
        })
        .await
        .is_none(),
        "a saved edit must wait for restart"
    );
    first.stop().await;

    let second = Service::start(&data, fast());
    let requests = support::poll_until(Duration::from_secs(10), || async {
        let requests = seen.lock().unwrap();
        (!requests.is_empty()).then(|| requests.clone())
    })
    .await
    .expect("no metrics arrived");
    assert!(
        requests.iter().all(|(path, _)| path == "/v1/metrics"),
        "{requests:?}"
    );
    let metrics = &requests[0].1["resourceMetrics"][0]["scopeMetrics"][0]["metrics"];
    assert_eq!(metrics[0]["name"], "orbyn.service.memory");
    assert!(
        metrics[0]["gauge"]["dataPoints"][0]["asInt"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 0
    );
    second.stop().await;
}

#[tokio::test]
async fn a_request_becomes_an_otlp_trace_at_the_collector() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (base, seen) = collector().await;
    let first = Service::start(&data, fast());
    save(&first, json!({ "traces_url": format!("{base}/") })).await;
    first.stop().await;

    let second = Service::start(&data, fast());
    assert_eq!(second.get("/api/info").send().await.unwrap().status(), 200);
    let span = support::poll_until(Duration::from_secs(10), || async {
        let requests = seen.lock().unwrap().clone();
        requests
            .iter()
            .filter(|(path, _)| path == "/")
            .filter_map(|(_, body)| {
                body["resourceSpans"][0]["scopeSpans"][0]["spans"]
                    .as_array()
                    .cloned()
            })
            .flatten()
            .find(|span| span["name"] == "GET /api/info")
    })
    .await
    .expect("no request span arrived");
    assert_eq!(span["kind"], 2);
    assert_eq!(span["status"]["code"], 1);
    assert_eq!(span["traceId"].as_str().unwrap().len(), 32);
    assert_eq!(span["spanId"].as_str().unwrap().len(), 16);
    assert!(span.get("parentSpanId").is_none());
    second.stop().await;
}

#[tokio::test]
async fn an_empty_or_unusable_traces_endpoint_sends_nothing_and_does_not_stop_the_service() {
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_url = format!("http://{}/v1/traces", dead.local_addr().unwrap());
    drop(dead);
    for value in [
        String::new(),
        "file:///etc/passwd".to_owned(),
        "collector:4318".to_owned(),
        dead_url.clone(),
    ] {
        let dir = TempDir::new();
        let data = dir.path().join("data");
        let first = Service::start(&data, fast());
        save(&first, json!({ "traces_url": value })).await;
        first.stop().await;

        let second = Service::start(&data, fast());
        assert_eq!(
            second.get("/api/info").send().await.unwrap().status(),
            200,
            "{value}"
        );
        // Only the dead http endpoint is usable, so only it may record a traces attempt.
        // The unusable values get a short look; the dead endpoint is polled until it shows.
        let wait = if value == dead_url { 10_000 } else { 600 };
        let attempt = support::poll_until(Duration::from_millis(wait), || async {
            let history = second.json("/api/diagnostics/telemetry").await;
            history["attempts"]
                .as_array()
                .and_then(|all| all.iter().find(|a| a["signal"] == "traces"))
                .cloned()
        })
        .await;
        if value == dead_url {
            let attempt = attempt.unwrap_or_else(|| panic!("{value}: no traces attempt recorded"));
            assert_eq!(attempt["accepted"], false, "{value}: {attempt}");
        } else {
            assert!(attempt.is_none(), "{value}: {attempt:?}");
        }
        assert_eq!(second.get("/api/info").send().await.unwrap().status(), 200);
        second.stop().await;
    }
}

#[tokio::test]
async fn a_dead_collector_does_not_stop_the_service() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/metrics", dead.local_addr().unwrap());
    drop(dead);
    let first = Service::start(&data, fast());
    save(&first, json!({ "metrics_url": url })).await;
    first.stop().await;
    let second = Service::start(&data, fast());
    let found = first_attempt(&second).await;
    assert_eq!(found["attempts"][0]["accepted"], false, "{found}");
    assert_eq!(second.get("/api/info").send().await.unwrap().status(), 200);
    second.stop().await;
}

#[tokio::test]
async fn a_bad_interval_is_refused_at_startup() {
    let dir = TempDir::new();
    let options = Options {
        env: vec![("ORBYN_TELEMETRY_INTERVAL_MS".to_owned(), "0".to_owned())],
        ..Options::default()
    };
    let error = Service::try_start(&dir.path().join("data"), options)
        .err()
        .expect("refused");
    assert!(error.contains("ORBYN_TELEMETRY_INTERVAL_MS"), "{error}");
}

#[tokio::test]
async fn export_history_says_what_was_sent_and_what_was_refused() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    // Without an endpoint nothing runs and nothing is recorded.
    let idle = Service::start(&data, fast());
    let none = idle.json("/api/diagnostics/telemetry").await;
    assert_eq!(none["active"], false);
    assert_eq!(none["attempts"].as_array().unwrap().len(), 0);
    let (base, _seen) = collector().await;
    save(
        &idle,
        json!({ "metrics_url": format!("{base}/v1/metrics") }),
    )
    .await;
    idle.stop().await;

    let live = Service::start(&data, fast());
    let found = first_attempt(&live).await;
    assert_eq!(found["active"], true);
    let first = &found["attempts"][0];
    assert_eq!(first["signal"], "metrics");
    assert_eq!(first["accepted"], true);
    assert_eq!(first["records"], 1);
    live.stop().await;

    // A collector that is gone shows as refused, and the service still answers.
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/metrics", dead.local_addr().unwrap());
    drop(dead);
    let other = TempDir::new();
    let data = other.path().join("data");
    let setup = Service::start(&data, fast());
    save(&setup, json!({ "metrics_url": url })).await;
    setup.stop().await;
    let down = Service::start(&data, fast());
    let found = first_attempt(&down).await;
    assert_eq!(found["attempts"][0]["accepted"], false, "{found}");
    down.stop().await;
}
