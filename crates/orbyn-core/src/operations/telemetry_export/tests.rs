use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;

/// A collector that records each request body and answers with the next status.
struct Collector {
    url: String,
    bodies: Arc<Mutex<Vec<Value>>>,
}

async fn collector(statuses: Vec<u16>) -> Collector {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/signal", listener.local_addr().unwrap());
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    tokio::spawn(async move {
        let mut statuses = statuses.into_iter();
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            let body = loop {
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
                    if rest.len() >= length || read == 0 {
                        break rest.to_owned();
                    }
                } else if read == 0 {
                    break String::new();
                }
            };
            lock(&seen).push(serde_json::from_str(&body).unwrap_or(Value::Null));
            let status = statuses.next().unwrap_or(200);
            let _ = stream
                .write_all(
                    format!(
                        "HTTP/1.1 {status} X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .await;
        }
    });
    Collector { url, bodies }
}

fn seed(at: &str) -> ResourceSample {
    ResourceSample {
        at: at.to_owned(),
        memory_bytes: 4096,
        processes: 3,
    }
}

fn endpoints(logs: Option<&str>, metrics: Option<&str>, traces: Option<&str>) -> Endpoints {
    Endpoints {
        logs: logs.map(str::to_owned),
        metrics: metrics.map(str::to_owned),
        traces: traces.map(str::to_owned),
    }
}

fn lower_hex(text: &str, length: usize) -> bool {
    text.len() == length
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[test]
fn only_absolute_http_urls_are_endpoints() {
    let read = |value: Value| Endpoints::from_preference(&value);
    let good = read(json!({
        "logs_url": " http://localhost:4318/v1/logs ",
        "metrics_url": "https://c.example/m",
        "traces_url": " https://c.example/v1/traces ",
    }));
    assert_eq!(good.logs.as_deref(), Some("http://localhost:4318/v1/logs"));
    assert_eq!(good.metrics.as_deref(), Some("https://c.example/m"));
    assert_eq!(good.traces.as_deref(), Some("https://c.example/v1/traces"));
    for bad in [
        "",
        "   ",
        "ftp://c.example",
        "file:///etc/passwd",
        "collector:4318",
        "//c.example",
        "http://",
        "not a url",
    ] {
        assert!(
            read(json!({ "logs_url": bad, "metrics_url": bad, "traces_url": bad })).is_empty(),
            "{bad}"
        );
        assert!(read(json!({ "traces_url": bad })).is_empty(), "{bad}");
    }
    // User information is refused over http, where it would travel in clear text.
    for key in ["logs_url", "metrics_url", "traces_url"] {
        for url in [
            "http://user:pass@c.example/v1/x",
            "http://user@c.example/v1/x",
            "http://:pass@c.example/v1/x",
        ] {
            assert!(read(json!({ key: url })).is_empty(), "{key} {url}");
        }
        let secure = "https://user:pass@c.example/v1/x";
        assert!(!read(json!({ key: secure })).is_empty(), "{key} {secure}");
        let plain = "http://c.example:4318/v1/x";
        assert!(!read(json!({ key: plain })).is_empty(), "{key} {plain}");
    }
    assert!(read(json!({ "logs_url": 7, "metrics_url": null, "traces_url": false })).is_empty());
    assert!(read(json!([])).is_empty());
    assert!(!read(json!({ "traces_url": "http://c.example/v1/traces" })).is_empty());
}

#[tokio::test]
async fn warnings_and_errors_arrive_as_otlp_logs_and_nothing_else_does() {
    let sink = collector(vec![]).await;
    let exporter = Exporter::new(endpoints(Some(&sink.url), None, None)).unwrap();
    exporter.offer("2026-11-02T01:02:03Z", "WARN", "orbyn_core::x", "careful");
    exporter.offer("2026-11-02T01:02:04Z", "ERROR", "orbyn_core::y", "broken");
    exporter.offer("2026-11-02T01:02:05Z", "INFO", "orbyn_core::z", "chatter");
    exporter.offer("2026-11-02T01:02:05Z", "DEBUG", "orbyn_core::z", "noise");
    exporter.offer("2026-11-02T01:02:06Z", "ERROR", OWN_TARGET, "would loop");
    exporter.flush().await;
    exporter.flush().await;
    let bodies = lock(&sink.bodies).clone();
    assert_eq!(bodies.len(), 1, "an empty queue sends nothing");
    let records = &bodies[0]["resourceLogs"][0]["scopeLogs"][0]["logRecords"];
    assert_eq!(records.as_array().unwrap().len(), 2);
    assert_eq!(records[0]["severityText"], "WARN");
    assert_eq!(records[0]["severityNumber"], 13);
    assert_eq!(records[0]["body"]["stringValue"], "careful");
    assert_eq!(records[0]["timeUnixNano"], "1793581323000000000");
    assert_eq!(records[1]["severityNumber"], 17);
    assert_eq!(
        bodies[0]["resourceLogs"][0]["resource"]["attributes"][0]["value"]["stringValue"],
        "orbynd"
    );
}

#[tokio::test]
async fn an_unset_signal_queues_and_sends_nothing() {
    let sink = collector(vec![]).await;
    let exporter = Exporter::new(endpoints(None, Some(&sink.url), None)).unwrap();
    exporter.offer("2026-11-02T01:02:03Z", "ERROR", "t", "private");
    assert!(lock(&exporter.logs).is_empty());
    exporter
        .flush_with(Some(seed("2026-11-02T01:00:00Z")))
        .await;
    let bodies = lock(&sink.bodies).clone();
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].get("resourceLogs").is_none());
}

#[tokio::test]
async fn a_refused_batch_is_kept_and_sent_again_in_order() {
    let sink = collector(vec![503, 200]).await;
    let exporter = Exporter::new(endpoints(Some(&sink.url), None, None)).unwrap();
    exporter.offer("2026-11-02T01:02:03Z", "WARN", "t", "first");
    exporter.flush().await;
    exporter.offer("2026-11-02T01:02:04Z", "WARN", "t", "second");
    exporter.flush().await;
    let bodies = lock(&sink.bodies).clone();
    assert_eq!(bodies.len(), 2);
    let resent = bodies[1]["resourceLogs"][0]["scopeLogs"][0]["logRecords"]
        .as_array()
        .unwrap();
    let order: Vec<_> = resent
        .iter()
        .map(|row| row["body"]["stringValue"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["first", "second"]);
}

#[tokio::test]
async fn a_dead_collector_never_grows_the_queue_past_its_limit() {
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/logs", dead.local_addr().unwrap());
    drop(dead);
    let exporter = Exporter::new(endpoints(Some(&url), None, None)).unwrap();
    for number in 0..(QUEUE_LIMIT * 2) {
        exporter.offer("2026-11-02T01:02:03Z", "WARN", "t", &number.to_string());
    }
    exporter.flush().await;
    exporter.flush().await;
    let queue = lock(&exporter.logs);
    assert_eq!(queue.len(), QUEUE_LIMIT);
    assert_eq!(queue.front().unwrap().message, QUEUE_LIMIT.to_string());
}

#[tokio::test]
async fn a_redirect_is_not_followed_with_the_batch() {
    let target = collector(vec![]).await;
    let redirect = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/logs", redirect.local_addr().unwrap());
    let location = target.url.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = redirect.accept().await {
            let mut sink = [0u8; 8192];
            let _ = stream.read(&mut sink).await;
            let _ = stream
                .write_all(
                    format!("HTTP/1.1 307 X\r\nlocation: {location}\r\ncontent-length: 0\r\n\r\n")
                        .as_bytes(),
                )
                .await;
        }
    });
    let exporter = Exporter::new(endpoints(Some(&url), None, None)).unwrap();
    exporter.offer("2026-11-02T01:02:03Z", "WARN", "t", "stay");
    exporter.flush().await;
    assert!(lock(&target.bodies).is_empty());
    assert_eq!(lock(&exporter.logs).len(), 1);
}

#[test]
fn span_bodies_are_root_otlp_traces_with_ids_times_and_status() {
    let end = "1700000000000000000";
    let queued = vec![
        QueuedSpan {
            trace_id: "a".repeat(32),
            span_id: "b".repeat(16),
            name: "GET /api/info".into(),
            duration_ms: 12.5,
            end_time_unix_nano: end.into(),
            outcome: Outcome::Succeeded,
        },
        QueuedSpan {
            trace_id: "a".repeat(32),
            span_id: "b".repeat(16),
            name: "POST /api/projects".into(),
            duration_ms: 12.5,
            end_time_unix_nano: end.into(),
            outcome: Outcome::Failed,
        },
        QueuedSpan {
            trace_id: "a".repeat(32),
            span_id: "b".repeat(16),
            name: "GET /api/workspace".into(),
            duration_ms: 12.5,
            end_time_unix_nano: end.into(),
            outcome: Outcome::Interrupted,
        },
    ];
    let body = Exporter::spans_body(&queued).expect("a body");
    let spans = body["resourceSpans"][0]["scopeSpans"][0]["spans"]
        .as_array()
        .expect("spans");
    assert_eq!(spans.len(), 3);
    assert_eq!(
        body["resourceSpans"][0]["scopeSpans"][0]["scope"]["name"],
        "orbynd"
    );
    for span in spans {
        assert_eq!(span["kind"], 2);
        assert_eq!(span["startTimeUnixNano"], "1699999999987500000");
        assert_eq!(span["endTimeUnixNano"], end);
        assert!(lower_hex(span["traceId"].as_str().unwrap(), 32));
        assert!(lower_hex(span["spanId"].as_str().unwrap(), 16));
        assert!(span.get("parentSpanId").is_none());
        assert!(span.get("attributes").is_none());
    }
    assert_eq!(spans[0]["status"]["code"], 1);
    assert_eq!(spans[1]["status"]["code"], 2);
    assert!(spans[2].get("status").is_none());
}

#[test]
fn a_queued_span_keeps_its_ids_across_bodies() {
    let exporter = Exporter::new(endpoints(None, None, Some("http://127.0.0.1:1/"))).unwrap();
    exporter.offer_span(
        "GET /api/info",
        1.0,
        "1700000000000000000",
        Outcome::Succeeded,
    );
    let queued: Vec<QueuedSpan> = lock(&exporter.spans).drain(..).collect();
    let ids = |body: &Value| {
        let span = &body["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        (span["traceId"].clone(), span["spanId"].clone())
    };
    let first = ids(&Exporter::spans_body(&queued).unwrap());
    let second = ids(&Exporter::spans_body(&queued).unwrap());
    assert_eq!(first, second);
    assert!(lower_hex(first.0.as_str().unwrap(), 32));
    assert!(lower_hex(first.1.as_str().unwrap(), 16));
}

#[test]
fn an_unset_or_unusable_traces_url_queues_nothing() {
    let id = "1700000000000000000";
    let unset = Exporter::new(endpoints(None, None, None)).unwrap();
    unset.offer_span("GET /api/info", 1.0, id, Outcome::Succeeded);
    assert!(lock(&unset.spans).is_empty());

    let bad = Exporter::new(Endpoints::from_preference(
        &json!({ "traces_url": "file:///etc/passwd" }),
    ))
    .unwrap();
    bad.offer_span("GET /api/info", 1.0, id, Outcome::Succeeded);
    assert!(lock(&bad.spans).is_empty());
}

#[tokio::test]
async fn a_dead_trace_collector_never_grows_the_span_queue_past_its_limit() {
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/traces", dead.local_addr().unwrap());
    drop(dead);
    let exporter = Exporter::new(endpoints(None, None, Some(&url))).unwrap();
    for number in 0..(QUEUE_LIMIT * 2) {
        exporter.offer_span(
            &number.to_string(),
            1.0,
            "1700000000000000000",
            Outcome::Succeeded,
        );
    }
    exporter.flush_with(None).await;
    exporter.flush_with(None).await;
    let queue = lock(&exporter.spans);
    assert_eq!(queue.len(), QUEUE_LIMIT);
    assert_eq!(queue.front().unwrap().name, QUEUE_LIMIT.to_string());
}

#[tokio::test]
async fn a_refused_trace_batch_is_kept_and_sent_again_in_order() {
    let sink = collector(vec![503, 200]).await;
    let exporter = Exporter::new(endpoints(None, None, Some(&sink.url))).unwrap();
    exporter.offer_span(
        "GET /api/one",
        1.0,
        "1700000000000000000",
        Outcome::Succeeded,
    );
    exporter.flush_with(None).await;
    assert_eq!(lock(&exporter.spans).len(), 1);
    exporter.offer_span("GET /api/two", 2.0, "1700000000000000001", Outcome::Failed);
    exporter.flush_with(None).await;
    let bodies = lock(&sink.bodies).clone();
    assert_eq!(bodies.len(), 2);
    let spans = bodies[1]["resourceSpans"][0]["scopeSpans"][0]["spans"]
        .as_array()
        .unwrap();
    let names: Vec<_> = spans
        .iter()
        .map(|span| span["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["GET /api/one", "GET /api/two"]);
    assert_eq!(spans[1]["status"]["code"], 2);
    assert!(lock(&exporter.spans).is_empty());
}

#[tokio::test]
async fn a_metric_sample_is_sent_once() {
    let sink = collector(vec![]).await;
    let exporter = Exporter::new(endpoints(None, Some(&sink.url), None)).unwrap();
    let first = seed("2026-11-02T01:00:00Z");
    exporter.flush_with(Some(first.clone())).await;
    exporter.flush_with(Some(first)).await;
    exporter.flush_with(None).await;
    assert_eq!(lock(&sink.bodies).len(), 1);
    exporter
        .flush_with(Some(seed("2026-11-02T01:01:00Z")))
        .await;
    let bodies = lock(&sink.bodies).clone();
    assert_eq!(bodies.len(), 2);
    let metrics = &bodies[0]["resourceMetrics"][0]["scopeMetrics"][0]["metrics"];
    assert_eq!(metrics[0]["name"], "orbyn.service.memory");
    assert_eq!(metrics[1]["name"], "orbyn.service.processes");
    assert_eq!(metrics[0]["gauge"]["dataPoints"][0]["asInt"], "4096");
    assert_eq!(metrics[1]["gauge"]["dataPoints"][0]["asInt"], "3");
}
