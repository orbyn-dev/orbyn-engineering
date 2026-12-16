//! Marked, deterministic reduction of long tool output where Orbyn controls context.
//!
//! Before broader compaction touches a conversation, Orbyn shortens a large diagnostic
//! tool result to a bounded size that keeps its beginning, its end and the error-marker
//! lines from the omitted middle. The reduction is never silent: a header and footer
//! state the original byte count and digest, whether an authorized original was retained
//! (with its link) or is unavailable, and that replaying the same output yields the same
//! reduction. The function is pure and deterministic, so the same bytes and budget always
//! produce the same text. Required instruction bodies and skill responses do not pass
//! through this reducer: skill delivery is capped with its own partial receipt and never
//! claims full delivery.

use crate::util::sha256_hex;

/// First line of every marked reduction.
pub const REDUCED_PREFIX: &str = "[orbyn reduced tool output:";
/// Most distinct error-marker lines kept from the omitted middle.
const MAX_ERROR_LINES: usize = 6;
/// Longest error-marker line kept, in characters.
const MAX_ERROR_LINE_CHARS: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReducedOutput {
    /// The exact replacement text, never longer than the requested budget.
    pub text: String,
    pub original_bytes: usize,
    pub delivered_bytes: usize,
    pub original_digest: String,
    pub truncated: bool,
    pub error_markers_kept: usize,
    /// False when the full original is not kept anywhere by Orbyn; the marker discloses it.
    pub original_retained: bool,
}

fn boundary_before(text: &str, at: usize) -> usize {
    let mut index = at.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn boundary_after(text: &str, at: usize) -> usize {
    let mut index = at.min(text.len());
    while index < text.len() && !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

fn truncate_to_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

fn truncate_to_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let end = boundary_before(text, max_bytes);
    text[..end].to_owned()
}

fn is_error_marker(line: &str) -> bool {
    let lower = line.to_lowercase();
    [
        "error",
        "failed",
        "failure",
        "panic",
        "exception",
        "traceback",
        "assertion",
        "fatal",
        "exit status",
        "exit code",
        "exited with",
        "err!",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn sanitize_link(link: Option<&str>) -> Option<String> {
    let link = link?.trim();
    if link.is_empty()
        || link.len() > 512
        || link
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
    {
        return None;
    }
    Some(link.to_owned())
}

/// Shorten the text to at most max_bytes bytes, preserving its beginning, its end and
/// error markers from the omitted middle. original_link names an authorized location
/// where the full original is retained; when absent the marker discloses that the
/// original is unavailable.
pub fn reduce(text: &str, max_bytes: usize, original_link: Option<&str>) -> ReducedOutput {
    let original_bytes = text.len();
    let original_digest = sha256_hex(text.as_bytes());
    if original_bytes <= max_bytes {
        return ReducedOutput {
            text: text.to_owned(),
            original_bytes,
            delivered_bytes: original_bytes,
            original_digest,
            truncated: false,
            error_markers_kept: 0,
            original_retained: true,
        };
    }
    let link = sanitize_link(original_link);
    let retained_note = match &link {
        Some(link) => format!("original retained at {link}"),
        None => "original unavailable (not retained)".to_owned(),
    };
    let header = format!(
        "{REDUCED_PREFIX} original {original_bytes} bytes; digest sha256:{original_digest}; {retained_note}; beginning, end and error markers preserved]\n"
    );
    let footer = format!(
        "\n[orbyn reduced tool output end: original {original_bytes} bytes sha256:{original_digest}; replaying the same output yields this same reduction]\n"
    );
    let original_retained = link.is_some();
    // A budget too small for even the markers falls back to a marked head cut.
    if max_bytes <= header.len() + footer.len() + 64 {
        let marker = format!(
            "{REDUCED_PREFIX} original {original_bytes} bytes; digest sha256:{original_digest}; {retained_note}]\n"
        );
        let room = max_bytes.saturating_sub(marker.len());
        let head = truncate_to_bytes(text, room);
        let mut shown = format!("{marker}{head}");
        if shown.len() > max_bytes {
            shown = truncate_to_bytes(&shown, max_bytes);
        }
        return ReducedOutput {
            delivered_bytes: shown.len(),
            text: shown,
            original_bytes,
            original_digest,
            truncated: true,
            error_markers_kept: 0,
            original_retained,
        };
    }

    let remaining = max_bytes - header.len() - footer.len();
    let head_budget = remaining * 2 / 5;
    let tail_budget = remaining * 2 / 5;
    let error_budget = remaining - head_budget - tail_budget;
    let head_end = boundary_before(text, head_budget);
    let tail_start = boundary_after(text, original_bytes.saturating_sub(tail_budget)).max(head_end);
    let head = &text[..head_end];
    let tail = &text[tail_start..];
    let middle = &text[head_end..tail_start];

    // Collect distinct error-marker lines from the omitted middle, bounded by the error
    // budget so the whole reduction stays within max_bytes.
    let mut error_lines: Vec<String> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for line in middle.lines() {
        if error_lines.len() >= MAX_ERROR_LINES {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || !is_error_marker(trimmed) {
            continue;
        }
        let line = truncate_to_chars(trimmed, MAX_ERROR_LINE_CHARS);
        if seen.insert(line.clone()) {
            error_lines.push(line);
        }
    }
    let mut error_block = String::new();
    let mut kept = 0usize;
    if !error_lines.is_empty() {
        let opening = "\n[... error markers kept from the omitted middle ...]\n";
        let closing = "\n[... omitted middle continues ...]\n";
        let fixed = opening.len() + closing.len();
        if fixed < error_budget {
            let mut lines = String::new();
            for line in &error_lines {
                let candidate = format!("{line}\n");
                if fixed + lines.len() + candidate.len() <= error_budget {
                    lines.push_str(&candidate);
                    kept += 1;
                }
            }
            if kept > 0 {
                error_block = format!("{opening}{lines}{closing}");
            }
        }
    }
    let mut shown = String::with_capacity(max_bytes);
    shown.push_str(&header);
    shown.push_str(head);
    shown.push_str(&error_block);
    shown.push_str(tail);
    shown.push_str(&footer);
    let delivered_bytes = shown.len();
    ReducedOutput {
        text: shown,
        original_bytes,
        delivered_bytes,
        original_digest,
        truncated: true,
        error_markers_kept: kept,
        original_retained,
    }
}

#[cfg(test)]
mod tests;
