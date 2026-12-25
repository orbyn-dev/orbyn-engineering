use super::PiMapper;
use crate::agents::driver::EngineEvent;
use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};

/// Every event a recorded Pi transcript sent, in order (T3 Code's MIT recordings,
/// `engine-host/test/fixtures/NOTICE`). A line that does not parse fails the test.
pub(super) fn events_of(name: &str) -> Vec<Value> {
    let path = format!(
        "{}/../../engine-host/test/fixtures/pi/{name}.ndjson",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("a fixture line"))
        .filter(|line| line["type"] == "emit_inbound")
        .map(|line| line["frame"].clone())
        .filter(|frame| frame["type"] != "response")
        .collect()
}

fn replay(name: &str) -> Vec<EngineEvent> {
    let mut mapper = PiMapper::default();
    let mut events: Vec<EngineEvent> = events_of(name)
        .iter()
        .flat_map(|update| mapper.map(update))
        .collect();
    events.extend(mapper.finish());
    events
}

fn count(events: &[EngineEvent], wanted: impl Fn(&AgUiEvent) -> bool) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, EngineEvent::Agui(inner) if wanted(inner)))
        .count()
}

#[test]
fn a_recorded_simple_run_shows_its_thinking_and_its_answer_and_closes_both() {
    let events = replay("simple");
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "fixture simple ok");
    assert_eq!(
        count(&events, |e| matches!(e, AgUiEvent::TextMessageStart { .. })),
        count(&events, |e| matches!(e, AgUiEvent::TextMessageEnd { .. })),
    );
    assert_eq!(
        count(&events, |e| matches!(
            e,
            AgUiEvent::ReasoningMessageStart { .. }
        )),
        count(&events, |e| matches!(
            e,
            AgUiEvent::ReasoningMessageEnd { .. }
        )),
    );
    assert!(
        count(&events, |e| matches!(
            e,
            AgUiEvent::ReasoningMessageContent { .. }
        )) >= 1
    );
}

#[test]
fn a_recorded_run_cut_off_mid_tool_marks_the_tool_failed_and_closes_everything() {
    let events = replay("turn_interrupt_mid_tool");
    assert_eq!(
        count(&events, |e| matches!(e, AgUiEvent::ToolCallStart { .. })),
        count(&events, |e| matches!(e, AgUiEvent::ToolCallEnd { .. })),
    );
    assert!(count(&events, |e| matches!(e, AgUiEvent::ToolCallStart { .. })) >= 1);
    assert!(
        count(
            &events,
            |e| matches!(e, AgUiEvent::Custom { name, .. } if name == "tool.outcome")
        ) >= 1,
        "an error result is a failed tool"
    );
}

#[test]
fn a_tool_that_never_ends_is_closed_once_when_the_run_does() {
    let mut mapper = PiMapper::default();
    let started = json!({
        "type": "tool_execution_start",
        "toolCallId": "c1",
        "toolName": "bash",
        "args": { "command": "ls" }
    });
    assert_eq!(mapper.map(&started).len(), 2);
    assert_eq!(
        mapper.map(&started).len(),
        0,
        "a repeated start opens nothing"
    );
    let closing = mapper.finish();
    assert_eq!(
        count(&closing, |e| matches!(e, AgUiEvent::ToolCallEnd { .. })),
        1
    );
    assert!(mapper.finish().is_empty());
}

#[test]
fn the_run_total_from_the_host_is_the_one_usage_event() {
    let mut mapper = PiMapper::default();
    mapper.note_result_usage(Some(&json!({ "inputTokens": 10, "outputTokens": 4 })));
    let events = mapper.finish();
    assert!(matches!(
        events.as_slice(),
        [EngineEvent::Usage(usage)]
            if usage.total_tokens == Some(14)
                && usage.raw["inputTokens"] == 10
                && usage.raw["outputTokens"] == 4
                && usage.raw["tokens"] == 14
    ));
}

#[test]
fn result_usage_preserves_cache_read_cache_write_and_cost() {
    let mut mapper = PiMapper::default();
    mapper.note_result_usage(Some(&json!({
        "inputTokens": 100,
        "outputTokens": 40,
        "cacheRead": 500,
        "cacheWrite": 50,
        "reasoningTokens": 12,
        "cost": { "total": 0.0042, "currency": "USD" }
    })));
    let events = mapper.finish();
    assert!(matches!(
        events.as_slice(),
        [EngineEvent::Usage(usage)]
            if usage.total_tokens == Some(690)
                && usage.raw["inputTokens"] == 100
                && usage.raw["outputTokens"] == 40
                && usage.raw["cacheRead"] == 500
                && usage.raw["cacheWrite"] == 50
                && usage.raw["reasoningTokens"] == 12
                && usage.raw["cost"]["total"] == 0.0042
    ));
}

#[test]
fn a_recorded_extension_notify_becomes_a_pi_notify_event() {
    let events = replay("simple");
    let notices: Vec<&Value> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "pi.notify" => {
                Some(value)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        notices,
        vec![&json!({
            "message": "t3-code MCP unavailable: T3_MCP_URL or T3_MCP_BEARER_TOKEN is missing.",
            "level": "warning",
        })]
    );
}

#[test]
fn extension_notify_sanitizes_bounds_and_ignores_empty_or_other_methods() {
    let mut mapper = PiMapper::default();
    assert!(
        mapper
            .map(&json!({
                "type": "extension_ui_request",
                "id": "ui-1",
                "method": "confirm",
                "message": "ignored"
            }))
            .is_empty()
    );
    for empty in [
        json!({ "type": "extension_ui_request", "method": "notify" }),
        json!({ "type": "extension_ui_request", "method": "notify", "message": "   \t\n  " }),
        json!({ "type": "extension_ui_request", "method": "notify", "message": "\x1b[31m\x1b[0m\u{0007}\u{202E}" }),
    ] {
        assert!(mapper.map(&empty).is_empty(), "expected empty: {empty}");
    }

    let long_msg = "a".repeat(super::MAX_NOTIFY_MESSAGE_CHARS + 25);
    let long_title = "t".repeat(super::MAX_NOTIFY_TITLE_CHARS + 10);
    let mapped = mapper.map(&json!({
        "type": "extension_ui_request",
        "method": "notify",
        "title": format!("  \x1b[1m{long_title}\x1b[0m  "),
        "message": format!("\x1b]0;spoof\x07\x1b[31mhello\x1b[0m\rworld\n\n{long_msg}"),
        "level": "WARN",
    }));
    assert_eq!(mapped.len(), 1);
    let EngineEvent::Agui(AgUiEvent::Custom { name, value }) = &mapped[0] else {
        panic!("expected custom event");
    };
    assert_eq!(name, "pi.notify");
    assert_eq!(value["level"], "warning");
    let message = value["message"].as_str().unwrap();
    assert!(message.starts_with("world "));
    assert!(!message.contains('\x1b') && !message.contains('\r') && !message.contains('\n'));
    assert_eq!(message.chars().count(), super::MAX_NOTIFY_MESSAGE_CHARS);
    assert!(message.ends_with('…'));
    let title = value["title"].as_str().unwrap();
    assert_eq!(title.chars().count(), super::MAX_NOTIFY_TITLE_CHARS);
    assert!(title.ends_with('…'));

    // Unrecognized level is omitted rather than forwarded untrusted, while plain message stays.
    let plain = mapper.map(&json!({
        "type": "extension_ui_request",
        "method": "notify",
        "message": "  saved  ",
        "notifyType": "custom-untrusted",
    }));
    assert!(matches!(
        plain.as_slice(),
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "pi.notify" && value == &json!({ "message": "saved" })
    ));
}

#[test]
fn extension_notify_mid_text_does_not_close_the_open_assistant_message() {
    let mut mapper = PiMapper::default();
    mapper.map(&json!({
        "type": "message_update",
        "assistantMessageEvent": { "type": "text_delta", "delta": "part 1 " }
    }));
    let during = mapper.map(&json!({
        "type": "extension_ui_request",
        "method": "notify",
        "message": "background info",
        "notifyType": "info"
    }));
    assert_eq!(during.len(), 1);
    assert!(matches!(
        &during[0],
        EngineEvent::Agui(AgUiEvent::Custom { name, .. }) if name == "pi.notify"
    ));
    let next = mapper.map(&json!({
        "type": "message_update",
        "assistantMessageEvent": { "type": "text_delta", "delta": "part 2" }
    }));
    assert_eq!(
        count(&next, |e| matches!(e, AgUiEvent::TextMessageStart { .. })),
        0
    );
    let ended = mapper.finish();
    assert_eq!(
        count(&ended, |e| matches!(e, AgUiEvent::TextMessageEnd { .. })),
        1
    );
}
