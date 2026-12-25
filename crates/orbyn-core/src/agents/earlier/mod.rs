//! Reading the messages an imported thread had before it was imported, from the session
//! file the engine wrote. See docs/attachments-transcripts.md, "Earlier messages of an
//! imported thread (K36)".

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use orbyn_contracts::{EarlierMessage, EarlierPage};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::agents::history_import::{Kind, find_session_file, kind_root};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::redaction::Redactor;

/// Messages in one page.
const PAGE: usize = 50;
/// Bytes of one message, including the ellipsis a cut leaves.
pub(super) const MAX_TEXT_BYTES: usize = 16 * 1024;
/// The largest session file read, matching the largest transcript read in this group.
pub(super) const MAX_SESSION_BYTES: u64 = 256 * 1024 * 1024;
/// Lines read before the file is refused as too large for this read.
const MAX_SESSION_LINES: usize = 1_000_000;
/// Messages kept before the file is refused as too large for this read.
pub(super) const MAX_MESSAGES: usize = 200_000;
/// A cursor is a few dozen bytes; anything longer was not written here.
const MAX_CURSOR_BYTES: usize = 512;
const CURSOR_VERSION: u8 = 1;
const ELLIPSIS: &str = "…";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mapped {
    pub role: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Cursor {
    v: u8,
    offset: usize,
    size: u64,
    mtime_ns: u64,
    check: String,
}

fn cursor_check(offset: usize, size: u64, mtime_ns: u64) -> String {
    let payload = format!("{CURSOR_VERSION}|{offset}|{size}|{mtime_ns}");
    crate::util::hex(&Sha256::digest(payload.as_bytes()))
}

pub(super) fn unreadable() -> CoreError {
    CoreError::Refused {
        status: 422,
        code: "history_unreadable",
        message:
            "The agent's earlier history could not be read. The session file has moved or changed."
                .into(),
        detail: Value::Null,
    }
}

fn bad_cursor() -> CoreError {
    CoreError::Refused {
        status: 422,
        code: "bad_cursor",
        message: "The earlier-messages cursor is not one Orbyn wrote.".into(),
        detail: Value::Null,
    }
}

fn not_imported() -> CoreError {
    CoreError::Refused {
        status: 404,
        code: "not_imported",
        message: "This thread was not imported from an agent's history.".into(),
        detail: Value::Null,
    }
}

fn provider_engine(name: &str) -> Option<Kind> {
    match name {
        "claude" => Some(Kind::Claude),
        "codex" => Some(Kind::Codex),
        "pi" => Some(Kind::Pi),
        _ => None,
    }
}

fn source_name(engine: Kind) -> &'static str {
    match engine {
        Kind::Claude => "Claude Code",
        Kind::Codex => "Codex",
        Kind::Pi => "Pi",
    }
}

fn mtime_ns(time: Option<SystemTime>) -> u64 {
    time.and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
        })
}

/// The import made the thread at `imported_at`; a session file written later has changed
/// since the import, so its earlier messages are refused rather than guessed.
fn changed_since_import(imported_at: &str, modified: Option<SystemTime>) -> bool {
    let Some(modified) = modified else {
        return false;
    };
    let Ok(modified) = modified.duration_since(UNIX_EPOCH) else {
        return false;
    };
    let Ok(imported) =
        time::OffsetDateTime::parse(imported_at, &time::format_description::well_known::Rfc3339)
    else {
        return false;
    };
    i128::try_from(modified.as_nanos())
        .is_ok_and(|modified| modified > imported.unix_timestamp_nanos())
}

fn encode_cursor(offset: usize, size: u64, mtime_ns: u64) -> String {
    let cursor = Cursor {
        v: CURSOR_VERSION,
        offset,
        size,
        mtime_ns,
        check: cursor_check(offset, size, mtime_ns),
    };
    URL_SAFE_NO_PAD.encode(serde_json::to_vec(&cursor).unwrap_or_default())
}

fn decode_cursor(text: &str) -> Result<Cursor> {
    if text.len() > MAX_CURSOR_BYTES {
        return Err(bad_cursor());
    }
    let bytes = URL_SAFE_NO_PAD.decode(text).map_err(|_| bad_cursor())?;
    if bytes.len() > MAX_CURSOR_BYTES {
        return Err(bad_cursor());
    }
    let cursor: Cursor = serde_json::from_slice(&bytes).map_err(|_| bad_cursor())?;
    if cursor.v != CURSOR_VERSION
        || cursor.check != cursor_check(cursor.offset, cursor.size, cursor.mtime_ns)
    {
        return Err(bad_cursor());
    }
    Ok(cursor)
}

/// The message text a client receives: redacted first, then cut at 16 KiB with an ellipsis.
pub(super) fn wire_text(redactor: &Redactor, text: &str) -> String {
    let redacted = redactor.labelled(text);
    if redacted.len() <= MAX_TEXT_BYTES {
        return redacted;
    }
    let limit = MAX_TEXT_BYTES - ELLIPSIS.len();
    let mut at = limit;
    while !redacted.is_char_boundary(at) {
        at -= 1;
    }
    let mut head = &redacted[..at];
    // A cut inside a `[hidden: label]` marker would show a broken label, so drop that marker.
    if let Some(open) = head
        .rfind("[hidden: ")
        .filter(|open| !head[*open..].contains(']'))
    {
        head = &head[..open];
    }
    let mut cut = head.trim_end().to_owned();
    cut.push_str(ELLIPSIS);
    cut
}

pub(super) fn meta_text(text: &str) -> bool {
    text.trim_start().starts_with('<')
}

fn flush_text(text: &mut String, out: &mut Vec<Mapped>, role: &str) {
    let joined = text.trim();
    if !joined.is_empty() {
        out.push(Mapped {
            role: role.to_owned(),
            text: joined.to_owned(),
        });
    }
    text.clear();
}

fn push_part(out: &mut Vec<Mapped>, role: &str, text: &mut String, part: &str) {
    flush_text(text, out, role);
    if !part.is_empty() {
        out.push(Mapped {
            role: role.to_owned(),
            text: part.to_owned(),
        });
    }
}

pub(super) struct ContentSpec<'a> {
    pub text_kinds: &'a [&'a str],
    pub tool_kinds: &'a [&'a str],
    pub ignored_kinds: &'a [&'a str],
}

pub(super) fn extract_content(
    role: &str,
    content: Option<&Value>,
    skip_meta: bool,
    spec: &ContentSpec<'_>,
) -> Vec<Mapped> {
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
        if spec.text_kinds.contains(&kind) {
            if let Some(value) = part.get("text").and_then(Value::as_str)
                && !(skip_meta && meta_text(value))
            {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(value.trim());
            }
        } else if spec.tool_kinds.contains(&kind) {
            flush_text(&mut text, &mut out, role);
            let name = part.get("name").and_then(Value::as_str).unwrap_or("");
            out.push(Mapped {
                role: "tool".into(),
                text: tool_line(name),
            });
        } else if !spec.ignored_kinds.contains(&kind)
            && let Some(placeholder) = image_part(kind)
        {
            push_part(&mut out, role, &mut text, placeholder);
        }
    }
    flush_text(&mut text, &mut out, role);
    out
}

pub(super) fn for_each_jsonl_object(
    reader: impl BufRead,
    mut on_object: impl FnMut(Value) -> Result<()>,
) -> Result<usize> {
    let mut entries = 0usize;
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
        on_object(value)?;
    }
    Ok(entries)
}

pub(super) fn safe_tool_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.') {
                c
            } else {
                ' '
            }
        })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    cleaned.chars().take(40).collect()
}

pub(super) fn tool_line(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let line = if lower.contains("web_search") || lower.contains("websearch") {
        "Searched the web"
    } else if lower.contains("webfetch") || lower.contains("web_fetch") || lower.contains("fetch") {
        "Fetched a page"
    } else if lower.contains("view_image") || lower.contains("image") {
        "Looked at an image"
    } else if lower.contains("todo") || lower.contains("update_plan") || lower.contains("plan") {
        "Updated the plan"
    } else if lower.contains("task") || lower.contains("subagent") || lower.contains("agent") {
        "Started an agent"
    } else if lower.contains("bash")
        || lower.contains("shell")
        || lower.contains("exec")
        || lower.contains("command")
        || lower.contains("terminal")
    {
        "Ran a command"
    } else if lower.contains("edit")
        || lower.contains("write")
        || lower.contains("patch")
        || lower.contains("notebook")
    {
        "Edited a file"
    } else if lower.contains("grep")
        || lower.contains("glob")
        || lower.contains("search")
        || lower.contains("list")
    {
        "Searched the files"
    } else if lower.contains("read")
        || lower.contains("view")
        || lower.contains("open")
        || lower.contains("cat")
    {
        "Read a file"
    } else {
        let safe = safe_tool_name(name);
        if safe.is_empty() {
            return "Used a tool".to_owned();
        }
        return format!("Used {safe}");
    };
    line.to_owned()
}

fn image_part(kind: &str) -> Option<&'static str> {
    if kind.contains("image") {
        Some("[image]")
    } else if kind.contains("file")
        || kind.contains("document")
        || kind.contains("audio")
        || kind.contains("video")
        || kind.contains("binary")
    {
        Some("[file]")
    } else {
        None
    }
}

fn version_major(text: &str) -> Option<u64> {
    let text = text.trim().trim_start_matches('v');
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn field_major(value: &Value, key: &str) -> Option<u64> {
    let value = value.get(key)?;
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(version_major))
}

fn declared_too_new(value: &Value) -> bool {
    [
        "format_version",
        "formatVersion",
        "schema_version",
        "schemaVersion",
    ]
    .iter()
    .any(|key| field_major(value, key).is_some_and(|major| major > 1))
}

pub(super) fn claude_too_new(value: &Value) -> bool {
    declared_too_new(value) || field_major(value, "version").is_some_and(|major| major > 2)
}

pub(super) fn codex_too_new(value: &Value) -> bool {
    if declared_too_new(value) {
        return true;
    }
    let payload = value.get("payload").unwrap_or(&Value::Null);
    if declared_too_new(payload) {
        return true;
    }
    field_major(payload, "cli_version").is_some_and(|major| major > 0)
        || field_major(payload, "version").is_some_and(|major| major > 1)
}

mod claude;
mod codex_pi;

/// `until` is the import time in Unix nanoseconds; only Pi, which resumes inside the file
/// it was imported from, stops there.
pub(crate) fn parse_session(
    engine: Kind,
    reader: impl BufRead,
    until: Option<i128>,
) -> Result<Vec<Mapped>> {
    match engine {
        Kind::Claude => claude::parse_claude(reader),
        Kind::Codex => codex_pi::parse_codex(reader),
        Kind::Pi => codex_pi::parse_pi(reader, until),
    }
}

impl Core {
    /// The messages an imported thread had before it was imported, from the engine's own
    /// session file. Read only: it writes no row and nothing in the provider's folder.
    pub fn earlier_messages(&self, thread_id: &str, before: Option<&str>) -> Result<EarlierPage> {
        let thread = self.store.thread(thread_id)?;
        let Some(engine) = provider_engine(&thread.engine) else {
            return Err(not_imported());
        };
        if thread.source.is_some()
            || thread.imported_at.is_none()
            || self.store.engine_session(&thread.id)?.is_none()
        {
            return Err(not_imported());
        }
        let Some(root) = kind_root(engine) else {
            return Err(unreadable());
        };
        self.earlier_messages_in(&thread.id, before, &root)
    }

    fn earlier_messages_in(
        &self,
        thread_id: &str,
        before: Option<&str>,
        root: &Path,
    ) -> Result<EarlierPage> {
        let thread = self.store.thread(thread_id)?;
        let Some(engine) = provider_engine(&thread.engine) else {
            return Err(not_imported());
        };
        let Some(imported_at) = thread.imported_at.clone() else {
            return Err(not_imported());
        };
        if thread.source.is_some() {
            return Err(not_imported());
        }
        let Some(session) = self.store.engine_session(&thread.id)? else {
            return Err(not_imported());
        };
        let Some(path) = find_session_file(engine, root, session.as_str()) else {
            return Err(unreadable());
        };
        let metadata = std::fs::metadata(&path).map_err(|_| unreadable())?;
        let size = metadata.len();
        let modified = metadata.modified().ok();
        let mtime = mtime_ns(modified);
        let requested_end = match before {
            None => None,
            Some(text) => {
                let cursor = decode_cursor(text)?;
                if cursor.size != size || cursor.mtime_ns != mtime {
                    return Err(unreadable());
                }
                Some(cursor.offset)
            }
        };
        if engine != Kind::Pi && changed_since_import(imported_at.as_str(), modified) {
            return Err(unreadable());
        }
        if !metadata.is_file() || size > MAX_SESSION_BYTES {
            return Err(unreadable());
        }
        let file = std::fs::File::open(&path).map_err(|_| unreadable())?;
        let reader = BufReader::new(file.take(MAX_SESSION_BYTES + 1));
        let until = (engine == Kind::Pi)
            .then(|| {
                time::OffsetDateTime::parse(
                    imported_at.as_str(),
                    &time::format_description::well_known::Rfc3339,
                )
                .ok()
                .map(|at| at.unix_timestamp_nanos())
            })
            .flatten();
        let parsed = parse_session(engine, reader, until)?;
        let after = std::fs::metadata(&path).map_err(|_| unreadable())?;
        if after.len() != size || mtime_ns(after.modified().ok()) != mtime {
            return Err(unreadable());
        }
        let redactor = self.export_redactor().map_err(|_| unreadable())?;
        let mut messages = Vec::with_capacity(parsed.len());
        for message in parsed {
            let text = wire_text(&redactor, &message.text);
            if text.is_empty() {
                continue;
            }
            messages.push(EarlierMessage {
                role: message.role,
                text,
            });
        }
        let total = messages.len();
        let end = match requested_end {
            Some(offset) => {
                if offset > total || (total - offset) % PAGE != 0 {
                    return Err(bad_cursor());
                }
                offset
            }
            None => total,
        };
        let start = end.saturating_sub(PAGE);
        let page = messages[start..end].to_vec();
        let next_before = (start > 0).then(|| encode_cursor(start, size, mtime));
        tracing::debug!(
            thread_id = %thread.id,
            messages = page.len(),
            total,
            "read earlier messages"
        );
        Ok(EarlierPage {
            source: source_name(engine).to_owned(),
            total: u32::try_from(total).unwrap_or(u32::MAX),
            imported_at,
            next_before,
            messages: page,
        })
    }
}

#[cfg(test)]
mod tests;
