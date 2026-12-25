use std::io::BufRead;

use serde_json::Value;

use super::*;
use crate::error::Result;

struct Group {
    key: Option<String>,
    messages: Vec<Mapped>,
}

const CLAUDE_CONTENT: ContentSpec<'static> = ContentSpec {
    text_kinds: &["text"],
    tool_kinds: &["tool_use", "server_tool_use", "mcp_tool_use"],
    ignored_kinds: &["thinking", "redacted_thinking", "tool_result"],
};

fn claude_content(role: &str, content: Option<&Value>, skip_meta: bool) -> Vec<Mapped> {
    extract_content(role, content, skip_meta, &CLAUDE_CONTENT)
}

pub(super) fn parse_claude(reader: impl BufRead) -> Result<Vec<Mapped>> {
    let mut groups: Vec<Group> = Vec::new();
    let mut recognized = 0usize;
    let mut count = 0usize;
    let entries = for_each_jsonl_object(reader, |value| {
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
            return Ok(());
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
                    return Ok(());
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
                    return Ok(());
                }
                Group { key, messages }
            }
            "user" => {
                let messages = claude_content("user", value.pointer("/message/content"), true);
                if messages.is_empty() {
                    return Ok(());
                }
                Group {
                    key: None,
                    messages,
                }
            }
            _ => return Ok(()),
        };
        count += messages.messages.len();
        if count > MAX_MESSAGES {
            return Err(unreadable());
        }
        groups.push(messages);
        Ok(())
    })?;
    if entries == 0 || recognized == 0 {
        return Err(unreadable());
    }
    let mut out = Vec::new();
    for group in groups {
        out.extend(group.messages);
    }
    Ok(out)
}
