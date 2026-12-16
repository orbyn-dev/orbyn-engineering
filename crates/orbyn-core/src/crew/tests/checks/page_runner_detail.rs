//! What the four page runners record on `Ran.page`: only what the host reported, as counts and ids, and nothing for a check
//! that observed nothing. The accessibility cases also go through the verifier into the stored Evidence and the Run page.
#![cfg(unix)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use image::{ImageFormat, Rgba, RgbaImage};
use orbyn_contracts::{CheckOutcome, CrewCheck, PageDetail};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::crew::browser::{
    BrowserHost, HostFailure, PageHost, PageMetrics, PageReport, PageRequest,
};
use crate::crew::checks::{Ran, Site, run_check_with};
use crate::crew::tests::flow::run_page::{built_noting, evidence_for};
use crate::crew::tests::review::support::arc;
use crate::crew::tests::support::harness::{Turn, brief, world};
use crate::testing::TempDir;

/// Answers every load with the reports in the list, in order, repeating the last.
struct Fake(Mutex<Vec<Result<PageReport, HostFailure>>>);

#[async_trait]
impl BrowserHost for Fake {
    async fn page(&self, _request: PageRequest) -> Result<PageReport, HostFailure> {
        let mut left = self.0.lock().unwrap();
        if left.len() > 1 {
            left.remove(0)
        } else {
            left[0].clone()
        }
    }
}

fn host(answers: Vec<Result<PageReport, HostFailure>>) -> Arc<dyn BrowserHost> {
    Arc::new(Fake(Mutex::new(answers)))
}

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

async fn run_in(tree: &TempDir, check: Value, host: Arc<dyn BrowserHost>) -> Ran {
    let check: CrewCheck = serde_json::from_value(check).unwrap();
    let site = Site {
        worktree: tree.path(),
        deadline: Instant::now() + Duration::from_secs(60),
        base: None,
    };
    let page = PageHost {
        host,
        evidence: tree.path().join("evidence"),
    };
    run_check_with(&check, &site, Some(&page)).await
}

async fn run(check: Value, host: Arc<dyn BrowserHost>) -> Ran {
    run_in(&TempDir::new(), check, host).await
}

// ---- preview ----

async fn preview(answer: Result<PageReport, HostFailure>) -> Ran {
    let url = serve_once().await;
    run(
        json!({ "id": "chk-p", "kind": "preview", "proves": "it loads",
            "params": { "serve": "sleep 30", "url": url } }),
        host(vec![answer]),
    )
    .await
}

fn seen(status: u16, errors: &[&str]) -> Result<PageReport, HostFailure> {
    Ok(PageReport {
        status,
        console_errors: errors.iter().map(|line| (*line).to_owned()).collect(),
        ..PageReport::default()
    })
}

#[tokio::test]
async fn a_clean_preview_records_the_status_and_no_console_errors() {
    let ran = preview(seen(200, &[])).await;
    assert_eq!(ran.outcome, CheckOutcome::Pass, "{ran:?}");
    assert_eq!(
        ran.page,
        Some(PageDetail::Preview {
            status: Some(200),
            console_errors: 0,
            first_errors: Vec::new(),
            truncated: false,
        })
    );
}

#[tokio::test]
async fn a_failing_preview_records_the_count_and_the_first_three_errors() {
    let ran = preview(seen(
        200,
        &[" first ", "second", "third", "fourth", "fifth"],
    ))
    .await;
    assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
    assert_eq!(
        ran.page,
        Some(PageDetail::Preview {
            status: Some(200),
            console_errors: 5,
            first_errors: vec!["first".into(), "second".into(), "third".into()],
            truncated: false,
        })
    );
    let bad_status = preview(seen(500, &[])).await;
    assert_eq!(bad_status.outcome, CheckOutcome::Fail);
    let Some(PageDetail::Preview { status, .. }) = bad_status.page else {
        panic!("a preview that loaded keeps its detail");
    };
    assert_eq!(status, Some(500));
}

#[tokio::test]
async fn a_preview_that_could_not_load_records_nothing() {
    let ran = preview(Err(HostFailure("webview crashed".into()))).await;
    assert_eq!(ran.outcome, CheckOutcome::Error, "{ran:?}");
    assert_eq!(ran.page, None);
}

// ---- accessibility ----

const A11Y_URL: &str = "http://127.0.0.1:1/";

fn a11y_check() -> Value {
    json!({ "id": "chk-a11y", "kind": "accessibility_audit",
        "proves": "the page is readable", "params": { "url": A11Y_URL } })
}

fn probe(violations: Value) -> Result<PageReport, HostFailure> {
    Ok(PageReport {
        status: 200,
        probe: Some(json!({ "violations": violations })),
        ..PageReport::default()
    })
}

#[tokio::test]
async fn an_accessibility_pass_and_fail_record_counts_and_the_runners_own_rule_ids() {
    let clean = run(a11y_check(), host(vec![probe(json!([]))])).await;
    assert_eq!(clean.outcome, CheckOutcome::Pass);
    assert_eq!(
        clean.page,
        Some(PageDetail::Accessibility {
            violations: 0,
            minor: 0,
            moderate: 0,
            serious: 0,
            critical: 0,
            rules: Vec::new(),
            truncated: false,
        })
    );

    let note = run(
        a11y_check(),
        host(vec![probe(
            json!([{ "rule": "heading-one", "selector": "html", "count": 1 }]),
        )]),
    )
    .await;
    assert_eq!(note.outcome, CheckOutcome::Pass, "a moderate note passes");
    assert_eq!(
        note.page,
        Some(PageDetail::Accessibility {
            violations: 1,
            minor: 0,
            moderate: 1,
            serious: 0,
            critical: 0,
            rules: vec!["heading-one".into()],
            truncated: false,
        })
    );

    let fail = run(
        a11y_check(),
        host(vec![probe(json!([
            { "rule": "img-alt", "selector": "img.a", "count": 2 },
            { "rule": "img-alt", "selector": "img.b", "count": 1 },
            { "rule": "heading-one", "selector": "html", "count": 1 },
        ]))]),
    )
    .await;
    assert_eq!(fail.outcome, CheckOutcome::Fail, "{fail:?}");
    assert_eq!(
        fail.page,
        Some(PageDetail::Accessibility {
            violations: 3,
            minor: 0,
            moderate: 1,
            serious: 2,
            critical: 0,
            rules: vec!["img-alt".into(), "heading-one".into()],
            truncated: false,
        })
    );
}

#[tokio::test]
async fn an_accessibility_check_that_observed_nothing_records_nothing() {
    for answer in [
        Err(HostFailure("webview crashed".into())),
        probe(json!([{ "rule": "made-up", "selector": "html", "count": 1 }])),
        probe(json!("not a list")),
    ] {
        let ran = run(a11y_check(), host(vec![answer])).await;
        assert_eq!(ran.outcome, CheckOutcome::Error, "{ran:?}");
        assert_eq!(ran.page, None);
    }
}

// ---- performance budget ----

async fn budget(metric: &str, max: u64, loads: Vec<PageMetrics>) -> Ran {
    let url = serve_once().await;
    let answers = loads
        .into_iter()
        .map(|metrics| {
            Ok(PageReport {
                status: 200,
                metrics: Some(metrics),
                ..PageReport::default()
            })
        })
        .collect();
    run(
        json!({ "id": "chk-perf", "kind": "performance_budget", "proves": "it stays light",
            "params": { "serve": "sleep 30", "url": url, "metric": metric, "max": max } }),
        host(answers),
    )
    .await
}

#[tokio::test]
async fn a_budget_records_the_metric_the_value_and_the_limit_it_was_judged_against() {
    let pass = budget(
        "total_bytes",
        1000,
        vec![PageMetrics {
            total_bytes: Some(500),
            ..PageMetrics::default()
        }],
    )
    .await;
    assert_eq!(pass.outcome, CheckOutcome::Pass, "{pass:?}");
    assert_eq!(
        pass.page,
        Some(PageDetail::Performance {
            metric: "total_bytes".into(),
            measured: 500,
            limit: 1000,
            unit: "bytes".into(),
            truncated: false,
        })
    );

    let lcp = |ms| PageMetrics {
        lcp_ms: Some(ms),
        ..PageMetrics::default()
    };
    // The median of three loads is 200; the limit is 150 plus its 20% noise margin.
    let fail = budget("lcp_ms", 150, vec![lcp(100), lcp(300), lcp(200)]).await;
    assert_eq!(fail.outcome, CheckOutcome::Fail, "{fail:?}");
    assert_eq!(
        fail.page,
        Some(PageDetail::Performance {
            metric: "lcp_ms".into(),
            measured: 200,
            limit: 180,
            unit: "ms".into(),
            truncated: false,
        })
    );

    let nodes = budget(
        "dom_nodes",
        100,
        vec![PageMetrics {
            dom_nodes: Some(250),
            ..PageMetrics::default()
        }],
    )
    .await;
    assert_eq!(nodes.outcome, CheckOutcome::Fail);
    let Some(PageDetail::Performance { unit, .. }) = nodes.page else {
        panic!("a measured budget keeps its detail");
    };
    assert_eq!(unit, "nodes");
}

#[tokio::test]
async fn a_budget_that_took_no_measurement_records_nothing() {
    let missing = budget("js_bytes", 100, vec![PageMetrics::default()]).await;
    assert_eq!(missing.outcome, CheckOutcome::Error, "{missing:?}");
    assert_eq!(missing.page, None);
}

// ---- visual compare ----

fn png(count: u32) -> Vec<u8> {
    let image = RgbaImage::from_fn(100, 100, |x, y| {
        if y == 0 && x < count {
            Rgba([0, 0, 0, 255])
        } else {
            Rgba([255, 255, 255, 255])
        }
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

async fn visual(baseline: Option<Vec<u8>>, capture: Vec<u8>) -> Ran {
    let tree = TempDir::new();
    if let Some(bytes) = baseline {
        std::fs::write(tree.path().join("base.png"), bytes).unwrap();
    }
    let answer = Ok(PageReport {
        status: 200,
        png: Some(capture),
        ..PageReport::default()
    });
    run_in(
        &tree,
        json!({ "id": "chk-vis", "kind": "visual_compare", "proves": "it looks as agreed",
            "params": { "frame": "home", "baseline": "base.png", "serve": "sleep 30",
                "url": serve_once().await } }),
        host(vec![answer]),
    )
    .await
}

#[tokio::test]
async fn a_visual_compare_records_the_pixel_counts_and_the_limit_in_parts_per_million() {
    let pass = visual(Some(png(0)), png(10)).await;
    assert_eq!(pass.outcome, CheckOutcome::Pass, "{pass:?}");
    assert_eq!(
        pass.page,
        Some(PageDetail::Visual {
            differing_pixels: 10,
            total_pixels: 10_000,
            limit_ppm: 1000,
            baseline: None,
            truncated: false,
        })
    );
    let fail = visual(Some(png(0)), png(11)).await;
    assert_eq!(fail.outcome, CheckOutcome::Fail, "{fail:?}");
    let Some(PageDetail::Visual {
        differing_pixels, ..
    }) = fail.page
    else {
        panic!("a compared capture keeps its detail");
    };
    assert_eq!(differing_pixels, 11);
}

#[tokio::test]
async fn a_visual_compare_that_compared_nothing_records_nothing() {
    let no_baseline = visual(None, png(0)).await;
    assert_eq!(no_baseline.outcome, CheckOutcome::Error, "{no_baseline:?}");
    assert_eq!(no_baseline.page, None);
    // A capture of another size is a failure with no pixel count to give.
    let other = {
        let small = RgbaImage::from_fn(10, 10, |_, _| Rgba([255, 255, 255, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        small.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let resized = visual(Some(png(0)), other).await;
    assert_eq!(resized.outcome, CheckOutcome::Fail, "{resized:?}");
    assert_eq!(resized.page, None);
}

// ---- through the verifier, the store and the Run page ----

fn a11y_key() -> Value {
    json!({
        "checks": [{ "id": "chk-a11y", "kind": "accessibility_audit",
            "params": { "url": A11Y_URL }, "proves": "The page is readable." }],
        "protected_paths": ["tests/**"]
    })
}

#[tokio::test]
async fn the_stored_evidence_and_the_run_page_carry_the_runners_detail() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    w.core.set_browser_host(Some(host(vec![probe(json!([
        { "rule": "heading-one", "selector": "html", "count": 1 }
    ]))])));
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            a11y_key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;

    let want = PageDetail::Accessibility {
        violations: 1,
        minor: 0,
        moderate: 1,
        serious: 0,
        critical: 0,
        rules: vec!["heading-one".into()],
        truncated: false,
    };
    assert_eq!(evidence_for(&w, &id, "chk-a11y").page, Some(want.clone()));
    let checks = w.core.crew_flow_run(&id).unwrap().checks;
    assert!(
        checks.iter().any(|row| row.page.as_ref() == Some(&want)),
        "{checks:?}"
    );
}

#[tokio::test]
async fn a_failed_page_check_is_stored_with_its_detail_and_an_unobserved_one_without() {
    for (answer, want) in [
        (
            probe(json!([{ "rule": "img-alt", "selector": "img", "count": 4 }])),
            Some(PageDetail::Accessibility {
                violations: 1,
                minor: 0,
                moderate: 0,
                serious: 1,
                critical: 0,
                rules: vec!["img-alt".into()],
                truncated: false,
            }),
        ),
        (Err(HostFailure("webview crashed".into())), None),
    ] {
        let w = world(
            true,
            arc(|n, root| match n {
                0 => {
                    std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
                    Turn::Report(json!({ "summary": "Added it." }))
                }
                _ => Turn::Hang,
            }),
        )
        .await;
        w.core.set_browser_host(Some(host(vec![answer])));
        let (reply, error) = w
            .start(
                brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
                a11y_key(),
            )
            .await;
        assert!(!error, "{reply}");
        let id = reply["task"].as_str().unwrap().to_owned();
        w.until("the first round's evidence", |w| {
            !w.core.store.crew_evidence(&id).unwrap().is_empty()
        })
        .await;
        assert_eq!(evidence_for(&w, &id, "chk-a11y").page, want);
    }
}

#[tokio::test]
async fn a_failing_preview_retains_the_capture_it_successfully_saved() {
    for (status, errors) in [(200, vec!["console failure".to_owned()]), (503, Vec::new())] {
        let tree = TempDir::new();
        let bytes = png(0);
        let url = serve_once().await;
        let ran = run_in(
            &tree,
            json!({ "id": "chk-preview-shot", "kind": "preview", "proves": "private",
                "params": { "serve": "sleep 30", "url": url, "screenshot": true } }),
            host(vec![Ok(PageReport {
                status,
                png: Some(bytes.clone()),
                console_errors: errors,
                ..PageReport::default()
            })]),
        )
        .await;
        assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
        assert_eq!(ran.artifacts.len(), 1);
        let artifact = &ran.artifacts[0];
        let expected = crate::util::sha256_hex(&bytes);
        assert_eq!(artifact.kind, orbyn_contracts::ArtifactKind::Screenshot);
        assert_eq!(artifact.name.as_ref().unwrap().as_str(), "Page capture");
        assert_eq!(artifact.hash.as_str(), format!("sha256:{expected}"));
        assert_eq!(
            std::fs::read(
                tree.path()
                    .join("evidence/objects")
                    .join(format!("{expected}.png"))
            )
            .unwrap(),
            bytes
        );
    }
}
