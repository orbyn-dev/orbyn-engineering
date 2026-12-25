//! `POST /api/diagnostics/telemetry/retry` through the real service: it sends what is waiting to the saved collector now, and
//! with no collector saved it sends nothing and says the exporter is not running.

use super::diagnostics_reads::start_collector;
use super::telemetry_export::save;
use crate::support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir};
use tokio::net::TcpListener;

/// A collector that answers 200 to everything and keeps each request's path.
async fn collector() -> (String, Arc<Mutex<Vec<String>>>) {
    start_collector(|_, path, _| path.to_owned(), |_| 200).await
}

/// A collector that answers `status` to everything and keeps each request's path and JSON body.
async fn recording_collector(status: u16) -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
    start_collector(
        |_, path, body| {
            (
                path.to_owned(),
                serde_json::from_str(body).unwrap_or(Value::Null),
            )
        },
        move |_| status,
    )
    .await
}

/// Ask for a retry until it records an attempt, or ten seconds pass (the first resource sample is taken as the service starts).
async fn retry_until_attempted(service: &Service) -> Value {
    if let Some(body) = support::poll_until(Duration::from_secs(10), || async {
        let response = service
            .post("/api/diagnostics/telemetry/retry")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body: Value = response.json().await.unwrap();
        (!body["attempts"].as_array().unwrap().is_empty()).then_some(body)
    })
    .await
    {
        return body;
    }
    panic!("telemetry retry recorded no attempt in time");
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
    let after = retry_until_attempted(&live).await;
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

#[tokio::test]
async fn a_retry_delivers_an_otlp_gauge_body_the_collector_can_read() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (base, seen) = recording_collector(200).await;
    let setup = Service::start(&data, slow());
    save(
        &setup,
        json!({ "metrics_url": format!("{base}/v1/metrics") }),
    )
    .await;
    setup.stop().await;

    let live = Service::start(&data, slow());
    let after = retry_until_attempted(&live).await;
    assert_eq!(after["attempts"][0]["signal"], "metrics", "{after}");
    assert_eq!(after["attempts"][0]["accepted"], true);
    assert_eq!(after["attempts"][0]["records"], 1);
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests[0].0, "/v1/metrics");
    let metrics = &requests[0].1["resourceMetrics"][0]["scopeMetrics"][0]["metrics"];
    assert_eq!(metrics[0]["name"], "orbyn.service.memory", "{requests:?}");
    let bytes: u64 = metrics[0]["gauge"]["dataPoints"][0]["asInt"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(bytes > 0);
    live.stop().await;
}

#[tokio::test]
async fn a_retry_sends_the_traces_of_the_requests_made_so_far() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (base, seen) = recording_collector(200).await;
    let setup = Service::start(&data, slow());
    save(&setup, json!({ "traces_url": format!("{base}/v1/traces") })).await;
    setup.stop().await;

    let live = Service::start(&data, slow());
    assert_eq!(live.get("/api/info").send().await.unwrap().status(), 200);
    let after = retry_until_attempted(&live).await;
    assert_eq!(after["attempts"][0]["signal"], "traces", "{after}");
    assert_eq!(after["attempts"][0]["accepted"], true);
    let spans: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(path, _)| path == "/v1/traces")
        .filter_map(|(_, body)| {
            body["resourceSpans"][0]["scopeSpans"][0]["spans"]
                .as_array()
                .cloned()
        })
        .flatten()
        .collect();
    assert!(
        spans.iter().any(|span| span["name"] == "GET /api/info"),
        "{spans:?}"
    );
    live.stop().await;
}

#[tokio::test]
async fn a_collector_that_refuses_or_is_gone_shows_as_not_accepted_and_the_service_answers() {
    let dir = TempDir::new();
    let (base, seen) = recording_collector(500).await;
    let refused = dir.path().join("refused");
    let setup = Service::start(&refused, slow());
    save(
        &setup,
        json!({ "metrics_url": format!("{base}/v1/metrics") }),
    )
    .await;
    setup.stop().await;
    let live = Service::start(&refused, slow());
    let after = retry_until_attempted(&live).await;
    assert_eq!(after["active"], true);
    assert_eq!(after["attempts"][0]["accepted"], false, "{after}");
    assert!(!seen.lock().unwrap().is_empty(), "the collector was asked");
    assert_eq!(live.get("/api/info").send().await.unwrap().status(), 200);
    live.stop().await;

    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/metrics", dead.local_addr().unwrap());
    drop(dead);
    let gone = dir.path().join("gone");
    let setup = Service::start(&gone, slow());
    save(&setup, json!({ "metrics_url": url })).await;
    setup.stop().await;
    let live = Service::start(&gone, slow());
    let after = retry_until_attempted(&live).await;
    assert_eq!(after["attempts"][0]["accepted"], false, "{after}");
    assert_eq!(live.get("/api/info").send().await.unwrap().status(), 200);
    live.stop().await;
}
