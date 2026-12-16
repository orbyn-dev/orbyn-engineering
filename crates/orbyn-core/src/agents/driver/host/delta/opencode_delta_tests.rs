use super::*;

fn event(kind: &str, data: Value) -> Value {
    json!({ "type": kind, "data": data })
}

fn usage_of(events: &[EngineEvent]) -> Option<(u64, Value)> {
    events.iter().find_map(|event| match event {
        EngineEvent::Usage(usage) => Some((usage.total_tokens.unwrap_or(0), usage.raw.clone())),
        _ => None,
    })
}

#[test]
fn text_tool_and_usage_map_to_timeline_events() {
    let mut mapper = OpenCodeMapper::default();
    let start = mapper.map(&event(
        "session.text.started",
        json!({ "assistantMessageID": "m1", "ordinal": 0 }),
    ));
    assert!(matches!(
        start[0],
        EngineEvent::Agui(AgUiEvent::TextMessageStart { .. })
    ));
    let delta = mapper.map(&event(
        "session.text.delta",
        json!({ "assistantMessageID": "m1", "ordinal": 0, "delta": "hello " }),
    ));
    assert!(matches!(
        &delta[0],
        EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) if delta == "hello "
    ));
    // A completion repeats no text that deltas already carried.
    let ended = mapper.map(&event(
        "session.text.ended",
        json!({ "assistantMessageID": "m1", "ordinal": 0, "text": "hello " }),
    ));
    assert!(
        !ended.iter().any(|event| matches!(
            event,
            EngineEvent::Agui(AgUiEvent::TextMessageContent { .. })
        )),
        "a completion repeats no text that deltas already carried: {ended:?}"
    );
    assert!(
        ended
            .iter()
            .any(|event| matches!(event, EngineEvent::Agui(AgUiEvent::TextMessageEnd { .. })))
    );
    mapper.map(&event(
        "session.tool.input.started",
        json!({ "id": "call-1", "name": "shell" }),
    ));
    let tool = mapper.map(&event(
        "session.tool.called",
        json!({ "id": "call-1", "input": { "command": "echo hi" } }),
    ));
    assert!(tool.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::ToolCallStart { tool_call_name, .. }) if tool_call_name == "shell"
    )));
    let done = mapper.map(&event(
        "session.tool.success",
        json!({ "id": "call-1", "content": [{ "type": "text", "text": "hi\n" }], "metadata": { "exit": 0 } }),
    ));
    assert!(done.iter().any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallResult { content, .. }) if content == "hi\n")));
    assert!(
        done.iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallEnd { .. })))
    );
    mapper.map(&event(
        "session.usage.updated",
        json!({ "tokens": { "input": 100, "output": 20, "reasoning": 5 } }),
    ));
    let finished = mapper.finish();
    let (total, raw) = usage_of(&finished).expect("usage");
    assert_eq!(total, 120, "reasoning is not added onto output");
    assert_eq!(raw["reasoningTokens"], 5);
}

#[test]
fn a_failed_tool_records_a_failure_outcome_and_no_text_is_duplicated() {
    let mut mapper = OpenCodeMapper::default();
    let ended = mapper.map(&event(
        "session.text.ended",
        json!({ "assistantMessageID": "m2", "ordinal": 1, "text": "done" }),
    ));
    assert!(ended.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) if delta == "done"
    )));
    let failed = mapper.map(&event(
        "session.tool.failed",
        json!({ "id": "call-2", "error": { "type": "tool.execution", "message": "boom" }, "executed": false }),
    ));
    assert!(failed.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "tool.outcome" && value["outcome"] == "failure"
    )));
    assert!(failed.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::ToolCallResult { content, .. }) if content == "boom"
    )));
    let open = mapper.map(&event(
        "session.tool.called",
        json!({ "id": "call-3", "input": {} }),
    ));
    assert!(
        open.iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallStart { .. })))
    );
    let closed = mapper.finish();
    assert!(
        closed
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallEnd { .. })))
    );
}

/// Recorded shapes from engine-host's OpenCode fixtures: real cumulative usage events carry
/// cached prompt tokens and reasoning; a step end follows every cumulative update.
#[test]
fn recorded_cumulative_usage_includes_cache_and_is_not_double_counted_by_step_ends() {
    let mut mapper = OpenCodeMapper::default();
    mapper.map(&event(
        "session.step.ended",
        json!({ "tokens": { "input": 8743, "output": 1, "reasoning": 99, "cache": { "read": 486, "write": 0 } } }),
    ));
    mapper.map(&event(
        "session.usage.updated",
        json!({ "cost": 0.25, "tokens": { "input": 8743, "output": 1, "reasoning": 99, "cache": { "read": 486, "write": 0 } } }),
    ));
    // The step end after the cumulative update repeats the same totals; it must not add.
    mapper.map(&event(
        "session.step.ended",
        json!({ "tokens": { "input": 8743, "output": 1, "reasoning": 99, "cache": { "read": 486, "write": 0 } } }),
    ));
    let (total, raw) = usage_of(&mapper.finish()).expect("usage");
    assert_eq!(
        total, 9230,
        "input + cache read + output, reasoning not added"
    );
    assert_eq!(raw["inputTokens"], 9229);
    assert_eq!(raw["outputTokens"], 1);
    assert_eq!(raw["cacheReadTokens"], 486);
    assert_eq!(raw["cacheWriteTokens"], 0);
    assert_eq!(raw["reasoningTokens"], 99);
    assert_eq!(raw["costUsd"], 0.25);
}

/// A cancelled or failed run has no runDone usage from the host; the cumulative update still
/// wins over the additive step ends, and a step failure's tokens count when nothing cumulative
/// arrived.
#[test]
fn cancelled_or_failed_runs_use_the_cumulative_update_or_additive_step_tokens_once() {
    // Cancelled after a cumulative update and a repeated step end.
    let mut mapper = OpenCodeMapper::default();
    mapper.map(&event(
        "session.usage.updated",
        json!({ "tokens": { "input": 100, "output": 20, "reasoning": 0, "cache": { "read": 10, "write": 5 } } }),
    ));
    mapper.map(&event(
        "session.step.ended",
        json!({ "tokens": { "input": 100, "output": 20, "reasoning": 0, "cache": { "read": 10, "write": 5 } } }),
    ));
    let (total, raw) = usage_of(&mapper.finish()).expect("usage");
    assert_eq!(
        total, 135,
        "100 input + 10 read + 5 write + 20 output, once"
    );
    assert_eq!(raw["cacheWriteTokens"], 5);

    // A step failure before any cumulative update falls back to the step tokens.
    let mut mapper = OpenCodeMapper::default();
    mapper.map(&event(
        "session.step.ended",
        json!({ "tokens": { "input": 30, "output": 4, "reasoning": 2, "cache": { "read": 6, "write": 0 } } }),
    ));
    mapper.map(&event(
        "session.step.failed",
        json!({ "tokens": { "input": 5, "output": 1, "reasoning": 0, "cache": { "read": 0, "write": 0 } } }),
    ));
    let (total, raw) = usage_of(&mapper.finish()).expect("usage");
    assert_eq!(total, 46, "(30 + 6 + 4) + (5 + 1)");
    assert_eq!(raw["reasoningTokens"], 2);

    // runDone's usage (host cumulative) wins over everything, including a step end after it.
    let mut mapper = OpenCodeMapper::default();
    mapper.map(&event(
        "session.usage.updated",
        json!({ "tokens": { "input": 50, "output": 5, "reasoning": 1, "cache": { "read": 2, "write": 0 } } }),
    ));
    mapper.map(&event(
        "session.step.ended",
        json!({ "tokens": { "input": 50, "output": 5, "reasoning": 1, "cache": { "read": 2, "write": 0 } } }),
    ));
    mapper.note_result_usage(Some(&json!({ "input": 80, "output": 9, "reasoning": 3, "cache": { "read": 7, "write": 1 }, "costUsd": 0.5 })));
    let (total, raw) = usage_of(&mapper.finish()).expect("usage");
    assert_eq!(total, 97, "80 + 7 + 1 + 9");
    assert_eq!(raw["costUsd"], 0.5);
}

#[test]
fn a_string_tool_content_and_a_string_tool_error_are_kept() {
    let mut mapper = OpenCodeMapper::default();
    let done = mapper.map(&event(
        "session.tool.success",
        json!({ "id": "call-4", "content": "plain output", "metadata": { "exit": 0 } }),
    ));
    assert!(done.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::ToolCallResult { content, .. }) if content == "plain output"
    )));
    let failed = mapper.map(&event(
        "session.tool.failed",
        json!({ "id": "call-5", "error": "tool exploded" }),
    ));
    assert!(failed.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::ToolCallResult { content, .. }) if content == "tool exploded"
    )));
}

/// Real `session.tool.progress` shapes (engine-host OpenCode fixtures) carry only metadata:
/// a shell id or a subagent session id with a running status. They surface as a
/// `tool.progress` custom event for the open call and never invent tool input, output or a
/// second start/end.
#[test]
fn recorded_tool_progress_metadata_surfaces_without_corrupting_the_tool_call() {
    let mut mapper = OpenCodeMapper::default();
    mapper.map(&event(
        "session.tool.called",
        json!({ "id": "call_function_dhm47qqj6kq7_1", "input": { "command": "ls" } }),
    ));
    // permission.ndjson: a foreground shell tool names its shell id.
    let shell = mapper.map(&event(
        "session.tool.progress",
        json!({
            "sessionID": "ses_f1483bd0affez3sG5IbKgOai7e",
            "assistantMessageID": "msg_0eb7c4330001dYFQKuTpfD780v",
            "id": "call_function_dhm47qqj6kq7_1",
            "metadata": { "shellID": "sh_0eb7c4d95001BLia1nHaAsK4NU" },
        }),
    ));
    assert!(
        shell.iter().any(|e| matches!(
            e,
            EngineEvent::Agui(AgUiEvent::Custom { name, value })
                if name == "tool.progress"
                    && value == &json!({ "toolCallId": "call_function_dhm47qqj6kq7_1" })
        )),
        "a progress event names the tool call and no invented fields: {shell:?}"
    );
    assert!(shell.iter().all(|e| !matches!(
        e,
        EngineEvent::Agui(
            AgUiEvent::ToolCallStart { .. }
                | AgUiEvent::ToolCallEnd { .. }
                | AgUiEvent::ToolCallArgs { .. }
        )
    )));

    // inbox.ndjson: a subagent tool reports a running status.
    let running = mapper.map(&event(
        "session.tool.progress",
        json!({
            "id": "call_function_dhm47qqj6kq7_1",
            "metadata": { "sessionID": "ses_f14861bfdffea1l0D7wDj5no7d", "status": "running" },
        }),
    ));
    assert!(
        running.iter().any(|e| matches!(
            e,
            EngineEvent::Agui(AgUiEvent::Custom { name, value })
                if name == "tool.progress"
                    && value["toolCallId"] == "call_function_dhm47qqj6kq7_1"
                    && value["status"] == "running"
        )),
        "{running:?}"
    );

    // A progress chunk that does carry text streams as tool output (the other families'
    // `tool.output` convention), capped without splitting a character.
    let chunk = mapper.map(&event(
        "session.tool.progress",
        json!({ "id": "call_function_dhm47qqj6kq7_1", "metadata": { "output": "line one\n" } }),
    ));
    assert!(chunk.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "tool.output"
                && value["toolCallId"] == "call_function_dhm47qqj6kq7_1"
                && value["delta"] == "line one\n"
    )));
    let huge = "é".repeat(MAX_PROGRESS_CHARS + 5);
    let capped = mapper.map(&event(
        "session.tool.progress",
        json!({ "id": "call_function_dhm47qqj6kq7_1", "metadata": { "output": huge } }),
    ));
    let delta = capped
        .iter()
        .find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "tool.output" => {
                value["delta"].as_str().map(str::to_owned)
            }
            _ => None,
        })
        .expect("capped output");
    assert_eq!(delta.chars().count(), MAX_PROGRESS_CHARS);
    assert!(delta.chars().all(|c| c == 'é'));
}

/// The context window read from the host usage RPC is part of the run's one usage event;
/// an unknown window preserves a figure the events already carried.
#[test]
fn the_host_usage_context_window_rides_on_the_runs_one_usage_event() {
    let mut mapper = OpenCodeMapper::default();
    mapper.map(&event(
        "session.usage.updated",
        json!({ "tokens": { "input": 100, "output": 20, "reasoning": 0, "cache": { "read": 10, "write": 0 } } }),
    ));
    mapper.note_context_window(Some(200_000));
    let events = mapper.finish();
    let usage = events
        .iter()
        .find_map(|e| match e {
            EngineEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("one usage event");
    assert_eq!(usage.total_tokens, Some(130));
    assert_eq!(usage.context_window, Some(200_000));

    // An unknown RPC result leaves a window already carried by the events untouched.
    let mut mapper = OpenCodeMapper::default();
    mapper.map(&event(
        "session.usage.updated",
        json!({ "tokens": { "input": 10, "output": 2, "contextWindow": 128_000 } }),
    ));
    mapper.note_context_window(None);
    let events = mapper.finish();
    let usage = events
        .iter()
        .find_map(|e| match e {
            EngineEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("one usage event");
    assert_eq!(usage.context_window, Some(128_000));

    // runDone's own context figure still wins over the RPC value.
    let mut mapper = OpenCodeMapper::default();
    mapper.note_result_usage(Some(&json!({
        "input": 10, "output": 2, "contextWindow": 64_000
    })));
    mapper.note_context_window(Some(200_000));
    let events = mapper.finish();
    let usage = events
        .iter()
        .find_map(|e| match e {
            EngineEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("one usage event");
    assert_eq!(usage.context_window, Some(64_000));
}
