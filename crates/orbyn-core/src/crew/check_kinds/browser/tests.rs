use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest-of-image";

fn ask() -> PageRequest {
    PageRequest {
        url: "http://127.0.0.1:1/".to_owned(),
        viewport: VIEWPORT,
        screenshot: true,
        allowed: Duration::from_secs(30),
        settle: Duration::ZERO,
        metrics: false,
        probe: None,
    }
}

fn attached() -> (
    Arc<crate::host::shell::ShellBridge>,
    tokio::sync::mpsc::UnboundedReceiver<Value>,
) {
    let bridge = Arc::new(crate::host::shell::ShellBridge::default());
    let (lines, sent) = tokio::sync::mpsc::unbounded_channel();
    bridge.attach(lines);
    (bridge, sent)
}

#[test]
fn the_image_is_refused_over_the_limit_and_never_in_part() {
    use base64::Engine as _;
    let base64 = base64::engine::general_purpose::STANDARD;
    let field = base64.encode(PNG);
    assert_eq!(image(&field, PNG.len()).unwrap(), PNG);
    assert_eq!(
        image(&field, PNG.len() - 1).unwrap_err().0,
        "The desktop app's image was larger than the limit."
    );
    assert!(image("not base64 at all", 1024).is_err());
}

#[test]
fn an_answer_carries_the_status_and_only_an_image_when_one_was_sent() {
    use base64::Engine as _;
    let report = answer(&json!({ "status": 204 }), &ask()).unwrap();
    assert_eq!((report.status, report.png), (204, None));
    let field = base64::engine::general_purpose::STANDARD.encode(PNG);
    let report = answer(&json!({ "status": 200, "png_base64": field }), &ask()).unwrap();
    assert_eq!(report.status, 200);
    assert_eq!(report.png.as_deref(), Some(PNG));
    // The shell's own sentence is the failure, unchanged.
    let why = answer(
        &json!({ "error": "The page tried to leave loopback." }),
        &ask(),
    )
    .unwrap_err();
    assert_eq!(why.0, "The page tried to leave loopback.");
    // A report without a status is not read as 0.
    assert!(answer(&json!({ "png_base64": field }), &ask()).is_err());
    assert!(answer(&json!({ "status": 70000 }), &ask()).is_err());
}

const PROBE: &str = "(() => ({ violations: [] }))()";

fn settling() -> PageRequest {
    PageRequest {
        settle: Duration::from_secs(5),
        ..ask()
    }
}

fn measuring() -> PageRequest {
    PageRequest {
        metrics: true,
        ..ask()
    }
}

fn probing() -> PageRequest {
    PageRequest {
        probe: Some(PROBE.to_owned()),
        ..ask()
    }
}

fn everything() -> PageRequest {
    PageRequest {
        settle: Duration::from_secs(5),
        metrics: true,
        probe: Some(PROBE.to_owned()),
        ..ask()
    }
}

fn caps_all() -> Value {
    json!({ "console": true, "metrics": true, "probe": true })
}

#[test]
fn the_request_asks_for_a_console_and_measures_only_when_the_check_reads_them() {
    let plain = request_line("r1", &ask());
    assert!(plain.get("console_ms").is_none());
    assert!(plain.get("metrics").is_none());
    let line = request_line("r1", &everything());
    assert_eq!(line["console_ms"], 5_000);
    assert_eq!(line["metrics"], true);
    let long = PageRequest {
        settle: Duration::from_secs(60),
        ..ask()
    };
    assert_eq!(request_line("r1", &long)["console_ms"], 10_000);
}

#[test]
fn an_old_shell_without_caps_is_refused_for_what_it_cannot_serve() {
    let old = json!({ "status": 200, "console_errors": [], "metrics": {}, "probe": {} });
    assert_eq!(
        answer(&old, &settling()).unwrap_err().0,
        "This desktop build cannot read the page's console yet."
    );
    assert_eq!(
        answer(&old, &measuring()).unwrap_err().0,
        "This desktop build cannot measure the page yet."
    );
    assert_eq!(
        answer(&old, &probing()).unwrap_err().0,
        "This desktop build cannot run a page probe yet."
    );
    // A cap that is false, or `caps` that is not an object, declares nothing.
    let denied = json!({ "status": 200, "caps": { "console": false, "metrics": "yes" } });
    assert!(answer(&denied, &settling()).is_err());
    assert!(answer(&denied, &measuring()).is_err());
    assert!(answer(&json!({ "status": 200, "caps": true }), &probing()).is_err());
    // The plain screenshot job needs none of them.
    assert_eq!(
        answer(&json!({ "status": 200 }), &ask()).unwrap().status,
        200
    );
}

#[tokio::test]
async fn an_old_shell_is_asked_and_its_answer_is_refused_afterwards() {
    let (bridge, mut sent) = attached();
    let host = ShellBrowserHost::new(bridge.clone());
    let waiting = tokio::spawn(async move { host.page(settling()).await });
    let asked = sent.recv().await.unwrap();
    assert_eq!(asked["console_ms"], 5_000);
    bridge.on_line(&answer_line(&asked_id(&asked)));
    assert_eq!(
        waiting.await.unwrap().unwrap_err().0,
        "This desktop build cannot read the page's console yet."
    );
    assert_eq!(bridge.pending_pages(), 0);
}

#[test]
fn a_declared_shell_answers_with_its_console_measures_and_probe() {
    let reported = json!({
        "status": 200,
        "caps": caps_all(),
        "console_errors": ["Uncaught TypeError: x is undefined"],
        "metrics": { "total_bytes": 1200, "js_bytes": 800, "dom_nodes": 42, "lcp_ms": 310,
            "future_key": "ignored" },
        "probe": { "violations": [] },
    });
    let report = answer(&reported, &everything()).unwrap();
    assert_eq!(
        report.console_errors,
        vec!["Uncaught TypeError: x is undefined".to_owned()]
    );
    assert_eq!(
        report.metrics,
        Some(PageMetrics {
            total_bytes: Some(1200),
            js_bytes: Some(800),
            dom_nodes: Some(42),
            lcp_ms: Some(310),
        })
    );
    assert_eq!(report.probe, Some(json!({ "violations": [] })));
}

#[test]
fn a_field_the_request_did_not_ask_for_is_ignored_even_when_present() {
    let reported = json!({
        "status": 200,
        "caps": caps_all(),
        "console_errors": ["boom"],
        "metrics": { "total_bytes": 1 },
        "probe": { "violations": [1] },
    });
    let report = answer(&reported, &ask()).unwrap();
    assert!(report.console_errors.is_empty());
    assert_eq!(report.metrics, None);
    assert_eq!(report.probe, None);
    // Even malformed values for fields nobody asked for do not matter.
    let junk = json!({ "status": 200, "caps": caps_all(), "console_errors": 7, "metrics": -1 });
    assert!(answer(&junk, &ask()).is_ok());
    // Only the asked-for field needs its cap.
    let console_only = json!({ "status": 200, "caps": { "console": true }, "console_errors": [] });
    assert!(answer(&console_only, &settling()).is_ok());
    assert!(answer(&console_only, &everything()).is_err());
}

#[test]
fn the_console_is_cut_to_twenty_lines_counting_the_closing_one() {
    let lines: Vec<String> = (0..25).map(|n| format!("error {n}")).collect();
    let reported = json!({ "status": 200, "caps": caps_all(), "console_errors": lines });
    let report = answer(&reported, &settling()).unwrap();
    assert_eq!(report.console_errors.len(), 20);
    assert_eq!(report.console_errors[0], "error 0");
    assert_eq!(report.console_errors[18], "error 18");
    assert_eq!(
        report.console_errors[19],
        "6 more console messages were cut."
    );
    // Exactly twenty is whole.
    let twenty: Vec<String> = (0..20).map(|n| n.to_string()).collect();
    let reported = json!({ "status": 200, "caps": caps_all(), "console_errors": twenty });
    assert_eq!(
        answer(&reported, &settling()).unwrap().console_errors.len(),
        20
    );
}

#[test]
fn a_console_line_is_cut_to_300_characters_without_splitting_one() {
    let long = "é".repeat(400);
    let exact = "x".repeat(300);
    let reported = json!({ "status": 200, "caps": caps_all(),
        "console_errors": [long, exact.clone()] });
    let report = answer(&reported, &settling()).unwrap();
    assert_eq!(report.console_errors[0], "é".repeat(300));
    assert_eq!(report.console_errors[1], exact);
}

#[test]
fn a_console_answer_that_is_not_strings_is_refused() {
    let sentence = "The desktop app's console answer was not readable.";
    for bad in [
        json!([1]),
        json!(["ok", null]),
        json!([["nested"]]),
        json!("text"),
        json!({}),
    ] {
        let reported = json!({ "status": 200, "caps": caps_all(), "console_errors": bad });
        assert_eq!(answer(&reported, &settling()).unwrap_err().0, sentence);
    }
    // Declared but silent is an empty console.
    let silent = json!({ "status": 200, "caps": caps_all() });
    assert!(
        answer(&silent, &settling())
            .unwrap()
            .console_errors
            .is_empty()
    );
}

#[test]
fn a_measure_the_host_could_not_take_is_none_and_never_zero() {
    let reported = json!({ "status": 200, "caps": caps_all(),
        "metrics": { "total_bytes": 10, "js_bytes": null, "dom_nodes": 0 } });
    let metrics = answer(&reported, &measuring()).unwrap().metrics.unwrap();
    assert_eq!(
        metrics,
        PageMetrics {
            total_bytes: Some(10),
            js_bytes: None,
            dom_nodes: Some(0),
            lcp_ms: None,
        }
    );
    let silent = json!({ "status": 200, "caps": caps_all() });
    assert_eq!(answer(&silent, &measuring()).unwrap().metrics, None);
}

#[test]
fn a_measure_of_any_other_type_is_refused() {
    let sentence = "The desktop app's page measures were not readable.";
    for bad in [
        json!({ "total_bytes": -1 }),
        json!({ "js_bytes": 1.5 }),
        json!({ "dom_nodes": "42" }),
        json!({ "lcp_ms": true }),
        json!({ "lcp_ms": [1] }),
        json!("fast"),
        json!(12),
    ] {
        let reported = json!({ "status": 200, "caps": caps_all(), "metrics": bad });
        assert_eq!(answer(&reported, &measuring()).unwrap_err().0, sentence);
    }
}

#[test]
fn a_probe_answer_over_64_kib_is_refused_and_one_at_the_limit_is_kept() {
    // A JSON string costs its length plus two quotes.
    let at_limit = json!("a".repeat(MAX_PROBE_BYTES - 2));
    let reported = json!({ "status": 200, "caps": caps_all(), "probe": at_limit });
    assert_eq!(answer(&reported, &probing()).unwrap().probe, Some(at_limit));
    let over = json!("a".repeat(MAX_PROBE_BYTES - 1));
    let reported = json!({ "status": 200, "caps": caps_all(), "probe": over });
    assert_eq!(
        answer(&reported, &probing()).unwrap_err().0,
        "The desktop app's probe answer was larger than the limit."
    );
}

#[test]
fn a_probe_answer_nested_deeper_than_eight_levels_is_refused() {
    let nested = |levels: usize| {
        (0..levels).fold(json!("leaf"), |inner, level| {
            if level % 2 == 0 {
                json!([inner])
            } else {
                json!({ "k": inner })
            }
        })
    };
    let reported = json!({ "status": 200, "caps": caps_all(), "probe": nested(8) });
    assert!(answer(&reported, &probing()).is_ok());
    let reported = json!({ "status": 200, "caps": caps_all(), "probe": nested(9) });
    assert_eq!(
        answer(&reported, &probing()).unwrap_err().0,
        "The desktop app's probe answer was not readable."
    );
    // Scalars of every JSON type are plain data too.
    for scalar in [json!(null), json!(true), json!(3.5), json!("s")] {
        let reported = json!({ "status": 200, "caps": caps_all(), "probe": scalar });
        assert_eq!(answer(&reported, &probing()).unwrap().probe, Some(scalar));
    }
}

#[test]
fn a_probe_is_plain_data_on_the_request_and_its_answer_is_kept_whole() {
    let line = request_line("r1", &probing());
    assert_eq!(line["probe"], PROBE);
    assert!(request_line("r1", &ask()).get("probe").is_none());
    let reported = json!({ "status": 200, "caps": { "probe": true },
        "probe": { "violations": [] } });
    assert_eq!(
        answer(&reported, &probing()).unwrap().probe,
        Some(json!({ "violations": [] }))
    );
}

#[tokio::test]
async fn a_job_answers_with_what_the_shell_saw() {
    use base64::Engine as _;
    let (bridge, mut sent) = attached();
    let host = ShellBrowserHost::new(bridge.clone());
    let waiting = tokio::spawn(async move { host.page(ask()).await });
    let asked = sent.recv().await.unwrap();
    assert_eq!(asked["type"], "page_check");
    assert_eq!(asked["url"], "http://127.0.0.1:1/");
    assert_eq!(asked["viewport"], json!([VIEWPORT.0, VIEWPORT.1]));
    assert_eq!(asked["allowed_ms"], 30_000);
    assert_eq!(asked["screenshot"], true);
    let id = asked["request_id"].as_str().unwrap().to_owned();
    let field = base64::engine::general_purpose::STANDARD.encode(PNG);
    bridge.on_line(
        &json!({ "type": "page_check_answer", "request_id": id, "status": 200,
            "png_base64": field })
        .to_string(),
    );
    let report = waiting.await.unwrap().unwrap();
    assert_eq!((report.status, report.png.as_deref()), (200, Some(PNG)));
    // The answer took the job's registration; giving it back again is a no-op.
    assert_eq!(bridge.pending_pages(), 0);
}

/// The id the shell was asked to work on, as it reads it back.
fn asked_id(asked: &Value) -> String {
    asked["request_id"].as_str().unwrap().to_owned()
}

fn answer_line(id: &str) -> String {
    json!({ "type": "page_check_answer", "request_id": id, "status": 200 }).to_string()
}

#[tokio::test]
async fn a_wait_the_checks_own_deadline_stops_gives_its_registration_back() {
    let (bridge, mut sent) = attached();
    let host = ShellBrowserHost::new(bridge.clone());
    // The check's deadline starts before the job's own limit inside, so it is the one
    // that passes: the wait is dropped at its await, before anything after it runs.
    let stopped = tokio::time::timeout(Duration::from_millis(20), host.page(ask())).await;
    assert!(stopped.is_err());
    let asked = sent.try_recv().unwrap();
    assert_eq!(bridge.pending_pages(), 0);
    // An answer for the abandoned job is still accepted and goes nowhere.
    assert!(bridge.on_line(&answer_line(&asked_id(&asked))));
    assert_eq!(bridge.pending_pages(), 0);
}

#[tokio::test]
async fn a_cancelled_wait_does_not_leave_a_registration_behind() {
    let (bridge, mut sent) = attached();
    let host = ShellBrowserHost::new(bridge.clone());
    let waiting = tokio::spawn(async move { host.page(ask()).await });
    let id = asked_id(&sent.recv().await.unwrap());
    waiting.abort();
    assert!(waiting.await.unwrap_err().is_cancelled());
    assert_eq!(bridge.pending_pages(), 0);
    assert!(bridge.on_line(&answer_line(&id)));
    assert_eq!(bridge.pending_pages(), 0);
}

#[tokio::test]
async fn a_cancelled_wait_gives_back_only_its_own_registration() {
    let (bridge, mut sent) = attached();
    let abandoned_host = ShellBrowserHost::new(bridge.clone());
    let kept_host = ShellBrowserHost::new(bridge.clone());
    let abandoned = tokio::spawn(async move { abandoned_host.page(ask()).await });
    let abandoned_id = asked_id(&sent.recv().await.unwrap());
    let kept = tokio::spawn(async move { kept_host.page(ask()).await });
    let kept_id = asked_id(&sent.recv().await.unwrap());
    assert_ne!(abandoned_id, kept_id);
    abandoned.abort();
    assert!(abandoned.await.unwrap_err().is_cancelled());
    // One job ended, so one registration went back: the other is still waiting.
    assert_eq!(bridge.pending_pages(), 1);
    assert!(bridge.on_line(&answer_line(&kept_id)));
    assert_eq!(kept.await.unwrap().unwrap().status, 200);
    assert_eq!(bridge.pending_pages(), 0);
}

#[tokio::test]
async fn a_shell_that_never_answers_stops_at_the_limit() {
    let (bridge, mut sent) = attached();
    let host = ShellBrowserHost::new(bridge.clone());
    let short = PageRequest {
        allowed: Duration::from_millis(50),
        ..ask()
    };
    let started = Instant::now();
    let why = host.page(short).await.unwrap_err();
    assert_eq!(why.0, "The page ran out of time and was stopped.");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(sent.try_recv().is_ok());
    // Stopped by the job's own limit: the job is no longer registered either.
    assert_eq!(bridge.pending_pages(), 0);
}
