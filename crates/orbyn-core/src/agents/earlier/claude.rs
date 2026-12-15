use std::io::BufRead;

use serde_json::Value;

use super::*;
use crate::error::Result;

struct Group {
    key: Option<String>,
    messages: Vec<Mapped>,
}

fn claude_content(role: &str, content: Option<&Value>, skip_meta: bool) -> Vec<Mapped> {
    let mut out = Vec::new();
    let Some(content) = content else {
        return out;
    };
    if let Some(text) = content.as_str() {
        let text = text.trim();
        if !text.is_empty() && !(skip_meta && meta_text(text)) {
            out.push(Mapped {
                role: role.to_owned(),
                text: text.to_owned(),
            });
        }
        return out;
    }
    let Some(parts) = content.as_array() else {
        return out;
    };
    let mut text = String::new();
    for part in parts {
        let kind = part.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "text" => {
                if let Some(value) = part.get("text").and_then(Value::as_str)
                    && !(skip_meta && meta_text(value))
                {
                    if !text.is_empty() {
                        text.push_str("\n\n");
                    }
                    text.push_str(value.trim());
                }
            }
            "tool_use" | "server_tool_use" | "mcp_tool_use" => {
                flush_text(&mut text, &mut out, role);
                let name = part.get("name").and_then(Value::as_str).unwrap_or("");
                out.push(Mapped {
                    role: "tool".into(),
                    text: tool_line(name),
                });
            }
            "thinking" | "redacted_thinking" | "tool_result" => {}
            other => {
                if let Some(placeholder) = image_part(other) {
                    push_part(&mut out, role, &mut text, placeholder);
                }
            }
        }
    }
    flush_text(&mut text, &mut out, role);
    out
}

pub(super) fn parse_claude(reader: impl BufRead) -> Result<Vec<Mapped>> {
    let mut groups: Vec<Group> = Vec::new();
    let mut entries = 0usize;
    let mut recognized = 0usize;
    let mut count = 0usize;
    for (line_no, line) in reader.lines().enumerate() {
        if line_no >= MAX_SESSION_LINES {
            return Err(unreadable());
        }
        let line = line.map_err(|_| unreadable())?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if !value.is_object() {
            continue;
        }
        entries += 1;
        if claude_too_new(&value) {
            return Err(unreadable());
        }
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        let known = matches!(
            kind,
            "user"
                | "assistant"
                | "system"
                | "summary"
                | "queue-operation"
                | "progress"
                | "file-history-snapshot"
                | "custom-title"
                | "agent-name"
                | "permission-mode"
                | "last-prompt"
        );
        if known {
            recognized += 1;
        }
        if value.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let messages = match kind {
            "assistant" => {
                let key = value
                    .pointer("/message/id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let messages =
                    claude_content("assistant", value.pointer("/message/content"), false);
                if messages.is_empty() {
                    continue;
                }
                if let Some(key) = key.as_deref()
                    && let Some(group) = groups
                        .iter_mut()
                        .find(|group| group.key.as_deref() == Some(key))
                {
                    count = count.saturating_sub(group.messages.len());
                    count += messages.len();
                    group.messages = messages;
                    if count > MAX_MESSAGES {
                        return Err(unreadable());
                    }
                    continue;
                }
                Group { key, messages }
            }
            "user" => {
                let messages = claude_content("user", value.pointer("/message/content"), true);
                if messages.is_empty() {
                    continue;
                }
                Group {
                    key: None,
                    messages,
                }
            }
            _ => continue,
        };
        count += messages.messages.len();
        if count > MAX_MESSAGES {
            return Err(unreadable());
        }
        groups.push(messages);
    }
    if entries == 0 || recognized == 0 {
        return Err(unreadable());
    }
    let mut out = Vec::new();
    for group in groups {
        out.extend(group.messages);
    }
    Ok(out)
}
