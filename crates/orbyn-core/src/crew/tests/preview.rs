//! `preview` (D2): the key's own `serve` command serves a loopback page and the fake desktop host loads it. It passes with an
//! HTTP 200 and no error-level console message, fails on either, and is an error when nothing served or the host could not
//! answer. The serve command is a shell command, so these tests run where there is a POSIX shell.
#![cfg(unix)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_contracts::{CheckOutcome, CrewCheck};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::crew::browser::{BrowserHost, HostFailure, PageHost, PageReport, PageRequest};
use crate::crew::checks::{Ran, Site, run_check_with};
use crate::testing::TempDir;

const OK: &str = "HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";

struct Fake(Result<PageReport, HostFailure>);

#[async_trait]
impl BrowserHost for Fake {
    async fn page(&self, request: PageRequest) -> Result<PageReport, HostFailure> {
        assert_eq!(
            request.settle,
            Duration::from_secs(5),
            "the console is watched for 5 s"
        );
        assert_eq!(request.viewport, (1280, 800));
        self.0.clone()
    }
}

/// A loopback server that answers the one readiness request.
async fn serve_once() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut chunk = [0_u8; 512];
            let _ = stream.read(&mut chunk).await;
            let _ = stream.write_all(OK.as_bytes()).await;
            let _ = stream.flush().await;
        }
    });
    url
}

fn check(serve: &str, url: &str) -> CrewCheck {
    serde_json::from_value(json!({
        "id": "chk-preview",
        "kind": "preview",
        "proves": "the page loads without console errors",
        "params": { "serve": serve, "url": url }
    }))
    .unwrap()
}

async fn run(serve: &str, url: &str, host: Option<Result<PageReport, HostFailure>>) -> Ran {
    let tree = TempDir::new();
    let evidence = TempDir::new();
    let site = Site {
        worktree: tree.path(),
        deadline: Instant::now() + Duration::from_secs(60),
        base: None,
    };
    let page = host.map(|answer| PageHost {
        host: Arc::new(Fake(answer)),
        evidence: evidence.path().join("task-1"),
    });
    run_check_with(&check(serve, url), &site, page.as_ref()).await
}

fn seen(status: u16, errors: &[&str]) -> Result<PageReport, HostFailure> {
    Ok(PageReport {
        status,
        png: None,
        console_errors: errors.iter().map(|line| (*line).to_owned()).collect(),
        metrics: None,
        probe: None,
    })
}

#[tokio::test]
async fn a_served_page_with_a_clean_console_passes() {
    let url = serve_once().await;
    let ran = run("sleep 30", &url, Some(seen(200, &[]))).await;
    assert_eq!(ran.outcome, CheckOutcome::Pass, "{ran:?}");
}

#[tokio::test]
async fn a_console_error_fails_and_is_named() {
    let url = serve_once().await;
    let ran = run(
        "sleep 30",
        &url,
        Some(seen(200, &["TypeError: x is undefined"])),
    )
    .await;
    assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
    assert!(
        ran.names.iter().any(|name| name.contains("TypeError")),
        "{:?}",
        ran.names
    );
    assert!(ran.reason.unwrap_or_default().contains("console error"));
}

#[tokio::test]
async fn a_page_that_does_not_answer_200_fails() {
    let url = serve_once().await;
    let ran = run("sleep 30", &url, Some(seen(404, &[]))).await;
    assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
    assert!(ran.names.contains(&"status: 404".to_owned()));
}

#[tokio::test]
async fn a_serve_command_that_exits_before_the_page_is_ready_is_an_error() {
    let ran = run(
        "echo boom; exit 3",
        "http://127.0.0.1:1/",
        Some(seen(200, &[])),
    )
    .await;
    assert_eq!(ran.outcome, CheckOutcome::Error, "{ran:?}");
    assert!(
        ran.reason.clone().unwrap_or_default().contains("exited"),
        "{ran:?}"
    );
}

#[tokio::test]
async fn a_host_that_cannot_answer_is_an_error_not_a_pass() {
    let url = serve_once().await;
    let ran = run(
        "sleep 30",
        &url,
        Some(Err(HostFailure("webview crashed".into()))),
    )
    .await;
    assert_eq!(ran.outcome, CheckOutcome::Error, "{ran:?}");
}

#[tokio::test]
async fn a_host_failure_reads_the_same_and_keeps_the_detail_in_the_log() {
    let url = serve_once().await;
    let ran = run(
        "sleep 30",
        &url,
        Some(Err(HostFailure("the webview process exited".into()))),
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
async fn without_a_host_nothing_is_started_and_the_check_is_skipped() {
    let tree = TempDir::new();
    let marker = tree.path().join("started");
    let serve = format!("touch {}", marker.display());
    let ran = run(&serve, "http://127.0.0.1:1/", None).await;
    assert_eq!(ran.outcome, CheckOutcome::Skipped, "{ran:?}");
    assert!(!marker.exists());
}
