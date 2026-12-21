//! Normalized historical item extraction from `effective_handoff_events`.

use std::collections::HashMap;

use orbyn_contracts::{AgUiEvent, HistoricalItem, HistoricalItemKind, ThreadEvent};
use serde_json::Value;

const MAX_TOOL_ITEM_CHARS: usize = 1_500;

fn truncate_chars_tail(text: &str, max_chars: usize) -> (String, bool) {
    let count = text.chars().count();
    if count <= max_chars {
        (text.to_owned(), false)
    } else {
        (text.chars().take(max_chars).collect(), true)
    }
}

fn classify_tool_kind(tool_name: &str) -> HistoricalItemKind {
    let lower = tool_name.to_ascii_lowercase();
    if lower.contains("edit")
        || lower.contains("write")
        || lower.contains("patch")
        || lower.contains("file")
    {
        HistoricalItemKind::FileChange
    } else {
        HistoricalItemKind::CommandExecution
    }
}

/// Builds normalized [`HistoricalItem`] records from `effective_events`, keeping only events
/// with `seq > delta_after_seq` when `delta_after_seq` is `Some`, bounded to `budget_chars`.
pub fn build_delta_handoff_items(
    effective_events: &[ThreadEvent],
    delta_after_seq: Option<i64>,
    budget_chars: usize,
) -> Vec<HistoricalItem> {
    build_delta_handoff_with_omissions(effective_events, delta_after_seq, budget_chars).0
}

pub(super) fn build_delta_handoff_with_omissions(
    effective_events: &[ThreadEvent],
    delta_after_seq: Option<i64>,
    budget_chars: usize,
) -> (Vec<HistoricalItem>, Vec<String>) {
    let mut items: Vec<HistoricalItem> = Vec::new();
    let mut active_messages: HashMap<String, usize> = HashMap::new();
    let mut active_tools: HashMap<String, usize> = HashMap::new();

    for event in effective_events {
        if delta_after_seq.is_some_and(|after| event.seq <= after) {
            continue;
        }
        match &event.event {
            AgUiEvent::TextMessageStart { message_id, role } => {
                let kind = if role == "user" {
                    HistoricalItemKind::UserMessage
                } else {
                    HistoricalItemKind::AssistantMessage
                };
                let idx = items.len();
                items.push(HistoricalItem {
                    id: message_id.clone(),
                    kind,
                    role: Some(role.clone()),
                    thread_id: event.thread_id.clone(),
                    run_id: event.run_id.clone(),
                    seq: event.seq,
                    ts: event.ts.clone(),
                    text: String::new(),
                    status: None,
                    truncated: false,
                });
                active_messages.insert(message_id.clone(), idx);
            }
            AgUiEvent::TextMessageContent { message_id, delta } => {
                if let Some(&idx) = active_messages.get(message_id) {
                    items[idx].text.push_str(delta);
                    items[idx].seq = items[idx].seq.max(event.seq);
                } else {
                    let idx = items.len();
                    items.push(HistoricalItem {
                        id: message_id.clone(),
                        kind: HistoricalItemKind::AssistantMessage,
                        role: Some("assistant".into()),
                        thread_id: event.thread_id.clone(),
                        run_id: event.run_id.clone(),
                        seq: event.seq,
                        ts: event.ts.clone(),
                        text: delta.clone(),
                        status: None,
                        truncated: false,
                    });
                    active_messages.insert(message_id.clone(), idx);
                }
            }
            AgUiEvent::TextMessageEnd { message_id } => {
                if let Some(&idx) = active_messages.get(message_id)
                    && (message_id.starts_with("proposed-plan-")
                        || items[idx].text.contains("<proposed_plan>"))
                {
                    items[idx].kind = HistoricalItemKind::ProposedPlan;
                }
            }
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                let idx = items.len();
                items.push(HistoricalItem {
                    id: tool_call_id.clone(),
                    kind: classify_tool_kind(tool_call_name),
                    role: Some("tool".into()),
                    thread_id: event.thread_id.clone(),
                    run_id: event.run_id.clone(),
                    seq: event.seq,
                    ts: event.ts.clone(),
                    text: format!("Tool {tool_call_name}"),
                    status: Some("started".into()),
                    truncated: false,
                });
                active_tools.insert(tool_call_id.clone(), idx);
            }
            AgUiEvent::ToolCallResult {
                message_id,
                tool_call_id,
                content,
                role,
            } => {
                let (clipped, clipped_flag) = truncate_chars_tail(content, MAX_TOOL_ITEM_CHARS);
                if let Some(&idx) = active_tools.get(tool_call_id) {
                    if !clipped.trim().is_empty() {
                        items[idx].text.push_str(": ");
                        items[idx].text.push_str(clipped.trim());
                    }
                    items[idx].status = Some("completed".into());
                    items[idx].truncated |= clipped_flag;
                    items[idx].seq = items[idx].seq.max(event.seq);
                } else if !clipped.trim().is_empty() {
                    items.push(HistoricalItem {
                        id: message_id.clone(),
                        kind: HistoricalItemKind::CommandExecution,
                        role: role.clone().or_else(|| Some("tool".into())),
                        thread_id: event.thread_id.clone(),
                        run_id: event.run_id.clone(),
                        seq: event.seq,
                        ts: event.ts.clone(),
                        text: clipped,
                        status: Some("completed".into()),
                        truncated: clipped_flag,
                    });
                }
            }
            AgUiEvent::ActivitySnapshot {
                message_id,
                activity_type,
                content,
                ..
            } if activity_type == "diff" => {
                if let Some(files) = content.get("files").and_then(Value::as_array) {
                    let paths: Vec<&str> = files
                        .iter()
                        .filter_map(|f| f.get("path").and_then(Value::as_str))
                        .collect();
                    if !paths.is_empty() {
                        items.push(HistoricalItem {
                            id: message_id.clone(),
                            kind: HistoricalItemKind::FileChange,
                            role: Some("tool".into()),
                            thread_id: event.thread_id.clone(),
                            run_id: event.run_id.clone(),
                            seq: event.seq,
                            ts: event.ts.clone(),
                            text: format!("Modified files: {}", paths.join(", ")),
                            status: Some("completed".into()),
                            truncated: false,
                        });
                    }
                }
            }
            AgUiEvent::RunError { message, code } => {
                items.push(HistoricalItem {
                    id: format!("error-{}", event.seq),
                    kind: HistoricalItemKind::Error,
                    role: Some("system".into()),
                    thread_id: event.thread_id.clone(),
                    run_id: event.run_id.clone(),
                    seq: event.seq,
                    ts: event.ts.clone(),
                    text: message.clone(),
                    status: code.clone(),
                    truncated: false,
                });
            }
            AgUiEvent::RunFinished {
                run_id,
                outcome: Some(outcome),
                ..
            } if outcome.get("type").and_then(Value::as_str) == Some("interrupt") => {
                items.push(HistoricalItem {
                    id: format!("interrupt-{run_id}"),
                    kind: HistoricalItemKind::RunInterruptResult,
                    role: Some("system".into()),
                    thread_id: event.thread_id.clone(),
                    run_id: event.run_id.clone(),
                    seq: event.seq,
                    ts: event.ts.clone(),
                    text: outcome.to_string(),
                    status: Some("interrupted".into()),
                    truncated: false,
                });
            }
            _ => {}
        }
    }

    items.retain(|item| !item.text.trim().is_empty());
    if budget_chars == 0 {
        return (items, Vec::new());
    }

    let mut kept = Vec::new();
    let mut omitted_ids = Vec::new();
    let mut used = 0usize;
    let mut full = false;
    for mut item in items.into_iter().rev() {
        if full {
            omitted_ids.push(item.id);
            continue;
        }
        let len = item.text.chars().count();
        if used + len <= budget_chars {
            used += len;
            kept.push(item);
        } else if kept.is_empty() {
            let skip = len.saturating_sub(budget_chars);
            item.text = item.text.chars().skip(skip).collect();
            item.truncated = true;
            kept.push(item);
            full = true;
        } else {
            omitted_ids.push(item.id);
            full = true;
        }
    }
    kept.reverse();
    omitted_ids.reverse();
    (kept, omitted_ids)
}
