//! Ephemeral console log capture for preview tabs (no persistence).

use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

use orbyn_contracts::PreviewConsoleEntry;
use serde_json::Value;

/// Maximum console entries kept per live preview tab before the oldest drops.
pub(in crate::browser::preview) const MAX_CONSOLE_ENTRIES: usize = 200;
const MAX_CONSOLE_TEXT_CHARS: usize = 2_000;
const MAX_CONSOLE_SOURCE_CHARS: usize = 200;

/// Bounded per-tab console ring with monotonic ids so clears and polling never collide.
#[derive(Default)]
pub struct ConsoleBuffer {
    next_id: u64,
    entries: VecDeque<PreviewConsoleEntry>,
}

impl ConsoleBuffer {
    pub fn entries(&self) -> Vec<PreviewConsoleEntry> {
        self.entries.iter().cloned().collect()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Parses a CDP `Runtime.consoleAPICalled`, `Runtime.exceptionThrown` or `Log.entryAdded` event.
    pub fn record_cdp_event(&mut self, method: &str, params: &Value) -> bool {
        let Some((level, text, ts_ms, source)) = parse_event(method, params) else {
            return false;
        };
        if text.trim().is_empty() {
            return false;
        }
        self.next_id = self.next_id.saturating_add(1);
        if self.entries.len() >= MAX_CONSOLE_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back(PreviewConsoleEntry {
            id: self.next_id,
            level: level.to_owned(),
            text: clamp_chars(&text, MAX_CONSOLE_TEXT_CHARS),
            ts_ms,
            source: source.map(|value| clamp_chars(&value, MAX_CONSOLE_SOURCE_CHARS)),
        });
        true
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}

fn cdp_ts_ms(value: Option<&Value>) -> u64 {
    match value.and_then(Value::as_f64) {
        Some(raw) if raw.is_finite() && raw > 1_000_000_000_000.0 => raw as u64,
        _ => now_ms(),
    }
}

fn clamp_chars(text: &str, limit: usize) -> String {
    let mut out = String::new();
    for (count, ch) in text.chars().enumerate() {
        if count >= limit {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn short_source(url: Option<&str>, line_one_based: Option<u64>) -> Option<String> {
    let raw = url?.trim();
    if raw.is_empty() {
        return None;
    }
    let without_query = raw.split(['?', '#']).next().unwrap_or(raw);
    let label = without_query
        .rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or(without_query);
    Some(match line_one_based {
        Some(line) if line > 0 => format!("{label}:{line}"),
        _ => label.to_owned(),
    })
}

fn format_remote_arg(arg: &Value) -> String {
    if let Some(value) = arg.get("value") {
        return match value {
            Value::String(text) => text.clone(),
            Value::Null => "null".to_owned(),
            other => other.to_string(),
        };
    }
    if let Some(text) = arg.get("unserializableValue").and_then(Value::as_str) {
        return text.to_owned();
    }
    if let Some(text) = arg.get("description").and_then(Value::as_str) {
        return text.to_owned();
    }
    arg.get("type")
        .and_then(Value::as_str)
        .unwrap_or("undefined")
        .to_owned()
}

fn parse_event(
    method: &str,
    params: &Value,
) -> Option<(&'static str, String, u64, Option<String>)> {
    match method {
        "Runtime.consoleAPICalled" => {
            let level = match params.get("type").and_then(Value::as_str).unwrap_or("log") {
                "error" | "assert" => "error",
                "warning" => "warn",
                "info" => "info",
                _ => "log",
            };
            let text = params
                .get("args")
                .and_then(Value::as_array)
                .map(|args| {
                    args.iter()
                        .map(format_remote_arg)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            let frame = params.pointer("/stackTrace/callFrames/0");
            let source = short_source(
                frame
                    .and_then(|item| item.get("url"))
                    .and_then(Value::as_str),
                frame
                    .and_then(|item| item.get("lineNumber"))
                    .and_then(Value::as_u64)
                    .map(|line| line.saturating_add(1)),
            );
            Some((level, text, cdp_ts_ms(params.get("timestamp")), source))
        }
        "Runtime.exceptionThrown" => {
            let details = params.get("exceptionDetails")?;
            let description = details
                .pointer("/exception/description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty());
            let headline = details
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty());
            let text = match (headline, description) {
                (_, Some(desc)) => desc.to_owned(),
                (Some(head), None) => head.to_owned(),
                (None, None) => return None,
            };
            let source = short_source(
                details.get("url").and_then(Value::as_str),
                details
                    .get("lineNumber")
                    .and_then(Value::as_u64)
                    .map(|line| line.saturating_add(1)),
            );
            Some(("error", text, cdp_ts_ms(params.get("timestamp")), source))
        }
        "Log.entryAdded" => {
            let entry = params.get("entry")?;
            let level = match entry.get("level").and_then(Value::as_str).unwrap_or("info") {
                "error" => "error",
                "warning" => "warn",
                "info" => "info",
                _ => "log",
            };
            let text = entry.get("text").and_then(Value::as_str)?.to_owned();
            let source = short_source(
                entry.get("url").and_then(Value::as_str),
                entry
                    .get("lineNumber")
                    .and_then(Value::as_u64)
                    .map(|line| line.saturating_add(1)),
            );
            Some((level, text, cdp_ts_ms(entry.get("timestamp")), source))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn captures_console_levels_exceptions_and_browser_logs() {
        let mut buffer = ConsoleBuffer::default();
        assert!(buffer.record_cdp_event(
            "Runtime.consoleAPICalled",
            &json!({
                "type": "warning",
                "timestamp": 1_700_000_000_000.0,
                "args": [{ "type": "string", "value": "Cookie without SameSite" }],
                "stackTrace": { "callFrames": [{ "url": "http://localhost:5173/src/auth.ts?v=1", "lineNumber": 15 }] }
            }),
        ));
        assert!(buffer.record_cdp_event(
            "Runtime.exceptionThrown",
            &json!({
                "timestamp": 1_700_000_001_000.0,
                "exceptionDetails": {
                    "text": "Uncaught",
                    "url": "http://localhost:5173/src/redirect.ts",
                    "lineNumber": 15,
                    "exception": { "description": "TypeError: next is undefined" }
                }
            }),
        ));
        assert!(buffer.record_cdp_event(
            "Log.entryAdded",
            &json!({
                "entry": {
                    "level": "info",
                    "text": "GET /login 200",
                    "timestamp": 1_700_000_002_000.0
                }
            }),
        ));
        let items = buffer.entries();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].level, "warn");
        assert_eq!(items[0].source.as_deref(), Some("auth.ts:16"));
        assert_eq!(items[1].level, "error");
        assert_eq!(items[1].text, "TypeError: next is undefined");
        assert_eq!(items[1].source.as_deref(), Some("redirect.ts:16"));
        assert_eq!(items[2].level, "info");
        assert_eq!(items[2].text, "GET /login 200");

        buffer.clear();
        assert!(buffer.entries().is_empty());
        assert!(buffer.record_cdp_event(
            "Runtime.consoleAPICalled",
            &json!({ "type": "log", "args": [{ "type": "string", "value": "after clear" }] }),
        ));
        assert_eq!(buffer.entries()[0].id, 4);
    }

    #[test]
    fn bounds_entries_and_message_length() {
        let mut buffer = ConsoleBuffer::default();
        for index in 0..(MAX_CONSOLE_ENTRIES + 25) {
            buffer.record_cdp_event(
                "Runtime.consoleAPICalled",
                &json!({ "type": "log", "args": [{ "type": "string", "value": format!("msg-{index}") }] }),
            );
        }
        assert_eq!(buffer.entries().len(), MAX_CONSOLE_ENTRIES);
        assert_eq!(buffer.entries()[0].text, "msg-25");

        buffer.record_cdp_event(
            "Runtime.consoleAPICalled",
            &json!({ "type": "error", "args": [{ "type": "string", "value": "x".repeat(MAX_CONSOLE_TEXT_CHARS + 50) }] }),
        );
        let last = buffer.entries().pop().unwrap();
        assert_eq!(last.text.chars().count(), MAX_CONSOLE_TEXT_CHARS + 1);
        assert!(last.text.ends_with('…'));
    }
}
