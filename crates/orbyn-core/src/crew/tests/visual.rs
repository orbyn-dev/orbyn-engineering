//! `visual_compare` (D3) against a fake desktop host: the capture is compared with a protected baseline PNG, at most 0.1% of the
//! pixels may differ, a key can only tighten that, another size fails, a missing baseline is an error, and the capture and a
//! diff stay in the evidence folder.
#![cfg(unix)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use image::{ImageFormat, Rgba, RgbaImage};
use orbyn_contracts::{AnswerKey, CheckOutcome, CrewCheck};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::crew::browser::{BrowserHost, HostFailure, PageHost, PageReport, PageRequest};
use crate::crew::checks::{Ran, Site, run_check_with};
use crate::testing::TempDir;

struct Fake(Vec<u8>);

#[async_trait]
impl BrowserHost for Fake {
    async fn page(&self, request: PageRequest) -> Result<PageReport, HostFailure> {
        assert_eq!(request.viewport, (1280, 800));
        Ok(PageReport {
            status: 200,
            png: Some(self.0.clone()),
            ..PageReport::default()
        })
    }
}

struct Failing(HostFailure);

#[async_trait]
impl BrowserHost for Failing {
    async fn page(&self, request: PageRequest) -> Result<PageReport, HostFailure> {
        assert_eq!(request.viewport, (1280, 800));
        Err(self.0.clone())
    }
}

fn png(width: u32, height: u32, paint: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let image = RgbaImage::from_fn(width, height, |x, y| Rgba(paint(x, y)));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

const WHITE: [u8; 4] = [255, 255, 255, 255];

async fn serve_once() -> String {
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

/// Compares `captured` with `baseline` (None: no baseline file). Returns the result and the evidence folder.
async fn run(
    baseline: Option<Vec<u8>>,
    captured: Vec<u8>,
    tolerance: Option<u32>,
) -> (Ran, TempDir) {
    run_with_host(baseline, Arc::new(Fake(captured)), tolerance).await
}

async fn run_with_host(
    baseline: Option<Vec<u8>>,
    host: Arc<dyn BrowserHost>,
    tolerance: Option<u32>,
) -> (Ran, TempDir) {
    run_with_blocked_difference(baseline, host, tolerance, None).await
}

async fn run_with_blocked_difference(
    baseline: Option<Vec<u8>>,
    host: Arc<dyn BrowserHost>,
    tolerance: Option<u32>,
    blocked: Option<&str>,
) -> (Ran, TempDir) {
    let tree = TempDir::new();
    if let Some(bytes) = baseline {
        std::fs::write(tree.path().join("base.png"), bytes).unwrap();
    }
    let mut params = json!({ "frame": "home", "baseline": "base.png", "serve": "sleep 30", "url": serve_once().await });
    if let Some(t) = tolerance {
        params["tolerance_permille"] = json!(t);
    }
    let check: CrewCheck = serde_json::from_value(json!({
        "id": "chk-vis", "kind": "visual_compare", "proves": "the home page looks as agreed", "params": params
    }))
    .unwrap();
    let site = Site {
        worktree: tree.path(),
        deadline: Instant::now() + Duration::from_secs(60),
        base: None,
    };
    let evidence = TempDir::new();
    if let Some(hash) = blocked {
        std::fs::create_dir_all(
            evidence
                .path()
                .join("task/objects")
                .join(format!("{hash}.png")),
        )
        .unwrap();
    }
    let page = PageHost {
        host,
        evidence: evidence.path().join("task"),
    };
    let ran = run_check_with(&check, &site, Some(&page)).await;
    (ran, evidence)
}

#[tokio::test]
async fn an_identical_capture_passes_and_is_kept() {
    let same = png(100, 100, |_, _| WHITE);
    let (ran, evidence) = run(Some(same.clone()), same, None).await;
    assert_eq!(ran.outcome, CheckOutcome::Pass, "{ran:?}");
    assert_eq!(ran.artifacts.len(), 1);
    assert!(
        ran.log
            .ends_with("The capture is kept in the run's evidence for the person."),
        "{}",
        ran.log
    );
    assert!(
        evidence
            .path()
            .join("task/objects")
            .join(format!(
                "{}.png",
                ran.artifacts[0]
                    .hash
                    .as_str()
                    .strip_prefix("sha256:")
                    .unwrap()
            ))
            .is_file()
    );
}

#[tokio::test]
async fn a_difference_under_the_default_passes_and_over_it_fails_with_a_diff_image() {
    let base = png(100, 100, |_, _| WHITE);
    // 10 of 10 000 pixels = 0.1%: passes. 11 pixels: fails.
    let paint = |count: u32| {
        move |x: u32, y: u32| {
            if y == 0 && x < count {
                [0, 0, 0, 255]
            } else {
                WHITE
            }
        }
    };
    let (pass, _) = run(Some(base.clone()), png(100, 100, paint(10)), None).await;
    assert_eq!(pass.outcome, CheckOutcome::Pass, "{pass:?}");
    let (fail, evidence) = run(Some(base), png(100, 100, paint(11)), None).await;
    assert_eq!(fail.outcome, CheckOutcome::Fail, "{fail:?}");
    assert_eq!(fail.artifacts.len(), 2);
    assert!(
        fail.log.ends_with(
            "The capture and the difference are kept in the run's evidence for the person."
        ),
        "{}",
        fail.log
    );
    assert_eq!(
        fail.artifacts[1].name.as_ref().unwrap().as_str(),
        "Pixel difference"
    );
    assert!(
        evidence
            .path()
            .join("task/objects")
            .join(format!(
                "{}.png",
                fail.artifacts[1]
                    .hash
                    .as_str()
                    .strip_prefix("sha256:")
                    .unwrap()
            ))
            .is_file()
    );
    assert!(fail.names.contains(&"frame: home".to_owned()));
}

#[tokio::test]
async fn a_change_within_eight_per_channel_is_not_a_difference() {
    let base = png(50, 50, |_, _| WHITE);
    let (ran, _) = run(Some(base), png(50, 50, |_, _| [250, 250, 250, 255]), None).await;
    assert_eq!(ran.outcome, CheckOutcome::Pass, "{ran:?}");
}

#[tokio::test]
async fn zero_tolerance_tightens_and_another_size_fails() {
    let base = png(100, 100, |_, _| WHITE);
    let one = png(100, 100, |x, y| {
        if x == 0 && y == 0 {
            [0, 0, 0, 255]
        } else {
            WHITE
        }
    });
    let (strict, _) = run(Some(base.clone()), one, Some(0)).await;
    assert_eq!(strict.outcome, CheckOutcome::Fail, "{strict:?}");
    let (size, _) = run(Some(base), png(90, 100, |_, _| WHITE), None).await;
    assert_eq!(size.outcome, CheckOutcome::Fail, "{size:?}");
}

#[tokio::test]
async fn a_missing_baseline_is_an_error_and_is_never_created() {
    let (ran, _) = run(None, png(10, 10, |_, _| WHITE), None).await;
    assert_eq!(ran.outcome, CheckOutcome::Error, "{ran:?}");
}

#[tokio::test]
async fn a_host_failure_reads_the_same_and_keeps_the_detail_in_the_log() {
    let base = png(10, 10, |_, _| WHITE);
    let (ran, _) = run_with_host(
        Some(base),
        Arc::new(Failing(HostFailure("the webview process exited".into()))),
        None,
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

#[test]
fn a_looser_tolerance_or_an_unprotected_baseline_is_refused() {
    let key = |tolerance: serde_json::Value, protected: serde_json::Value| -> AnswerKey {
        serde_json::from_value(json!({
            "v": 0, "id": format!("sha256:{}", "b".repeat(64)), "crew_id": "crew-1",
            "created_at": "2026-11-29T00:00:00Z", "author": { "role": "lead", "engine": "claude", "member": "lead-1" }, "brief": format!("sha256:{}", "a".repeat(64)),
            "protected_paths": protected,
            "checks": [{ "id": "chk-vis", "kind": "visual_compare", "proves": "p", "params": {
                "frame": "home", "baseline": "ui/home.png", "serve": "x",
                "url": "http://127.0.0.1:1/", "tolerance_permille": tolerance } }]
        }))
        .unwrap()
    };
    let ok = key(json!(1), json!(["ui/**"])).validate();
    assert!(ok.is_ok(), "{ok:?}");
    assert!(
        key(json!(5), json!(["ui/**"])).validate().is_err(),
        "loosening is refused"
    );
    assert!(
        key(json!(1), json!(["src/**"])).validate().is_err(),
        "the baseline must be protected"
    );
}

#[tokio::test]
async fn an_optional_difference_write_failure_names_only_the_saved_capture() {
    let base = png(100, 100, |_, _| WHITE);
    let actual = png(100, 100, |_, _| [0, 0, 0, 255]);
    let (control, _) = run(Some(base.clone()), actual.clone(), None).await;
    assert_eq!(control.artifacts.len(), 2);
    let hash = control.artifacts[1]
        .hash
        .as_str()
        .strip_prefix("sha256:")
        .unwrap();
    let (blocked, _) =
        run_with_blocked_difference(Some(base), Arc::new(Fake(actual)), None, Some(hash)).await;
    assert_eq!(blocked.outcome, CheckOutcome::Fail);
    assert_eq!(blocked.artifacts.len(), 1);
    assert_eq!(
        blocked.artifacts[0].name.as_ref().unwrap().as_str(),
        "Page capture"
    );
    assert!(
        blocked.log.ends_with(
            "The capture is kept in the run's evidence for the person; the difference image could not be kept."
        ),
        "{}",
        blocked.log
    );
}
