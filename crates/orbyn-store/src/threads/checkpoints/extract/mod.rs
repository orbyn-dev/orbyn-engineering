//! Typed AG-UI event extraction into normalized `HistoricalItem` records.

mod format;

use std::collections::HashMap;

use orbyn_contracts::{AgUiEvent, HistoricalItem, HistoricalItemKind, ThreadEvent};
use serde_json::Value;

pub use format::COMMAND_OUTPUT_TAIL_CHARS;
use format::{
    extract_paths, extract_pin_text, file_change_from_value, format_command_text,
    format_plan_value, format_status, is_command_tool, is_file_change_tool, item_from_event,
    non_empty_str, tail_chars, unwrap_proposed_plan,
};

struct TextAccumulator {
    id: String,
    role: String,
    text: String,
    seq: i64,
    ts: String,
    run_id: Option<String>,
}

struct ToolCallAccumulator {
    id: String,
    name: String,
    args_raw: String,
    streamed_output: String,
    streamed_truncated: bool,
    result_content: Option<String>,
    exit_code: Option<i64>,
    outcome: Option<String>,
    seq: i64,
    ts: String,
    run_id: Option<String>,
}

fn upsert_tool_state<'a>(
    map: &'a mut HashMap<String, ToolCallAccumulator>,
    id: &str,
    event: &ThreadEvent,
) -> &'a mut ToolCallAccumulator {
    map.entry(id.to_owned())
        .or_insert_with(|| ToolCallAccumulator {
            id: id.to_owned(),
            name: String::new(),
            args_raw: String::new(),
            streamed_output: String::new(),
            streamed_truncated: false,
            result_content: None,
            exit_code: None,
            outcome: None,
            seq: event.seq,
            ts: event.ts.clone(),
            run_id: event.run_id.clone(),
        })
}

fn finalize_text_messages(
    thread_id: &str,
    messages: HashMap<String, TextAccumulator>,
    out: &mut Vec<HistoricalItem>,
) {
    for (_, msg) in messages {
        if msg.role.eq_ignore_ascii_case("reasoning") {
            continue;
        }
        let trimmed = msg.text.trim();
        if trimmed.is_empty() || crate::threads::is_internal_chief_nudge_text(&msg.role, trimmed) {
            continue;
        }
        let is_plan = msg.id.starts_with("proposed-plan-")
            || (trimmed.starts_with("<proposed_plan>") && trimmed.ends_with("</proposed_plan>"));
        let (kind, text) = if is_plan {
            (
                HistoricalItemKind::ProposedPlan,
                unwrap_proposed_plan(trimmed),
            )
        } else if msg.role.eq_ignore_ascii_case("user") {
            (HistoricalItemKind::UserMessage, trimmed.to_owned())
        } else {
            (HistoricalItemKind::AssistantMessage, trimmed.to_owned())
        };
        out.push(HistoricalItem {
            id: msg.id,
            kind,
            role: Some(msg.role),
            thread_id: thread_id.to_owned(),
            run_id: msg.run_id,
            seq: msg.seq,
            ts: msg.ts,
            text,
            status: None,
            truncated: false,
        });
    }
}

fn finalize_tool_calls(
    thread_id: &str,
    tools: HashMap<String, ToolCallAccumulator>,
    out: &mut Vec<HistoricalItem>,
) {
    for (_, tool) in tools {
        let args_json: Option<Value> = serde_json::from_str(&tool.args_raw).ok();
        if is_command_tool(&tool.name, args_json.as_ref()) {
            let command = args_json
                .as_ref()
                .and_then(|v| v.get("command").or_else(|| v.get("cmd")))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(if tool.name.is_empty() {
                    "command"
                } else {
                    tool.name.as_str()
                });
            let status = format_status(tool.outcome.as_deref(), tool.exit_code);
            let raw_output = tool
                .result_content
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&tool.streamed_output);
            let already_truncated =
                tool.result_content.as_deref().is_none_or(str::is_empty) && tool.streamed_truncated;
            let (text, truncated) =
                format_command_text(command, status.as_deref(), raw_output, already_truncated);
            out.push(HistoricalItem {
                id: tool.id,
                kind: HistoricalItemKind::CommandExecution,
                role: None,
                thread_id: thread_id.to_owned(),
                run_id: tool.run_id,
                seq: tool.seq,
                ts: tool.ts,
                text,
                status,
                truncated,
            });
        } else if is_file_change_tool(&tool.name) {
            let paths = args_json.as_ref().map(extract_paths).unwrap_or_default();
            let status = tool.outcome.or_else(|| {
                tool.result_content
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.len() <= 64)
                    .map(str::to_owned)
            });
            let target = if paths.is_empty() {
                tool.name.clone()
            } else {
                paths.join(", ")
            };
            let text = match status.as_deref() {
                Some(st) => format!("{target} ({st})"),
                None => target,
            };
            out.push(HistoricalItem {
                id: tool.id,
                kind: HistoricalItemKind::FileChange,
                role: None,
                thread_id: thread_id.to_owned(),
                run_id: tool.run_id,
                seq: tool.seq,
                ts: tool.ts,
                text,
                status,
                truncated: false,
            });
        }
    }
}

/// Extracts typed `HistoricalItem` records from `events`, capping command output to the
/// trailing `COMMAND_OUTPUT_TAIL_CHARS` characters and excluding reasoning traces,
/// raw generic tool-call JSON blobs, and binary attachments.
pub fn extract_historical_items(thread_id: &str, events: &[ThreadEvent]) -> Vec<HistoricalItem> {
    let mut messages: HashMap<String, TextAccumulator> = HashMap::new();
    let mut tools: HashMap<String, ToolCallAccumulator> = HashMap::new();
    let mut items: Vec<HistoricalItem> = Vec::new();
    let mut latest_active_plan: Option<HistoricalItem> = None;

    for event in events {
        match &event.event {
            AgUiEvent::TextMessageStart { message_id, role } => {
                let entry = messages
                    .entry(message_id.clone())
                    .or_insert_with(|| TextAccumulator {
                        id: message_id.clone(),
                        role: role.clone(),
                        text: String::new(),
                        seq: event.seq,
                        ts: event.ts.clone(),
                        run_id: event.run_id.clone(),
                    });
                entry.role = role.clone();
            }
            AgUiEvent::TextMessageContent { message_id, delta } => {
                let entry = messages
                    .entry(message_id.clone())
                    .or_insert_with(|| TextAccumulator {
                        id: message_id.clone(),
                        role: "assistant".to_owned(),
                        text: String::new(),
                        seq: event.seq,
                        ts: event.ts.clone(),
                        run_id: event.run_id.clone(),
                    });
                entry.text.push_str(delta);
            }
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                upsert_tool_state(&mut tools, tool_call_id, event).name = tool_call_name.clone();
            }
            AgUiEvent::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                upsert_tool_state(&mut tools, tool_call_id, event)
                    .args_raw
                    .push_str(delta);
            }
            AgUiEvent::ToolCallResult {
                tool_call_id,
                content,
                ..
            } => {
                upsert_tool_state(&mut tools, tool_call_id, event).result_content =
                    Some(content.clone());
            }
            AgUiEvent::RunError { message, code } => {
                let (kind, prefix) = if code.as_deref() == Some("interrupted") {
                    (HistoricalItemKind::RunInterruptResult, "interrupt")
                } else {
                    (HistoricalItemKind::Error, "error")
                };
                items.push(item_from_event(
                    thread_id,
                    event,
                    format!("{prefix}-{}", event.seq),
                    kind,
                    message.clone(),
                    code.clone(),
                    false,
                ));
            }
            AgUiEvent::RunFinished { outcome, .. } => {
                if let Some(val) = outcome
                    && val.get("type").and_then(Value::as_str) == Some("interrupt")
                {
                    let summary = val.get("interrupts").filter(|v| !v.is_null()).map_or_else(
                        || "Run interrupted".to_owned(),
                        |v| format!("Interrupted: {v}"),
                    );
                    items.push(item_from_event(
                        thread_id,
                        event,
                        format!("interrupt-{}", event.seq),
                        HistoricalItemKind::RunInterruptResult,
                        summary,
                        Some("interrupt".to_owned()),
                        false,
                    ));
                }
            }
            AgUiEvent::ActivitySnapshot {
                message_id,
                activity_type,
                content,
                ..
            } => match activity_type.to_ascii_lowercase().as_str() {
                "command" | "command_execution" | "commandexecution" => {
                    let command =
                        non_empty_str(content.get("command").or_else(|| content.get("cmd")))
                            .unwrap_or(message_id.as_str());
                    let exit_code = content
                        .get("exitCode")
                        .or_else(|| content.get("exit_code"))
                        .and_then(Value::as_i64);
                    let status = format_status(non_empty_str(content.get("status")), exit_code);
                    let raw_output = non_empty_str(
                        content
                            .get("output")
                            .or_else(|| content.get("aggregatedOutput"))
                            .or_else(|| content.get("stdout"))
                            .or_else(|| content.get("content")),
                    )
                    .unwrap_or("");
                    let (text, truncated) =
                        format_command_text(command, status.as_deref(), raw_output, false);
                    let id = if message_id.is_empty() {
                        format!("cmd-{}", event.seq)
                    } else {
                        message_id.clone()
                    };
                    items.push(item_from_event(
                        thread_id,
                        event,
                        id,
                        HistoricalItemKind::CommandExecution,
                        text,
                        status,
                        truncated,
                    ));
                }
                "diff" | "file_change" | "filechange" => {
                    if let Some(item) = file_change_from_value(thread_id, event, content) {
                        items.push(item);
                    }
                }
                "plan" | "active_plan" | "activeplan" => {
                    latest_active_plan = Some(item_from_event(
                        thread_id,
                        event,
                        format!("plan-{}", event.seq),
                        HistoricalItemKind::ActivePlan,
                        format_plan_value(content),
                        None,
                        false,
                    ));
                }
                "proposed_plan" | "proposedplan" => {
                    items.push(item_from_event(
                        thread_id,
                        event,
                        format!("proposed-plan-{}", event.seq),
                        HistoricalItemKind::ProposedPlan,
                        format_plan_value(content),
                        None,
                        false,
                    ));
                }
                "error" => {
                    if let Some(msg) =
                        non_empty_str(content.get("message").or_else(|| content.get("error")))
                    {
                        items.push(item_from_event(
                            thread_id,
                            event,
                            format!("error-{}", event.seq),
                            HistoricalItemKind::Error,
                            msg.to_owned(),
                            non_empty_str(content.get("code")).map(str::to_owned),
                            false,
                        ));
                    }
                }
                _ => {}
            },
            AgUiEvent::Custom { name, value } => match name.as_str() {
                "tool.output" => {
                    if let (Some(id), Some(delta)) = (
                        value.get("toolCallId").and_then(Value::as_str),
                        value.get("delta").and_then(Value::as_str),
                    ) {
                        let tool = upsert_tool_state(&mut tools, id, event);
                        tool.streamed_output.push_str(delta);
                        if tool.streamed_output.chars().count() > COMMAND_OUTPUT_TAIL_CHARS * 2 {
                            let (tail, trimmed) =
                                tail_chars(&tool.streamed_output, COMMAND_OUTPUT_TAIL_CHARS);
                            if trimmed {
                                tool.streamed_output = tail.to_owned();
                                tool.streamed_truncated = true;
                            }
                        }
                    }
                }
                "tool.finished" => {
                    if let (Some(id), Some(code)) = (
                        value.get("toolCallId").and_then(Value::as_str),
                        value.get("exitCode").and_then(Value::as_i64),
                    ) {
                        upsert_tool_state(&mut tools, id, event).exit_code = Some(code);
                    }
                }
                "tool.outcome" => {
                    if let (Some(id), Some(outcome)) = (
                        value.get("toolCallId").and_then(Value::as_str),
                        value.get("outcome").and_then(Value::as_str),
                    ) {
                        upsert_tool_state(&mut tools, id, event).outcome = Some(outcome.to_owned());
                    }
                }
                "context.pin" => {
                    if let Some(text) = extract_pin_text(value) {
                        let id = non_empty_str(value.get("id"))
                            .map_or_else(|| format!("pin-{}", event.seq), str::to_owned);
                        items.push(item_from_event(
                            thread_id,
                            event,
                            id,
                            HistoricalItemKind::PinnedConstraint,
                            text,
                            None,
                            false,
                        ));
                    }
                }
                "plan.updated" => {
                    latest_active_plan = Some(item_from_event(
                        thread_id,
                        event,
                        format!("plan-{}", event.seq),
                        HistoricalItemKind::ActivePlan,
                        format_plan_value(value),
                        None,
                        false,
                    ));
                }
                "plan.proposed" => {
                    items.push(item_from_event(
                        thread_id,
                        event,
                        format!("proposed-plan-{}", event.seq),
                        HistoricalItemKind::ProposedPlan,
                        format_plan_value(value),
                        None,
                        false,
                    ));
                }
                "run.interrupted" | "run.stopped" => {
                    let msg = non_empty_str(
                        value
                            .get("message")
                            .or_else(|| value.get("reason"))
                            .or_else(|| value.get("summary")),
                    )
                    .unwrap_or("Run interrupted");
                    items.push(item_from_event(
                        thread_id,
                        event,
                        format!("interrupt-{}", event.seq),
                        HistoricalItemKind::RunInterruptResult,
                        msg.to_owned(),
                        Some("interrupted".to_owned()),
                        false,
                    ));
                }
                "file.changed" | "files.changed" => {
                    if let Some(item) = file_change_from_value(thread_id, event, value) {
                        items.push(item);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    finalize_text_messages(thread_id, messages, &mut items);
    finalize_tool_calls(thread_id, tools, &mut items);
    if let Some(plan) = latest_active_plan {
        items.push(plan);
    }
    items.sort_by_key(|item| item.seq);
    items
}
