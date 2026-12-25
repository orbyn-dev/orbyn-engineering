//! Result helpers for the per-run MCP server: the reply cap, the marked long-output
//! reduction and the small JSON answers Claude's permission and question calls parse.

use serde_json::{Value, json};

use crate::tools::output_reduction::reduce;

/// The largest reply a tool sends back, in bytes.
pub(crate) const MAX_RESULT_BYTES: usize = 256 * 1024;

pub(super) fn allow_json(input: &Value) -> String {
    json!({ "behavior": "allow", "updatedInput": input }).to_string()
}

pub(super) fn deny_json(message: &str) -> String {
    json!({ "behavior": "deny", "message": message }).to_string()
}

/// Keeps a reply under the limit, on a character boundary, and says so.
pub(crate) fn capped(text: &str) -> std::borrow::Cow<'_, str> {
    if text.len() <= MAX_RESULT_BYTES {
        return text.into();
    }
    let mut end = MAX_RESULT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[cut off at {MAX_RESULT_BYTES} bytes]", &text[..end]).into()
}

pub(super) fn text_result(text: &str, is_error: bool) -> Value {
    if text.len() > MAX_RESULT_BYTES {
        // Where Orbyn controls tool output, shorten a long diagnostic before broader
        // compaction with a marked reduction that keeps the beginning, end and error
        // markers. Replaying the same output produces the same reduction.
        let reduced = reduce(text, MAX_RESULT_BYTES, None);
        return text_result_exact(&reduced.text, is_error);
    }
    text_result_exact(text, is_error)
}

/// A result whose text is already the exact delivered string (for example a skill
/// response the service capped and receipted itself). Never caps a second time.
pub(super) fn text_result_exact(text: &str, is_error: bool) -> Value {
    let mut result = json!({ "content": [{ "type": "text", "text": text }] });
    if is_error {
        result["isError"] = json!(true);
    }
    result
}

/// Returns a structured MCP result containing a capped/reduced text block
/// followed by a real MCP image content block (never truncating the base64 image).
pub(super) fn text_and_image_result(text: &str, data: &str, mime_type: &str) -> Value {
    let reduced_text: std::borrow::Cow<'_, str> = if text.len() > MAX_RESULT_BYTES {
        reduce(text, MAX_RESULT_BYTES, None).text.into()
    } else {
        text.into()
    };
    json!({
        "content": [
            { "type": "text", "text": reduced_text },
            { "type": "image", "data": data, "mimeType": mime_type },
        ]
    })
}
