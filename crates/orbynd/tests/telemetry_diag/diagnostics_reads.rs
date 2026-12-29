//! `GET /api/diagnostics` and `POST /api/diagnostics/otlp` through the real service: what the service reports about itself, and
//! what the collector check says for a live collector, an error status, a refused scheme and a credentialed URL.

use crate::support;

use std::sync::{Arc, Mutex};

use serde_json::json;
use support::{Options, Service, TempDir};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Starts a minimal HTTP/1.1 collector recording each `(method, path, body)` via `record`
/// and answering with the status code returned by `status_for(path)`.
pub(super) async fn start_collector<T: Send + 'static>(
    record: impl Fn(&str, &str, &str) -> T + Send + Sync + 'static,
    status_for: impl Fn(&str) -> u16 + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<T>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let record = Arc::new(record);
    let status_for = Arc::new(status_for);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let log = log.clone();
            let record = record.clone();
            let status_for = status_for.clone();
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
                            let mut words = head.split_whitespace();
                            let method = words.next().unwrap_or("");
                            path = words.next().unwrap_or("").to_owned();
                            log.lock().unwrap().push(record(method, &path, rest));
                            break;
                        }
                    }
                    if read == 0 {
                        break;
                    }
                }
                let status = status_for(&path);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    (base, seen)
}

/// A collector that answers every request with `status` and keeps each request's method and path.
async fn collector(status: u16) -> (String, Arc<Mutex<Vec<String>>>) {
    start_collector(
        |method, path, _| format!("{method} {path}"),
        move |_| status,
    )
    .await
}

#[tokio::test]
async fn the_service_reports_itself_its_processes_and_a_database_with_bytes() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let found = service.json("/api/diagnostics").await;
    assert_eq!(found["active_runs"], 0);
    assert_eq!(found["terminals"], 0);
    assert!(!found["version"].as_str().unwrap().is_empty());
    assert!(found["database"]["bytes"].as_u64().unwrap() > 0);
    assert!(found["history"].is_array());
    assert!(found["events"].is_array());
    let pid = found["pid"].as_u64().unwrap();
    let processes = found["processes"].as_array().unwrap();
    let own = processes
        .iter()
        .find(|process| process["pid"].as_u64() == Some(pid))
        .unwrap_or_else(|| panic!("the service lists itself: {found}"));
    assert!(own["memory_bytes"].as_u64().unwrap() > 0);
    assert!(own["paused_seconds"].is_null());
    assert!(!own["name"].as_str().unwrap().is_empty());
    service.stop().await;
}

async fn assert_refused_otlp_url(service: &Service, url: &str) {
    let (_, bad) = service
        .send("/api/diagnostics/otlp", json!({ "url": url }))
        .await;
    assert_eq!(bad["ok"], false, "{url}");
    assert!(bad["status"].is_null(), "{url}: nothing was sent");
    assert!(
        bad["message"].as_str().unwrap().contains("absolute http"),
        "{url}: {bad}"
    );
}

#[tokio::test]
async fn the_otlp_check_posts_to_a_live_collector_and_reports_its_status() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());

    let (base, seen) = collector(200).await;
    let (code, ok) = service
        .send(
            "/api/diagnostics/otlp",
            json!({ "url": format!("{base}/v1/traces") }),
        )
        .await;
    assert_eq!(code, 200, "{ok}");
    assert_eq!(ok["ok"], true);
    assert_eq!(ok["status"], 200);
    assert_eq!(seen.lock().unwrap().as_slice(), ["POST /v1/traces"]);

    let (refusing, _) = collector(503).await;
    let (_, refused) = service
        .send(
            "/api/diagnostics/otlp",
            json!({ "url": format!("{refusing}/v1/traces") }),
        )
        .await;
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["status"], 503, "reachable, and said so: {refused}");

    assert_refused_otlp_url(&service, "ftp://127.0.0.1/v1/traces").await;

    let authority = base.strip_prefix("http://").unwrap();
    for url in [
        format!("http://user:secret@{authority}/v1/traces"),
        format!("{base}/v1/traces#frag"),
    ] {
        let before = seen.lock().unwrap().len();
        assert_refused_otlp_url(&service, &url).await;
        assert_eq!(
            seen.lock().unwrap().len(),
            before,
            "a refused URL reaches no collector: {url}"
        );
    }
    service.stop().await;
}
