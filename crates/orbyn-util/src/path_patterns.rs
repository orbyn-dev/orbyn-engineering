//! Path normalization, prefix extraction, and `{name}` route-pattern matching shared by
//! account, crew, and redaction route-change detectors.

fn segments(path: &str) -> Vec<&str> {
    path.split('/').filter(|part| !part.is_empty()).collect()
}

/// `text` with the percent-encoding of letters, digits and `-._~` undone.
fn decode_unreserved(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let pair = (bytes[at] == b'%' && at + 2 < bytes.len())
            .then(|| std::str::from_utf8(&bytes[at + 1..at + 3]).ok())
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            .filter(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
            });
        match pair {
            Some(byte) => {
                decoded.push(byte);
                at += 3;
            }
            None => {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// The path as the account routes would read it: lowercase, no query or fragment, no `.` or `..`
/// segment, no repeated slash, and the percent-encoding of letters, digits and `-._~` undone, so
/// `%61ccount` is `account`.
pub fn normalize(path: &str) -> String {
    let end = path.find(['?', '#']).unwrap_or(path.len());
    let lower = decode_unreserved(&path[..end]).to_lowercase();
    let mut kept: Vec<&str> = Vec::new();
    for part in lower.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                kept.pop();
            }
            other => kept.push(other),
        }
    }
    format!("/{}", kept.join("/"))
}

/// Each occurrence of `prefix` (lowercase, such as `/api/account`) in `text`, up to the end of its path, found
/// the way `normalize` reads a path: percent-encoded letters undone, case ignored.
pub fn paths_with_prefix(text: &str, prefix: &str) -> Vec<String> {
    let text = &decode_unreserved(text);
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = lower[from..].find(prefix) {
        let start = from + at;
        let rest = &text[start..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ')' | ',' | ';'))
            .unwrap_or(rest.len());
        found.push(rest[..end].to_owned());
        from = start + prefix.len();
    }
    found
}

/// A `{name}` segment of a route pattern matches any one segment of a path. The crew and redaction route lists are
/// checked through this matcher too, and the protocol spells the same parameter `{id}` there and `{thread_id}` in the
/// route table, so the placeholder is the segment's shape, not its name.
pub fn pattern_matches(pattern: &str, path: &str) -> bool {
    let (pattern, path) = (segments(pattern), segments(path));
    pattern.len() == path.len()
        && pattern
            .iter()
            .zip(&path)
            // A `{name}` segment is a placeholder: the route table spells the same parameter `{id}` and `{thread_id}`.
            .all(|(want, got)| (want.starts_with('{') && want.ends_with('}')) || want == got)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_case_dots_slashes_and_unreserved_percent_encoding() {
        assert_eq!(
            normalize("/API/x/../%73ettings//./secrets?q=1#frag"),
            "/api/settings/secrets"
        );
    }

    #[test]
    fn extracts_prefixed_paths_across_encoding_and_delimiters() {
        assert_eq!(
            paths_with_prefix(
                "curl -X POST http://127.0.0.1:9/api/%61ccount/sign-out -d '{}'",
                "/api/account"
            ),
            vec!["/api/account/sign-out"]
        );
    }

    #[test]
    fn matches_any_named_placeholder_segment() {
        assert!(pattern_matches(
            "/api/crew/lead/{thread_id}/close",
            "/api/crew/lead/thread-1/close"
        ));
        assert!(!pattern_matches("{thread_id}", "thread-1/extra"));
    }
}
