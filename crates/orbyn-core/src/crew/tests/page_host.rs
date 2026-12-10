//! `screenshot_only` against a fake desktop host (D1): the check passes on a captured image, fails on a bad status, errors
//! when the host cannot answer, and is `skipped` where no host is registered. The image is kept for the person and never
//! appears in the result.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_contracts::{CheckOutcome, CrewCheck};
use serde_json::json;

use crate::crew::browser::{BrowserHost, HostFailure, PageHost, PageReport, PageRequest};
use crate::crew::checks::{Site, run_check_with};
use crate::testing::TempDir;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest-of-image";

struct Fake(Result<PageReport, HostFailure>);

#[async_trait]
impl BrowserHost for Fake {
    async fn page(&self, request: PageRequest) -> Result<PageReport, HostFailure> {
        assert_eq!(request.viewport, (1280, 800));
        assert!(request.screenshot);
        self.0.clone()
    }
}

fn check() -> CrewCheck {
    serde_json::from_value(json!({
        "id": "chk-shot",
        "kind": "screenshot_only",
        "proves": "the page renders",
        "params": { "url": "http://127.0.0.1:1/" }
    }))
    .unwrap()
}

async fn run(
    host: Option<Result<PageReport, HostFailure>>,
) -> (crate::crew::checks::Ran, TempDir, TempDir) {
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
    let ran = run_check_with(&check(), &site, page.as_ref()).await;
    (ran, tree, evidence)
}

fn report(status: u16, png: Option<&[u8]>) -> PageReport {
    PageReport {
        status,
        png: png.map(<[u8]>::to_vec),
        console_errors: Vec::new(),
        metrics: None,
        probe: None,
    }
}

#[tokio::test]
async fn a_captured_image_passes_and_is_kept_for_the_person() {
    let (ran, _tree, evidence) = run(Some(Ok(report(200, Some(PNG))))).await;
    assert_eq!(ran.outcome, CheckOutcome::Pass, "{ran:?}");
    let kept = std::fs::read(evidence.path().join("task-1/objects").join(format!(
        "{}.png",
        crate::util::hex(&<sha2::Sha256 as sha2::Digest>::digest(PNG))
    )))
    .unwrap();
    assert_eq!(kept, PNG);
    assert!(ran.log.contains("sha256"), "{}", ran.log);
    assert!(!ran.log.contains("rest-of-image"));
    assert_eq!(ran.artifacts.len(), 1);
    assert!(
        !ran.log.contains(evidence.path().to_str().unwrap()),
        "the path stays out of the record"
    );
}

#[tokio::test]
async fn a_page_that_answers_with_an_error_status_fails() {
    let (ran, _tree, evidence) = run(Some(Ok(report(500, Some(PNG))))).await;
    assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
    assert!(
        !evidence
            .path()
            .join("task-1/objects")
            .join(format!(
                "{}.png",
                crate::util::hex(&<sha2::Sha256 as sha2::Digest>::digest(PNG))
            ))
            .exists()
    );
}

#[tokio::test]
async fn a_host_that_cannot_answer_or_sends_no_png_is_an_error_not_a_pass() {
    for answer in [
        Err(HostFailure("webview crashed".into())),
        Ok(report(200, None)),
        Ok(report(200, Some(b"not a png"))),
    ] {
        let (ran, _tree, _evidence) = run(Some(answer)).await;
        assert_eq!(ran.outcome, CheckOutcome::Error, "{ran:?}");
        assert!(ran.artifacts.is_empty());
    }
}

#[tokio::test]
async fn without_a_host_the_check_is_skipped_with_its_limit() {
    let (ran, _tree, _evidence) = run(None).await;
    assert_eq!(ran.outcome, CheckOutcome::Skipped, "{ran:?}");
    assert!(ran.artifacts.is_empty());
    assert!(ran.reason.unwrap_or_default().contains("browser engine"));
}
