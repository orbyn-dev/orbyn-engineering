//! Sensitive-input redaction for Computer Use targets and arguments.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::{Map, Value};

const REDACTED: &str = "[REDACTED]";

pub(super) const TEXT_ENTRY_ACTIONS: &[&str] = &[
    "desktop.type",
    "desktop.set-value",
    "desktop.clipboard-set",
    "desktop.paste",
    "desktop.key",
];

const SENSITIVE_KEY_FRAGMENTS: &[&str] = &[
    "password",
    "passwd",
    "passcode",
    "pwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "passphrase",
    "pin",
    "otp",
    "credential",
    "auth",
    "authorization",
    "bearer",
    "ssn",
    "cvv",
    "private_key",
    "cookie",
];

pub(super) fn is_text_entry_action(action: &str, args: Option<&Value>) -> bool {
    if TEXT_ENTRY_ACTIONS.contains(&action) {
        return true;
    }
    if action == "desktop.ax-action" {
        return args
            .and_then(|v| v.get("action"))
            .and_then(Value::as_str)
            .is_some_and(|act| {
                act.eq_ignore_ascii_case("set_value") || act.eq_ignore_ascii_case("set-value")
            });
    }
    false
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_KEY_FRAGMENTS
        .iter()
        .any(|frag| lower.contains(frag))
}

fn kv_secret_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)\b([A-Za-z0-9_-]*(?:password|passwd|passcode|pwd|secret|token|api_?key|passphrase|pin|otp|credential|private_?key|cookie))(\s*[:=]\s*)("[^"]*"|'[^']*'|[^\s&,;]+)"#,
        )
        .expect("valid key=value redaction regex")
    })
}

fn redact_string_value(text: &str) -> String {
    let scrubbed = crate::redaction::redact(text);
    kv_secret_regex()
        .replace_all(&scrubbed, |caps: &regex::Captures<'_>| {
            format!("{}{}{REDACTED}", &caps[1], &caps[2])
        })
        .into_owned()
}

/// Redacts text-entry payloads, sensitive key=value fragments, and built-in secret patterns from a target string.
pub fn redact_target(action: &str, target: &str) -> String {
    if TEXT_ENTRY_ACTIONS.contains(&action) {
        if let Some((cmd, _)) = target.split_once(' ')
            && !cmd.is_empty()
        {
            return format!("{} {REDACTED}", redact_string_value(cmd));
        }
        return REDACTED.to_owned();
    }
    redact_string_value(target)
}

fn redact_value(value: &Value, is_text_entry: bool) -> Value {
    match value {
        Value::String(s) => {
            if is_text_entry {
                Value::String(REDACTED.to_owned())
            } else {
                Value::String(redact_string_value(s))
            }
        }
        Value::Number(_) | Value::Bool(_) if is_text_entry => Value::String(REDACTED.to_owned()),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| redact_value(item, is_text_entry))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                let text_field = is_text_entry
                    && (k.eq_ignore_ascii_case("text") || k.eq_ignore_ascii_case("value"));
                let text_args = is_text_entry
                    && (k.eq_ignore_ascii_case("argv") || k.eq_ignore_ascii_case("args"));
                if text_field || is_sensitive_key(k) {
                    out.insert(k.clone(), Value::String(REDACTED.to_owned()));
                } else {
                    out.insert(k.clone(), redact_value(v, text_args));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Redacts text-entry payloads, sensitive keys, and secret patterns from action arguments.
pub fn redact_args(action: &str, args: &Value) -> Value {
    let is_text_entry = is_text_entry_action(action, Some(args));
    redact_value(args, is_text_entry)
}
