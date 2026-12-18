//! OpenCode compaction-event mapping tests, kept apart from the timeline mapper tests so both
//! files stay small. The fixtures follow the captured `@opencode/client@2.3.2` event shape.

use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};

use super::OpenCodeMapper;
use crate::agents::driver::EngineEvent;

fn event(kind: &str, data: Value) -> Value {
    json!({ "type": kind, "data": data })
}

fn custom_values<'a>(events: &'a [EngineEvent], name: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::Custom { name: kind, value }) if kind == name => {
                Some(value)
            }
            _ => None,
        })
        .collect()
}

fn assert_no_history_counts(body: &Value) {
    for key in [
        "beforeTokens",
        "afterTokens",
        "coveredItems",
        "coveredTokens",
        "coveredItemsSource",
        "native",
    ] {
        assert!(
            body.get(key).is_none(),
            "{key} must not be mapped for OpenCode: {body}"
        );
    }
}

/// Captured real `@opencode/client@2.3.2` shape: the compaction call's own model/text/cost/tokens.
/// Only accepted summarization usage is kept; covered counts and the untyped `native` bag are not.
#[test]
fn a_manual_compaction_maps_to_a_compacting_and_committed_row_with_summarization_usage_only() {
    let mut mapper = OpenCodeMapper::default();
    let started = mapper.map(&event(
        "session.compaction.started",
        json!({ "sessionID": "ses_1", "reason": "manual", "inputID": "msg_in" }),
    ));
    let compacting = custom_values(&started, "context.compacting");
    assert_eq!(compacting.len(), 1);
    assert_eq!(compacting[0], &json!({ "trigger": "manual" }));

    let streamed = mapper.map(&event(
        "session.compaction.delta",
        json!({ "sessionID": "ses_1", "text": "partial " }),
    ));
    assert!(
        streamed.is_empty(),
        "compaction delta is a summary preview, never assistant text: {streamed:?}"
    );

    let ended = mapper.map(&event(
        "session.compaction.ended",
        json!({
            "sessionID": "ses_1",
            "reason": "manual",
            "model": { "id": "deepseek-v4.1-flash-free", "providerID": "opencode", "variant": "high" },
            "native": { "coveredItems": 99, "coveredTokens": 1234, "beforeTokens": 5, "afterTokens": 2 },
            "text": "  Compacted summary.  ",
            "cost": 0.0123,
            "tokens": { "input": 1200, "output": 300, "reasoning": 40, "cache": { "read": 800, "write": 100 } }
        }),
    ));
    let compacted = custom_values(&ended, "context.compacted");
    assert_eq!(compacted.len(), 1, "{ended:?}");
    let body = compacted[0];
    assert_eq!(body["trigger"], "manual");
    assert_eq!(
        body["summary"], "Compacted summary.",
        "ended text wins over the delta"
    );
    assert_eq!(
        body["summarizationModel"],
        "opencode/deepseek-v4.1-flash-free"
    );
    assert_eq!(
        body["summarizationTokens"],
        json!({ "input": 1200, "output": 300, "reasoning": 40, "cacheRead": 800, "cacheWrite": 100 })
    );
    assert_eq!(body["summarizationCostUsd"], 0.0123);
    assert_no_history_counts(body);
    assert!(
        !ended.iter().any(|event| matches!(
            event,
            EngineEvent::Agui(
                AgUiEvent::TextMessageStart { .. } | AgUiEvent::TextMessageContent { .. }
            )
        )),
        "a compaction summary is not an assistant message: {ended:?}"
    );
}

#[test]
fn a_missing_reason_defaults_to_auto_and_empty_ended_text_uses_the_streamed_preview() {
    let mut mapper = OpenCodeMapper::default();
    let started = mapper.map(&event(
        "session.compaction.started",
        json!({ "sessionID": "ses_1" }),
    ));
    assert_eq!(
        custom_values(&started, "context.compacting")[0],
        &json!({ "trigger": "auto" })
    );
    mapper.map(&event(
        "session.compaction.delta",
        json!({ "sessionID": "ses_1", "text": "Part one " }),
    ));
    mapper.map(&event(
        "session.compaction.delta",
        json!({ "sessionID": "ses_1", "text": "part two" }),
    ));
    let ended = mapper.map(&event(
        "session.compaction.ended",
        json!({ "sessionID": "ses_1", "reason": "auto", "text": "   " }),
    ));
    let compacted = custom_values(&ended, "context.compacted");
    assert_eq!(compacted.len(), 1);
    let body = compacted[0];
    assert_eq!(body["trigger"], "auto");
    assert_eq!(body["summary"], "Part one part two");
    for key in [
        "summarizationModel",
        "summarizationTokens",
        "summarizationCostUsd",
    ] {
        assert!(body.get(key).is_none(), "{key} is not invented: {body}");
    }
    assert_no_history_counts(body);
}

#[test]
fn ended_or_failed_without_a_start_still_produce_standalone_honest_rows() {
    let mut mapper = OpenCodeMapper::default();
    let ended = mapper.map(&event(
        "session.compaction.ended",
        json!({ "sessionID": "ses_1", "reason": "auto", "text": "Standalone summary" }),
    ));
    assert_eq!(custom_values(&ended, "context.compacting").len(), 0);
    let compacted = custom_values(&ended, "context.compacted");
    assert_eq!(compacted.len(), 1);
    assert_eq!(compacted[0]["trigger"], "auto");
    assert_eq!(compacted[0]["summary"], "Standalone summary");
    assert_no_history_counts(compacted[0]);

    let failed = mapper.map(&event(
        "session.compaction.failed",
        json!({
            "sessionID": "ses_1",
            "reason": "manual",
            "error": { "type": "provider", "message": "provider refused", "status": 429, "response": { "body": "busy" } },
            "inputID": "msg_2",
            "cost": 0.5,
            "tokens": { "input": 10, "output": 2, "reasoning": 0, "cache": { "read": 0, "write": 0 } }
        }),
    ));
    let failures = custom_values(&failed, "context.compaction_failed");
    assert_eq!(failures.len(), 1);
    let body = failures[0];
    assert_eq!(body["trigger"], "manual");
    assert_eq!(body["cancelled"], false);
    assert_eq!(body["message"], "provider refused");
    assert_eq!(
        body["summarizationTokens"],
        json!({ "input": 10, "output": 2, "reasoning": 0, "cacheRead": 0, "cacheWrite": 0 })
    );
    assert_eq!(body["summarizationCostUsd"], 0.5);
    assert!(
        body.get("summarizationModel").is_none(),
        "failed has no model field"
    );
    assert_no_history_counts(body);
}

#[test]
fn a_failed_compaction_is_a_failure_not_a_completion_and_clears_the_streamed_preview() {
    let mut mapper = OpenCodeMapper::default();
    mapper.map(&event(
        "session.compaction.started",
        json!({ "sessionID": "ses_1", "reason": "auto" }),
    ));
    mapper.map(&event(
        "session.compaction.delta",
        json!({ "sessionID": "ses_1", "text": "half a summary" }),
    ));
    let failed = mapper.map(&event(
        "session.compaction.failed",
        json!({
            "sessionID": "ses_1",
            "reason": "auto",
            "error": { "type": "context", "message": "context overflow", "status": 413 },
            "inputID": "msg_3"
        }),
    ));
    assert_eq!(custom_values(&failed, "context.compacted").len(), 0);
    let failures = custom_values(&failed, "context.compaction_failed");
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0]["message"], "context overflow");
    assert_eq!(failures[0]["trigger"], "auto");

    // The next compaction never inherits the failed attempt's streamed text.
    let ended = mapper.map(&event(
        "session.compaction.ended",
        json!({ "sessionID": "ses_1", "reason": "manual", "text": "fresh summary" }),
    ));
    let compacted = custom_values(&ended, "context.compacted");
    assert_eq!(compacted.len(), 1);
    assert_eq!(compacted[0]["trigger"], "manual");
    assert_eq!(compacted[0]["summary"], "fresh summary");
}

#[test]
fn a_start_only_compaction_stays_running_and_finish_invents_no_checkpoint() {
    let mut mapper = OpenCodeMapper::default();
    let started = mapper.map(&event(
        "session.compaction.started",
        json!({ "sessionID": "ses_1", "reason": "manual" }),
    ));
    assert_eq!(custom_values(&started, "context.compacting").len(), 1);
    let finished = mapper.finish();
    assert_eq!(custom_values(&finished, "context.compacting").len(), 0);
    assert_eq!(custom_values(&finished, "context.compacted").len(), 0);
    assert_eq!(
        custom_values(&finished, "context.compaction_failed").len(),
        0
    );
}

#[test]
fn the_untyped_native_bag_is_ignored_and_only_supplied_summarization_counts_are_kept() {
    let mut mapper = OpenCodeMapper::default();
    let ended = mapper.map(&event(
        "session.compaction.ended",
        json!({
            "sessionID": "ses_1",
            "text": "small summary",
            "native": { "coveredItems": 3, "coveredTokens": 8806, "beforeTokens": 900, "afterTokens": 400 }
        }),
    ));
    let compacted = custom_values(&ended, "context.compacted");
    assert_eq!(compacted.len(), 1);
    let body = compacted[0];
    assert_eq!(body["trigger"], "auto");
    assert_eq!(body["summary"], "small summary");
    assert_no_history_counts(body);
    for key in [
        "summarizationModel",
        "summarizationTokens",
        "summarizationCostUsd",
    ] {
        assert!(
            body.get(key).is_none(),
            "native contents never become summarization usage: {body}"
        );
    }

    let partial = mapper.map(&event(
        "session.compaction.ended",
        json!({
            "sessionID": "ses_1",
            "reason": "manual",
            "text": "partial usage",
            "model": { "id": "m", "providerID": "p" },
            "tokens": { "input": 5, "cache": { "read": 2 } },
            "cost": 0
        }),
    ));
    let compacted = custom_values(&partial, "context.compacted");
    assert_eq!(compacted.len(), 1);
    let body = compacted[0];
    assert_eq!(body["summarizationModel"], "p/m");
    assert_eq!(
        body["summarizationTokens"],
        json!({ "input": 5, "cacheRead": 2 })
    );
    assert_eq!(body["summarizationCostUsd"], json!(0.0));
    assert_no_history_counts(body);
}

#[test]
fn a_string_error_is_the_failure_message_and_a_missing_error_uses_the_plain_fallback() {
    let mut mapper = OpenCodeMapper::default();
    let failed = mapper.map(&event(
        "session.compaction.failed",
        json!({ "sessionID": "ses_1", "reason": "auto", "error": "boom" }),
    ));
    assert_eq!(
        custom_values(&failed, "context.compaction_failed")[0]["message"],
        "boom"
    );
    let failed = mapper.map(&event(
        "session.compaction.failed",
        json!({ "sessionID": "ses_1", "reason": "auto" }),
    ));
    assert_eq!(
        custom_values(&failed, "context.compaction_failed")[0]["message"],
        "OpenCode compaction failed."
    );
    // Provider failure text displayed by the UI is bounded; no response body is read.
    let long = "x".repeat(3000);
    let failed = mapper.map(&event(
        "session.compaction.failed",
        json!({ "sessionID": "ses_1", "reason": "auto", "error": { "message": long, "response": { "body": "secret body" } } }),
    ));
    let message = custom_values(&failed, "context.compaction_failed")[0]["message"]
        .as_str()
        .expect("message");
    assert_eq!(message.chars().count(), 2048);
    assert!(!message.contains("secret body"));
}
