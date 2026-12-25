use std::io::BufRead;

use serde_json::Value;

use super::*;
use crate::error::Result;

const CODEX_CONTENT: ContentSpec<'static> = ContentSpec {
    text_kinds: &["input_text", "output_text", "text"],
    tool_kinds: &[],
    ignored_kinds: &[],
};

fn codex_content(role: &str, content: Option<&Value>, skip_meta: bool) -> Vec<Mapped> {
    extract_content(role, content, skip_meta, &CODEX_CONTENT)
}

fn push_codex(out: &mut Vec<Mapped>, messages: Vec<Mapped>) -> Result<()> {
    for message in messages {
        if out
            .last()
            .is_some_and(|last| last.role == message.role && last.text == message.text)
        {
            continue;
        }
        out.push(message);
        if out.len() > MAX_MESSAGES {
            return Err(unreadable());
        }
    }
    Ok(())
}

pub(super) fn parse_codex(reader: impl BufRead) -> Result<Vec<Mapped>> {
    let mut out = Vec::new();
    let mut recognized = 0usize;
    let entries = for_each_jsonl_object(reader, |value| {
        if codex_too_new(&value) {
            return Err(unreadable());
        }
        let payload = value.get("payload").unwrap_or(&Value::Null);
        match value.get("type").and_then(Value::as_str).unwrap_or("") {
            "session_meta" | "turn_context" | "compacted" | "world_state" => {
                recognized += 1;
            }
            "event_msg" => {
                recognized += 1;
                let kind = payload.get("type").and_then(Value::as_str).unwrap_or("");
                let messages = match kind {
                    "user_message" => {
                        let mut messages = Vec::new();
                        if let Some(text) = payload.get("message").and_then(Value::as_str)
                            && !text.trim().is_empty()
                            && !meta_text(text)
                        {
                            messages.push(Mapped {
                                role: "user".into(),
                                text: text.trim().to_owned(),
                            });
                        }
                        if messages.is_empty()
                            && payload
                                .get("images")
                                .and_then(Value::as_array)
                                .is_some_and(|images| !images.is_empty())
                        {
                            messages.push(Mapped {
                                role: "user".into(),
                                text: "[image]".into(),
                            });
                        }
                        messages
                    }
                    "agent_message" => payload
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(|text| {
                            vec![Mapped {
                                role: "assistant".into(),
                                text: text.to_owned(),
                            }]
                        })
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                push_codex(&mut out, messages)?;
            }
            "response_item" => {
                recognized += 1;
                let kind = payload.get("type").and_then(Value::as_str).unwrap_or("");
                let messages = match kind {
                    "message" => {
                        let role = payload.get("role").and_then(Value::as_str).unwrap_or("");
                        match role {
                            "user" => codex_content("user", payload.get("content"), true),
                            "assistant" => {
                                codex_content("assistant", payload.get("content"), false)
                            }
                            _ => Vec::new(),
                        }
                    }
                    "function_call" | "custom_tool_call" => {
                        let name = payload
                            .get("name")
                            .or_else(|| payload.get("tool"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        vec![Mapped {
                            role: "tool".into(),
                            text: tool_line(name),
                        }]
                    }
                    "local_shell_call" => vec![Mapped {
                        role: "tool".into(),
                        text: "Ran a command".into(),
                    }],
                    "web_search_call" => vec![Mapped {
                        role: "tool".into(),
                        text: "Searched the web".into(),
                    }],
                    "mcp_tool_call" => {
                        let name = payload
                            .get("tool")
                            .or_else(|| payload.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        vec![Mapped {
                            role: "tool".into(),
                            text: tool_line(name),
                        }]
                    }
                    _ => Vec::new(),
                };
                push_codex(&mut out, messages)?;
            }
            _ => {}
        }
        Ok(())
    })?;
    if entries == 0 || recognized == 0 {
        return Err(unreadable());
    }
    Ok(out)
}

/// Entries of the active branch of a Pi session. Pi stores a tree: each entry names its
/// `parentId`, and the conversation a resume continues is the path from the last entry to the
/// root, so an abandoned branch is not shown. A file without ids is read in file order.
struct PiEntry {
    id: Option<String>,
    parent: Option<String>,
    messages: Vec<Mapped>,
}

const PI_CONTENT: ContentSpec<'static> = ContentSpec {
    text_kinds: &["text"],
    tool_kinds: &["toolCall", "tool_call", "toolUse"],
    ignored_kinds: &["thinking", "redacted_thinking"],
};

fn pi_content(role: &str, content: Option<&Value>) -> Vec<Mapped> {
    extract_content(role, content, false, &PI_CONTENT)
}

pub(super) fn parse_pi(reader: impl BufRead, until: Option<i128>) -> Result<Vec<Mapped>> {
    let mut entries: Vec<PiEntry> = Vec::new();
    let mut recognized = 0usize;
    let mut count = 0usize;
    let seen = for_each_jsonl_object(reader, |value| {
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "session"
            && (declared_too_new(&value) || field_major(&value, "version").is_some_and(|v| v > 3))
        {
            return Err(unreadable());
        }
        if matches!(
            kind,
            "session"
                | "message"
                | "model_change"
                | "thinking_level_change"
                | "compaction"
                | "branch_summary"
                | "custom"
                | "custom_message"
                | "label"
                | "session_info"
        ) {
            recognized += 1;
        }
        let text_of = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        // Pi appends to this same file when the imported thread resumes, so what the file
        // gained after the import is the thread's own history, not an earlier message.
        if until.is_some_and(|until| {
            text_of("timestamp")
                .and_then(|text| {
                    time::OffsetDateTime::parse(
                        &text,
                        &time::format_description::well_known::Rfc3339,
                    )
                    .ok()
                })
                .is_some_and(|stamp| stamp.unix_timestamp_nanos() > until)
        }) {
            return Ok(());
        }
        let messages = if kind == "message" {
            let message = value.get("message").unwrap_or(&Value::Null);
            match message.get("role").and_then(Value::as_str).unwrap_or("") {
                "user" => pi_content("user", message.get("content")),
                "assistant" => pi_content("assistant", message.get("content")),
                "bashExecution" => vec![Mapped {
                    role: "tool".into(),
                    text: "Ran a command".into(),
                }],
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        count += messages.len();
        if count > MAX_MESSAGES {
            return Err(unreadable());
        }
        if kind == "session" {
            return Ok(());
        }
        entries.push(PiEntry {
            id: text_of("id"),
            parent: text_of("parentId"),
            messages,
        });
        Ok(())
    })?;
    if seen == 0 || recognized == 0 {
        return Err(unreadable());
    }
    // Follow parent links from the last entry; any entry without an id means file order.
    let linked = !entries.is_empty() && entries.iter().all(|entry| entry.id.is_some());
    if !linked {
        return Ok(entries
            .into_iter()
            .flat_map(|entry| entry.messages)
            .collect());
    }
    let index: std::collections::HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(at, entry)| entry.id.as_deref().map(|id| (id, at)))
        .collect();
    let mut chain = Vec::new();
    let mut at = Some(entries.len() - 1);
    while let Some(current) = at {
        if chain.len() > entries.len() {
            return Err(unreadable());
        }
        chain.push(current);
        at = entries[current]
            .parent
            .as_deref()
            .and_then(|parent| index.get(parent).copied());
    }
    chain.reverse();
    let mut out = Vec::new();
    for at in chain {
        out.append(&mut entries[at].messages);
    }
    Ok(out)
}
