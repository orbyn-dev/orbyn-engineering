//! `accessibility_audit` (D5) against a fake desktop host: our own probe set's plain answer is
//! parsed here, a serious violation fails, a moderate one is a note unless the key raises the bar,
//! the caps hold, and a malformed host answer is an error rather than a pass. With no host the kind
//! stays skipped with its limit, which says colour contrast is not checked.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_contracts::{CheckOutcome, CrewCheck};
use serde_json::{Value, json};

use crate::crew::browser::{BrowserHost, HostFailure, PageHost, PageReport, PageRequest};
use crate::crew::checks::{Ran, Site, run_check_with};
use crate::testing::TempDir;

const URL: &str = "http://127.0.0.1:1/";
const LIMIT: &str = "Colour contrast is not checked.";

struct Fake(Result<PageReport, HostFailure>);

#[async_trait]
impl BrowserHost for Fake {
    async fn page(&self, request: PageRequest) -> Result<PageReport, HostFailure> {
        assert_eq!(request.viewport, (1280, 800));
        assert!(!request.screenshot);
        assert!(
            request
                .probe
                .as_deref()
                .is_some_and(|probe| probe.contains("document.title")),
            "the audit must inject its own probe script"
        );
        self.0.clone()
    }
}

fn check(impact: Option<&str>) -> CrewCheck {
    let params = match impact {
        Some(impact) => json!({ "url": URL, "impact": impact }),
        None => json!({ "url": URL }),
    };
    serde_json::from_value(json!({
        "id": "chk-a11y",
        "kind": "accessibility_audit",
        "proves": "the page is readable by assistive technology",
        "params": params
    }))
    .unwrap()
}

fn ok(probe: Value) -> Result<PageReport, HostFailure> {
    Ok(PageReport {
        status: 200,
        probe: Some(probe),
        ..PageReport::default()
    })
}

fn one(rule: &str, selector: &str, count: u64) -> Value {
    json!({ "violations": [{ "rule": rule, "selector": selector, "count": count }] })
}

async fn run(answer: Option<Result<PageReport, HostFailure>>, impact: Option<&str>) -> Ran {
    let tree = TempDir::new();
    let evidence = TempDir::new();
    let site = Site {
        worktree: tree.path(),
        deadline: Instant::now() + Duration::from_secs(60),
        base: None,
    };
    let page = answer.map(|answer| PageHost {
        host: Arc::new(Fake(answer)),
        evidence: evidence.path().join("task-1"),
    });
    run_check_with(&check(impact), &site, page.as_ref()).await
}

#[tokio::test]
async fn a_clean_page_passes_and_the_report_names_what_it_does_not_cover() {
    let ran = run(Some(ok(json!({ "violations": [] }))), None).await;
    assert_eq!(ran.outcome, CheckOutcome::Pass, "{ran:?}");
    assert!(ran.reason.is_none(), "{ran:?}");
    assert!(ran.names.is_empty(), "{ran:?}");
    assert!(
        ran.log.contains("No accessibility violations"),
        "{}",
        ran.log
    );
    assert!(ran.log.contains(LIMIT), "{}", ran.log);
}

#[tokio::test]
async fn every_serious_rule_fails_and_names_its_rule_and_selector() {
    for rule in [
        "document-lang",
        "document-title",
        "img-alt",
        "control-name",
        "button-name",
        "link-name",
    ] {
        let ran = run(Some(ok(one(rule, "img.hero", 2))), None).await;
        assert_eq!(ran.outcome, CheckOutcome::Fail, "{rule}: {ran:?}");
        assert!(
            ran.log.contains(rule) && ran.log.contains("serious"),
            "{rule}: {}",
            ran.log
        );
        assert!(
            ran.names.iter().any(|name| name.contains(rule)),
            "{rule}: {:?}",
            ran.names
        );
        assert!(
            ran.reason.clone().unwrap_or_default().contains("serious"),
            "{rule}: {ran:?}"
        );
    }
}

#[tokio::test]
async fn every_moderate_rule_is_a_note_and_counts_are_kept() {
    for rule in ["heading-one", "heading-order", "duplicate-id", "tabindex"] {
        let ran = run(Some(ok(one(rule, "h2.section", 7))), None).await;
        assert_eq!(ran.outcome, CheckOutcome::Pass, "{rule}: {ran:?}");
        assert!(
            ran.log.contains("note:") && ran.log.contains(rule),
            "{rule}: {}",
            ran.log
        );
        assert!(
            ran.log.contains("(7 occurrence(s))"),
            "{rule} loses its count: {}",
            ran.log
        );
        assert!(ran.reason.is_none(), "{rule}: {ran:?}");
    }
}

#[tokio::test]
async fn the_key_can_raise_the_bar_to_moderate_but_never_lower_it() {
    let moderate = || Some(ok(one("heading-order", "h3.deep", 1)));
    let raised = run(moderate(), Some("moderate")).await;
    assert_eq!(raised.outcome, CheckOutcome::Fail, "{raised:?}");
    assert!(
        raised
            .reason
            .clone()
            .unwrap_or_default()
            .contains("moderate"),
        "{raised:?}"
    );
    for impact in ["minor", "serious", "critical"] {
        let lowered = run(moderate(), Some(impact)).await;
        assert_eq!(
            lowered.outcome,
            CheckOutcome::Pass,
            "impact {impact} lowered the bar: {lowered:?}"
        );
        assert!(!lowered.log.contains("fail:"), "{impact}: {}", lowered.log);
    }
}

#[tokio::test]
async fn over_cap_answers_keep_fifty_violations_and_two_hundred_selector_characters() {
    let many: Vec<Value> = (0..55)
        .map(|n| json!({ "rule": "img-alt", "selector": format!("img.{n}"), "count": 1 }))
        .collect();
    let ran = run(Some(ok(json!({ "violations": many }))), None).await;
    assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
    assert_eq!(ran.names.len(), 50, "{ran:?}");
    assert!(ran.log.contains("img.49"), "{}", ran.log);
    assert!(!ran.log.contains("img.50"), "{}", ran.log);

    let long = format!("img.{}", "a".repeat(300));
    let ran = run(Some(ok(one("img-alt", &long, 1))), None).await;
    assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
    let selector = ran.names[0]
        .split_once(": ")
        .map(|(_, selector)| selector)
        .unwrap();
    assert_eq!(selector.chars().count(), 200, "{selector}");
    assert!(!ran.log.contains(&long), "{}", ran.log);
}

#[tokio::test]
async fn a_malformed_or_missing_host_answer_is_an_error_not_a_pass() {
    let answers: Vec<Result<PageReport, HostFailure>> = vec![
        ok(json!({ "violations": "not a list" })),
        ok(json!({ "violations": [{ "rule": "made-up", "selector": "html", "count": 1 }] })),
        ok(one("document-lang", "html", 0)),
        ok(json!({
            "violations": [{ "rule": "document-lang", "selector": "html", "count": 1, "extra": true }]
        })),
        ok(json!("not JSON")),
        Ok(PageReport {
            status: 200,
            ..PageReport::default()
        }),
        Err(HostFailure("webview crashed".into())),
    ];
    for answer in answers {
        let ran = run(Some(answer), None).await;
        assert_eq!(ran.outcome, CheckOutcome::Error, "{ran:?}");
        assert!(ran.reason.is_some(), "{ran:?}");
    }
}

#[tokio::test]
async fn a_page_that_does_not_answer_a_success_status_fails() {
    let ran = run(
        Some(Ok(PageReport {
            status: 500,
            ..PageReport::default()
        })),
        None,
    )
    .await;
    assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
    assert!(ran.names.contains(&"status: 500".to_owned()), "{ran:?}");
    assert!(ran.log.contains(LIMIT), "{}", ran.log);
}

#[tokio::test]
async fn without_a_host_the_check_is_skipped_with_its_existing_limit() {
    let ran = run(None, None).await;
    assert_eq!(ran.outcome, CheckOutcome::Skipped, "{ran:?}");
    let reason = ran.reason.unwrap_or_default();
    assert!(reason.contains("browser engine"), "{reason}");
    assert!(reason.contains(LIMIT), "{reason}");
}
