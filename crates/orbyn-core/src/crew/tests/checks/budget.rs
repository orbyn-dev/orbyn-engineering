//! `performance_budget` (D6) against a fake desktop host: exact counts from one load, `lcp_ms` as the median of three with a
//! 20% noise margin, a metric the host could not take is an error, and no host means `skipped`.
#![cfg(unix)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_contracts::{CheckOutcome, CrewCheck};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::crew::browser::{
    BrowserHost, HostFailure, PageHost, PageMetrics, PageReport, PageRequest,
};
use crate::crew::checks::{Ran, Site, run_check_with};
use crate::testing::TempDir;

/// Answers each load with the next metrics in the list.
struct Fake(Mutex<Vec<PageMetrics>>);

#[async_trait]
impl BrowserHost for Fake {
    async fn page(&self, request: PageRequest) -> Result<PageReport, HostFailure> {
        assert!(request.metrics);
        let metrics = self.0.lock().unwrap().remove(0);
        Ok(PageReport {
            status: 200,
            metrics: Some(metrics),
            ..PageReport::default()
        })
    }
}

struct Failing(HostFailure);

#[async_trait]
impl BrowserHost for Failing {
    async fn page(&self, request: PageRequest) -> Result<PageReport, HostFailure> {
        assert!(request.metrics);
        Err(self.0.clone())
    }
}

pub(super) async fn serve_once() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut chunk = [0_u8; 512];
            let _ = stream.read(&mut chunk).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                .await;
        }
    });
    url
}

fn lcp(ms: u64) -> PageMetrics {
    PageMetrics {
        lcp_ms: Some(ms),
        ..PageMetrics::default()
    }
}

async fn run(metric: &str, max: u64, loads: Option<Vec<PageMetrics>>) -> Ran {
    let host = loads.map(|loads| Arc::new(Fake(Mutex::new(loads))) as Arc<dyn BrowserHost>);
    run_with_host(metric, max, host).await
}

async fn run_with_host(metric: &str, max: u64, host: Option<Arc<dyn BrowserHost>>) -> Ran {
    let url = serve_once().await;
    let check: CrewCheck = serde_json::from_value(json!({
        "id": "chk-perf", "kind": "performance_budget", "proves": "the page stays light",
        "params": { "serve": "sleep 30", "url": url, "metric": metric, "max": max }
    }))
    .unwrap();
    let tree = TempDir::new();
    let site = Site {
        worktree: tree.path(),
        deadline: Instant::now() + Duration::from_secs(60),
        base: None,
    };
    let page = host.map(|host| PageHost {
        host,
        evidence: tree.path().join("evidence"),
    });
    run_check_with(&check, &site, page.as_ref()).await
}

#[tokio::test]
async fn a_count_within_its_maximum_passes_and_over_it_fails() {
    let bytes = |n| PageMetrics {
        total_bytes: Some(n),
        ..PageMetrics::default()
    };
    let pass = run("total_bytes", 1000, Some(vec![bytes(1000)])).await;
    assert_eq!(pass.outcome, CheckOutcome::Pass, "{pass:?}");
    assert!(pass.log.contains("loopback"));
    let fail = run("total_bytes", 1000, Some(vec![bytes(1001)])).await;
    assert_eq!(fail.outcome, CheckOutcome::Fail, "{fail:?}");
    assert!(fail.names.contains(&"metric: total_bytes".to_owned()));
}

#[tokio::test]
async fn a_timing_metric_is_the_median_of_three_within_a_20_percent_margin() {
    // 900, 5000, 1150 -> median 1150; max 1000 allows up to 1200.
    let pass = run("lcp_ms", 1000, Some(vec![lcp(900), lcp(5000), lcp(1150)])).await;
    assert_eq!(pass.outcome, CheckOutcome::Pass, "{pass:?}");
    assert!(pass.log.contains("median 1150 of 3"), "{}", pass.log);
    let fail = run("lcp_ms", 1000, Some(vec![lcp(1300), lcp(1250), lcp(100)])).await;
    assert_eq!(fail.outcome, CheckOutcome::Fail, "{fail:?}");
}

#[tokio::test]
async fn a_metric_the_host_could_not_take_is_an_error_not_a_pass() {
    let ran = run("dom_nodes", 100, Some(vec![PageMetrics::default()])).await;
    assert_eq!(ran.outcome, CheckOutcome::Error, "{ran:?}");
}

#[tokio::test]
async fn a_host_failure_reads_the_same_and_keeps_the_detail_in_the_log() {
    let ran = run_with_host(
        "total_bytes",
        1000,
        Some(
            Arc::new(Failing(HostFailure("the webview process exited".into())))
                as Arc<dyn BrowserHost>,
        ),
    )
    .await;
    assert_eq!(ran.outcome, CheckOutcome::Error, "{ran:?}");
    assert_eq!(
        ran.reason.as_deref(),
        Some("The browser could not load the page.")
    );
    assert!(
        ran.log.contains("the webview process exited"),
        "{}",
        ran.log
    );
}

#[tokio::test]
async fn without_a_host_the_check_is_skipped() {
    let ran = run("dom_nodes", 100, None).await;
    assert_eq!(ran.outcome, CheckOutcome::Skipped, "{ran:?}");
}

#[test]
fn a_key_with_an_unknown_metric_or_a_zero_maximum_is_refused() {
    for params in [
        json!({ "serve": "x", "url": "http://127.0.0.1:1/", "metric": "fps", "max": 10 }),
        json!({ "serve": "x", "url": "http://127.0.0.1:1/", "metric": "dom_nodes", "max": 0 }),
    ] {
        let check: CrewCheck = serde_json::from_value(json!({
            "id": "chk-perf", "kind": "performance_budget", "proves": "p", "params": params
        }))
        .unwrap();
        assert!(check.validate().is_err(), "{params}");
    }
}
