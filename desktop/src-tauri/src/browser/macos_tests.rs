use super::*;

/// A job whose page's address was requested but whose first navigation has not started.
fn requested() -> Progress {
    Progress {
        requested: true,
        ..Default::default()
    }
}

/// A job loading the page's first main-frame navigation.
fn page() -> Progress {
    Progress {
        requested: true,
        started: true,
        generation: 1,
        ..Default::default()
    }
}

#[test]
fn the_network_guard_blocks_everything_but_loopback() {
    // WebKit's URL-filter parser rejects disjunction, so the three loopback host families are
    // three rules, not one alternation. A `|` here would make the whole list fail to compile,
    // and every job would fail closed.
    assert!(!BLOCK_OFF_MACHINE.contains('|'));
    // The JSON is compiled by WebKit, so its shape and order are what the rules are: first a
    // block for every request, then the loopback and local-blob exceptions that ignore it.
    // Without the `regex` crate as a dependency the filter's matching itself cannot run here;
    // the host policy it mirrors is covered in `policy.rs`.
    let rules: serde_json::Value = serde_json::from_str(BLOCK_OFF_MACHINE).unwrap();
    let rules = rules.as_array().unwrap();
    assert_eq!(rules.len(), 5);
    assert_eq!(rules[0]["trigger"]["url-filter"], ".*");
    assert_eq!(rules[0]["action"]["type"], "block");
    let filters = [
        r"^https?://127\.[0-9]+\.[0-9]+\.[0-9]+(:[0-9]+)?([/?#].*)?$",
        r"^https?://localhost(:[0-9]+)?([/?#].*)?$",
        r"^https?://\[::1\](:[0-9]+)?([/?#].*)?$",
        r"^blob:",
    ];
    for (rule, filter) in rules[1..].iter().zip(filters) {
        assert_eq!(rule["trigger"]["url-filter"].as_str(), Some(filter));
        assert_eq!(
            rule["action"]["type"].as_str(),
            Some("ignore-previous-rules")
        );
    }
    // Each rule is one trigger and one action, and the block comes before the exceptions.
    for rule in rules {
        let rule = rule.as_object().unwrap();
        assert_eq!(rule.len(), 2);
        assert!(rule.contains_key("trigger") && rule.contains_key("action"));
    }
}

#[test]
fn the_first_page_navigation_is_the_only_one_the_report_can_use() {
    let mut progress = Progress::default();
    // The window's own blank document is allowed, and is not the page.
    assert_eq!(
        decide_action(Some(START), true, false, false, &mut progress),
        ActionDecision::Allow
    );
    assert!(!progress.started);
    assert!(!progress.requested);
    // The page is requested, and the window's own blank document may still be finishing: it is
    // allowed and is not counted as the page's navigation.
    progress.requested = true;
    assert_eq!(
        decide_action(Some(START), true, false, false, &mut progress),
        ActionDecision::Allow
    );
    assert!(!progress.started);
    // The page's first main-frame navigation is allowed.
    assert_eq!(
        decide_action(
            Some("http://127.0.0.1:5173/"),
            true,
            false,
            false,
            &mut progress
        ),
        ActionDecision::Allow
    );
    assert!(progress.started);
    assert_eq!(progress.generation, 1);
    // The load completes for that generation.
    progress.status = Some(404);
    progress.loaded = Some(1);
    assert_eq!(progress.failure(1), None);
    // A second main-frame navigation before the image moves the page off that document.
    assert_eq!(
        decide_action(
            Some("http://127.0.0.1:5173/again"),
            true,
            false,
            false,
            &mut progress
        ),
        ActionDecision::Moved
    );
    assert!(progress.moved);
    assert_eq!(progress.generation, 2);
    assert_eq!(progress.failure(1), Some(MOVED.to_owned()));
    assert_eq!(progress.failure(2), Some(MOVED.to_owned()));
}

#[test]
fn a_server_redirect_of_the_first_navigation_is_the_same_document() {
    let mut progress = page();
    // The redirect's 3xx was allowed without a status, so no response was accepted yet.
    assert_eq!(
        decide_action(
            Some("http://127.0.0.1:5173/next"),
            true,
            false,
            false,
            &mut progress
        ),
        ActionDecision::Allow
    );
    assert!(progress.started && !progress.moved && !progress.left);
    assert_eq!(progress.generation, 1);
    assert_eq!(progress.status, None);
    // A navigation after a response was accepted is a new document.
    progress.status = Some(200);
    assert_eq!(
        decide_action(
            Some("http://127.0.0.1:5173/again"),
            true,
            false,
            false,
            &mut progress
        ),
        ActionDecision::Moved
    );
    assert!(progress.moved);
    // A redirect off this machine is still a refusal.
    let mut progress = page();
    assert_eq!(
        decide_action(
            Some("https://example.com/landing"),
            true,
            false,
            false,
            &mut progress
        ),
        ActionDecision::Left
    );
    assert!(progress.left && !progress.moved);
}

#[test]
fn an_attachment_is_a_download_and_never_a_page_status() {
    let mut progress = page();
    assert_eq!(
        decide_response(
            true,
            true,
            Some("http://127.0.0.1:5173/report"),
            Some(200),
            None,
            true,
            &mut progress,
        ),
        ResponseDecision::Failed(DOWNLOAD.to_owned())
    );
    assert_eq!(progress.status, None);
    assert_eq!(
        decide_response(
            false,
            true,
            Some("http://127.0.0.1:5173/report"),
            Some(200),
            None,
            true,
            &mut progress,
        ),
        ResponseDecision::Cancel
    );
    // Without the header the same response is the page's answer.
    assert_eq!(
        decide_response(
            true,
            true,
            Some("http://127.0.0.1:5173/report"),
            Some(200),
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Allow
    );
    assert_eq!(progress.status, Some(200));
}

#[test]
fn a_navigation_off_this_machine_is_refused_for_the_page_and_every_frame() {
    let mut progress = requested();
    // The page itself.
    assert_eq!(
        decide_action(
            Some("https://example.com/"),
            true,
            false,
            false,
            &mut progress
        ),
        ActionDecision::Left
    );
    assert!(progress.left);
    // A child frame asks the same question.
    let mut progress = page();
    assert_eq!(
        decide_action(
            Some("http://127.0.0.1.example.com/frame"),
            false,
            false,
            false,
            &mut progress
        ),
        ActionDecision::Left
    );
    assert!(progress.left);
    // A frame that stays on this machine may load, and does not count as the page's own
    // navigation.
    let mut progress = page();
    assert_eq!(
        decide_action(
            Some("http://127.0.0.1:5173/frame"),
            false,
            false,
            false,
            &mut progress
        ),
        ActionDecision::Allow
    );
    assert_eq!(progress.generation, 1);
    // Once the page has started, a move to the window's blank document is no longer the
    // window's own: it leaves the machine and has no image.
    let mut progress = page();
    assert_eq!(
        decide_action(Some(START), true, false, false, &mut progress),
        ActionDecision::Left
    );
    assert!(progress.left);
}

#[test]
fn downloads_and_new_windows_are_cancelled_without_blaming_the_page() {
    let mut progress = requested();
    assert_eq!(
        decide_action(
            Some("http://127.0.0.1:5173/report.csv"),
            false,
            false,
            true,
            &mut progress
        ),
        ActionDecision::Cancel
    );
    assert!(!progress.left && !progress.moved);
    let mut progress = requested();
    assert_eq!(
        decide_action(
            Some("http://127.0.0.1:5173/"),
            false,
            true,
            false,
            &mut progress
        ),
        ActionDecision::Cancel
    );
    assert!(!progress.left && !progress.moved);
    // A new window that names someone else's host is still a navigation that leaves.
    let mut progress = requested();
    assert_eq!(
        decide_action(
            Some("https://example.com/"),
            false,
            true,
            false,
            &mut progress
        ),
        ActionDecision::Left
    );
}

#[test]
fn a_refused_page_still_carries_its_status() {
    let mut progress = page();
    // 404 is the page's answer: it is allowed, recorded, and the image is still wanted.
    assert_eq!(
        decide_response(
            true,
            true,
            Some("http://127.0.0.1:5173/missing"),
            Some(404),
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Allow
    );
    assert_eq!(progress.status, Some(404));
    // 500 is the same kind of answer.
    assert_eq!(
        decide_response(
            true,
            true,
            Some("http://127.0.0.1:5173/error"),
            Some(500),
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Allow
    );
    assert_eq!(progress.status, Some(500));
}

#[test]
fn a_status_that_is_not_http_is_a_failure_and_never_a_status() {
    let mut progress = page();
    assert_eq!(
        decide_response(
            true,
            true,
            Some("http://127.0.0.1:5173/"),
            None,
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Failed(NO_STATUS.to_owned())
    );
    assert_eq!(progress.status, None);
    assert_eq!(
        decide_response(
            true,
            true,
            Some("http://127.0.0.1:5173/"),
            Some(0),
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Failed(NO_STATUS.to_owned())
    );
    assert_eq!(
        decide_response(
            true,
            true,
            Some("http://127.0.0.1:5173/"),
            Some(600),
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Failed(NO_STATUS.to_owned())
    );
}

#[test]
fn a_redirect_off_this_machine_is_refused_in_the_response_decision() {
    let mut progress = page();
    // A loopback redirect is allowed, and its 3xx is not the page's answer.
    assert_eq!(
        decide_response(
            true,
            true,
            Some("http://127.0.0.1:5173/start"),
            Some(302),
            Some("/next"),
            false,
            &mut progress,
        ),
        ResponseDecision::Allow
    );
    assert_eq!(progress.status, None);
    // The same 302 to another machine is the refusal, not a status.
    let mut progress = page();
    assert_eq!(
        decide_response(
            true,
            true,
            Some("http://127.0.0.1:5173/start"),
            Some(302),
            Some("https://example.com/landing"),
            false,
            &mut progress,
        ),
        ResponseDecision::Left
    );
    assert!(progress.left);
    assert_eq!(progress.failure(1), Some(LEFT.to_owned()));
    // The redirect rule is decided before a response that cannot be shown: an off-machine
    // redirect is the refusal, not a download.
    let mut progress = page();
    assert_eq!(
        decide_response(
            true,
            false,
            Some("http://127.0.0.1:5173/start"),
            Some(302),
            Some("https://example.com/landing"),
            false,
            &mut progress,
        ),
        ResponseDecision::Left
    );
    assert!(progress.left);
    // The same response redirecting on this machine is left to the next response, which is
    // where the page's status and image come from.
    let mut progress = page();
    assert_eq!(
        decide_response(
            true,
            false,
            Some("http://127.0.0.1:5173/start"),
            Some(302),
            Some("/next"),
            false,
            &mut progress,
        ),
        ResponseDecision::Allow
    );
    assert_eq!(progress.status, None);
    // A response whose own address is off this machine is refused even before its redirect.
    let mut progress = page();
    assert_eq!(
        decide_response(
            true,
            true,
            Some("https://example.com/"),
            Some(200),
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Left
    );
    assert!(progress.left);
}

#[test]
fn a_frame_response_is_not_the_page_status_and_a_download_is_not_a_page() {
    let mut progress = Progress {
        status: Some(200),
        ..page()
    };
    // A child frame's 404 says nothing about the page's own document.
    assert_eq!(
        decide_response(
            false,
            true,
            Some("http://127.0.0.1:5173/frame"),
            Some(404),
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Allow
    );
    assert_eq!(progress.status, Some(200));
    // A main-frame download is cancelled and named, never captured as a page.
    assert_eq!(
        decide_response(
            true,
            false,
            Some("http://127.0.0.1:5173/file.zip"),
            Some(200),
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Failed(DOWNLOAD.to_owned())
    );
    // A child frame that cannot be shown is simply cancelled.
    assert_eq!(
        decide_response(
            false,
            false,
            Some("http://127.0.0.1:5173/file.zip"),
            Some(200),
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Cancel
    );
}

#[test]
fn a_page_that_moved_on_has_no_status_or_image_to_report() {
    let mut progress = Progress {
        generation: 2,
        moved: true,
        status: Some(200),
        ..page()
    };
    assert_eq!(
        decide_response(
            true,
            true,
            Some("http://127.0.0.1:5173/again"),
            Some(200),
            None,
            false,
            &mut progress,
        ),
        ResponseDecision::Cancel
    );
    assert_eq!(progress.failure(1), Some(MOVED.to_owned()));
    assert_eq!(progress.failure(2), Some(MOVED.to_owned()));
}

#[test]
fn the_snapshot_is_requested_in_points_at_the_window_scale() {
    // `snapshotWidth` is points; the PNG is pixels. The Retina 2x window is the case that
    // exposed the difference: half the points give the viewport's own pixels.
    assert_eq!(snapshot_width(1280, 1.0), 1280.0);
    assert_eq!(snapshot_width(1280, 2.0), 640.0);
    assert_eq!(snapshot_width(1280, 3.0), 1280.0 / 3.0);
    assert_eq!(snapshot_width(1280, 1.5), 1280.0 / 1.5);
    // No usable scale falls back to 1; the exact-viewport check still refuses a wrong image.
    for bad in [
        0.0,
        -0.0,
        -1.0,
        -2.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        assert_eq!(snapshot_width(1280, bad), 1280.0, "{bad}");
    }
}

#[test]
fn a_navigation_failure_says_what_happened_without_the_native_error() {
    assert_eq!(
        failure(-1004),
        "The page could not be loaded: nothing answered at that address."
    );
    assert_eq!(
        failure(-1001),
        "The page could not be loaded: it took too long."
    );
    assert_ne!(failure(-1003), failure(-1005));
    assert_eq!(
        failure(-999),
        "The page could not be loaded: the browser stopped the navigation."
    );
    // No native domain, code number or error object ever reaches a person.
    for code in [-1001, -1003, -1004, -1005, -1009, -999, 1, 0] {
        let why = failure(code);
        assert!(why.starts_with("The page could not be loaded: "), "{why}");
        assert!(why.ends_with('.'), "{why}");
        assert!(!why.contains('-'), "{why}");
    }
}
