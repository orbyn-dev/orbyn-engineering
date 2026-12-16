use super::*;

#[test]
fn a_guide_head_is_a_commit_id_or_absent() {
    assert_eq!(guide_head(&json!({})).unwrap(), None);
    assert_eq!(
        guide_head(&json!({ "head_sha": " ABCDEF1 " }))
            .unwrap()
            .as_deref(),
        Some("abcdef1")
    );
    for bad in [
        json!("abc"),
        json!("not-a-sha!"),
        json!("a".repeat(65)),
        json!(7),
    ] {
        assert_eq!(
            invalid(guide_head(&json!({ "head_sha": bad }))),
            "head_sha is a commit id of 7 to 64 hexadecimal characters.",
            "{bad}"
        );
    }
}

#[test]
fn guide_stops_keep_only_the_known_shape_within_bounds() {
    let (stored, count) = guide_stops(&json!({ "stops": [{
        "title": "  Entry point ",
        "summary": "Start here.",
        "files": [{ "path": "src/main.rs", "note": "wires it", "extra": 1 }],
        "questions": ["Why now?"],
        "secret": "dropped",
    }, { "title": "Tests" }]}))
    .unwrap();
    assert_eq!(count, 2);
    let stops: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(stops[0]["title"], "Entry point");
    assert_eq!(
        stops[0]["files"][0],
        json!({ "path": "src/main.rs", "note": "wires it" })
    );
    assert!(stops[0].get("secret").is_none());
    assert_eq!(
        stops[1],
        json!({ "title": "Tests", "summary": "", "files": [], "questions": [] })
    );

    let stop = |extra: Value| {
        let mut stop = json!({ "title": "t" });
        stop.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        guide_stops(&json!({ "stops": [stop] }))
    };
    assert_eq!(
        invalid(guide_stops(&json!({}))),
        "stops must list at least one stop.",
        "stops are required"
    );
    assert_eq!(
        invalid(guide_stops(&json!({ "stops": [] }))),
        "stops must list at least one stop."
    );
    assert_eq!(
        invalid(guide_stops(&json!({ "stops": ["text"] }))),
        "Each stop must be an object."
    );
    assert_eq!(
        invalid(guide_stops(&json!({ "stops": [{ "title": " " }] }))),
        "A stop's title is required."
    );
    let many: Vec<Value> = (0..=MAX_GUIDE_STOPS)
        .map(|_| json!({ "title": "t" }))
        .collect();
    assert_eq!(
        invalid(guide_stops(&json!({ "stops": many }))),
        "A guide holds at most 30 stops."
    );
    assert_eq!(
        invalid(stop(
            json!({ "title": "x".repeat(MAX_STOP_TITLE_CHARS + 1) })
        )),
        "A stop's title is at most 200 characters and cannot contain NUL."
    );
    assert_eq!(
        invalid(stop(
            json!({ "summary": "x".repeat(MAX_STOP_SUMMARY_CHARS + 1) })
        )),
        "A stop's summary is at most 4000 characters and cannot contain NUL."
    );
    assert_eq!(
        invalid(stop(json!({ "summary": "a\0b" }))),
        "A stop's summary is at most 4000 characters and cannot contain NUL."
    );
    assert_eq!(
        invalid(stop(json!({ "files": [{ "note": "no path" }] }))),
        "A file's path must be text."
    );
    assert_eq!(
        invalid(stop(
            json!({ "files": [{ "path": "p".repeat(MAX_GUIDE_PATH_BYTES + 1) }] })
        )),
        "A file's path is at most 1024 characters and cannot contain NUL."
    );
    assert_eq!(
        invalid(stop(
            json!({ "files": [{ "path": "é".repeat(MAX_GUIDE_PATH_BYTES / 2 + 1) }] })
        )),
        "A file's path is at most 1024 bytes."
    );
    let files: Vec<Value> = (0..=MAX_STOP_FILES)
        .map(|_| json!({ "path": "p" }))
        .collect();
    assert_eq!(
        invalid(stop(json!({ "files": files }))),
        "files holds at most 50."
    );
    let asks: Vec<Value> = (0..=MAX_STOP_QUESTIONS).map(|_| json!("q")).collect();
    assert_eq!(
        invalid(stop(json!({ "questions": asks }))),
        "questions holds at most 10."
    );
    assert_eq!(
        invalid(stop(json!({ "questions": [""] }))),
        "A question is required."
    );

    let big: Vec<Value> = (0..MAX_GUIDE_STOPS)
        .map(|_| {
            json!({ "title": "t", "summary": "s".repeat(MAX_STOP_SUMMARY_CHARS),
            "files": [{ "path": "p", "note": "n".repeat(MAX_FILE_NOTE_CHARS) }] })
        })
        .collect();
    assert_eq!(
        invalid(guide_stops(&json!({ "stops": big }))),
        "A guide is at most 131072 bytes.",
        "the whole guide is capped"
    );
}

#[test]
fn project_list_is_a_read_with_no_cross_project_selector() {
    let list = TOOLS
        .iter()
        .find(|t| t.name == "orbyn_project_list")
        .unwrap();
    assert!(!has_effect(list.name));
    assert!(list.args.is_empty());
    assert!(list.required.is_empty());
}

#[test]
fn project_text_arguments_are_bounded_and_reject_nul() {
    assert_eq!(
        invalid(bounded_project_text(
            &json!({}),
            "path",
            MAX_PROJECT_PATH_BYTES
        )),
        "path is required."
    );
    assert_eq!(
        invalid(bounded_project_text(
            &json!({"path": "x".repeat(4097)}),
            "path",
            MAX_PROJECT_PATH_BYTES
        )),
        "path is at most 4096 bytes and cannot contain NUL."
    );
    assert_eq!(
        invalid(bounded_project_text(
            &json!({"path": "x\0y"}),
            "path",
            MAX_PROJECT_PATH_BYTES
        )),
        "path is at most 4096 bytes and cannot contain NUL."
    );
    assert_eq!(
        invalid(bounded_project_text(
            &json!({"project_id": "x".repeat(129)}),
            "project_id",
            MAX_PROJECT_ID_BYTES
        )),
        "project_id is at most 128 bytes and cannot contain NUL."
    );
}

#[test]
fn thread_transfer_cannot_cross_the_project_boundary() {
    assert!(!is_tool("orbyn_thread_transfer"));
}

#[test]
fn secret_requests_require_an_owner_decision_before_exposure() {
    assert!(!is_tool("request_secret"));
    assert!(!is_tool("orbyn_request_secret"));
}

#[test]
fn thread_wait_seconds_is_clamped_and_rejects_invalid_values() {
    assert_eq!(wait_seconds(&json!({})).unwrap(), 30);
    assert_eq!(wait_seconds(&json!({"seconds": 0})).unwrap(), 0);
    assert_eq!(wait_seconds(&json!({"seconds": u64::MAX})).unwrap(), 40);
    for seconds in [json!(-1), json!(0.5), json!("1"), Value::Null] {
        assert_eq!(
            invalid(wait_seconds(&json!({"seconds": seconds}))),
            "seconds must be a non-negative integer.",
            "{seconds}"
        );
    }
}

#[test]
fn every_word_must_match_in_any_order() {
    assert!(matches_words("Fix the Login page", "login fix"));
    assert!(!matches_words("Fix the login page", "login logout"));
    assert!(!matches_words("anything", "   "));
}

#[test]
fn tool_names_are_unique_and_required_arguments_exist() {
    for tool in TOOLS {
        assert_eq!(TOOLS.iter().filter(|t| t.name == tool.name).count(), 1);
        for required in tool.required {
            assert!(
                tool.args.iter().any(|(name, _)| name == required),
                "{}",
                tool.name
            );
        }
    }
}

#[test]
fn a_render_height_is_held_to_a_size_a_card_can_show() {
    let args = |value: Value| json!({ "height": value });
    assert_eq!(render_height(&json!({})), DEFAULT_RENDER_HEIGHT);
    assert_eq!(render_height(&json!({})), 480);
    assert_eq!(render_height(&args(json!(320))), 320);
    assert_eq!(render_height(&args(json!(600.4))), 600);
    assert_eq!(render_height(&args(json!(0))), MIN_RENDER_HEIGHT);
    assert_eq!(render_height(&args(json!(20))), 120);
    assert_eq!(render_height(&args(json!(99_999))), MAX_RENDER_HEIGHT);
    assert_eq!(render_height(&args(json!(2000))), 2000);
    // A value that is not a number is no value at all.
    assert_eq!(render_height(&args(json!("tall"))), DEFAULT_RENDER_HEIGHT);
    assert_eq!(render_height(&args(Value::Null)), DEFAULT_RENDER_HEIGHT);
}

#[test]
fn a_render_title_is_trimmed_cut_and_never_empty() {
    assert_eq!(render_title(&json!({})), "HTML");
    assert_eq!(render_title(&json!({ "title": "   " })), "HTML");
    assert_eq!(render_title(&json!({ "title": 7 })), "HTML");
    assert_eq!(
        render_title(&json!({ "title": "  Tide chart  " })),
        "Tide chart"
    );
    assert_eq!(
        render_title(&json!({ "title": "é".repeat(300) })).len(),
        400
    );
    assert_eq!(
        render_title(&json!({ "title": "x".repeat(300) })).len(),
        200
    );
}

#[test]
fn a_page_action_needs_a_known_action_and_what_that_action_uses() {
    let click = page_act(&json!({ "action": "click", "selector": "#b" })).unwrap();
    assert_eq!(
        click,
        PreviewAct {
            action: PreviewAction::Click,
            selector: Some("#b".to_owned()),
            text: None,
            dy: DEFAULT_SCROLL,
        }
    );
    let scroll = page_act(&json!({ "action": "scroll" })).unwrap();
    assert_eq!(
        (scroll.action, scroll.selector, scroll.dy),
        (PreviewAction::Scroll, None, DEFAULT_SCROLL)
    );
    let back = page_act(&json!({ "action": "scroll", "selector": "#b", "dy": -250 })).unwrap();
    assert_eq!((back.selector.as_deref(), back.dy), (Some("#b"), -250.0));
    let huge = page_act(&json!({ "action": "scroll", "dy": 1e12 })).unwrap();
    assert_eq!(huge.dy, MAX_SCROLL);
    let typed = page_act(&json!({ "action": "type", "selector": "#name", "text": "Ada" })).unwrap();
    assert_eq!(typed.text.as_deref(), Some("Ada"));

    let refused = |args: Value| match page_act(&args) {
        Err(CoreError::Invalid(message)) => message,
        other => panic!("{args} was not refused: {other:?}"),
    };
    assert!(refused(json!({})).contains("action is required"));
    assert!(refused(json!({ "action": "drag" })).contains("is not an action"));
    assert!(refused(json!({ "action": "click" })).contains("selector"));
    assert!(refused(json!({ "action": "click", "selector": "  " })).contains("selector"));
    assert!(refused(json!({ "action": "type", "text": "Ada" })).contains("selector"));
    assert!(refused(json!({ "action": "type", "selector": "#name" })).contains("what text"));
    let long =
        json!({ "action": "type", "selector": "#name", "text": "x".repeat(MAX_TYPE_CHARS + 1) });
    assert!(refused(long).contains("at most"));
}

#[test]
fn a_wait_names_exactly_one_target_of_a_bounded_size() {
    assert_eq!(
        wait_target(&json!({ "selector": "#b" })).unwrap(),
        (Some("#b".to_owned()), None)
    );
    assert_eq!(
        wait_target(&json!({ "text": "done" })).unwrap(),
        (None, Some("done".to_owned()))
    );
    assert_eq!(
        invalid(wait_target(&json!({ "selector": " #b ", "text": "done" }))),
        "Name a selector or text to wait for, not both."
    );
    assert_eq!(
        invalid(wait_target(&json!({ "both": true }))),
        "Name a selector or text to wait for."
    );
    assert_eq!(
        invalid(wait_target(&json!({ "selector": "   " }))),
        "Name a selector or text to wait for."
    );
    assert_eq!(
        invalid(wait_target(
            &json!({ "selector": "s".repeat(MAX_SELECTOR_CHARS + 1) })
        )),
        "A selector is at most 300 characters."
    );
    assert!(wait_target(&json!({ "selector": "s".repeat(MAX_SELECTOR_CHARS) })).is_ok());
    let long = "t".repeat(MAX_WAIT_TEXT_CHARS + 1);
    assert_eq!(
        invalid(wait_target(&json!({ "text": long }))),
        "Text to wait for is at most 200 characters."
    );
    let at_cap = "t".repeat(MAX_WAIT_TEXT_CHARS);
    assert!(wait_target(&json!({ "text": at_cap })).is_ok());
}
