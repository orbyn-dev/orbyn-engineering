//! OS hostname lookup and text sanitization for local device display names.

const MAX_DEVICE_NAME_LEN: usize = 128;

/// Trims, strips control characters, truncates to `max_chars` Unicode scalar values,
/// and falls back to `fallback` if empty.
pub fn sanitize_text(raw: &str, max_chars: usize, fallback: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(unix)]
fn host_name() -> Option<String> {
    let mut buf = [0u8; 512];
    // SAFETY: `buf` is valid for writes up to `buf.len()` bytes.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc == 0 {
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let name = String::from_utf8_lossy(&buf[..len]).into_owned();
        if !name.is_empty() {
            return Some(name);
        }
    }
    std::env::var("HOSTNAME").ok()
}

#[cfg(not(unix))]
fn host_name() -> Option<String> {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
}

/// Returns the local machine's display name from the OS hostname without leaking paths.
pub fn local_device_name() -> String {
    let raw = host_name().unwrap_or_default();
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\')
        .collect();
    sanitize_text(&cleaned, MAX_DEVICE_NAME_LEN, "Orbyn device")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_name_is_non_empty_and_clean() {
        let name = local_device_name();
        assert!(!name.trim().is_empty());
        assert!(!name.chars().any(char::is_control));
        assert!(!name.contains('/'));
        assert!(!name.contains('\\'));
    }

    #[test]
    fn sanitize_text_strips_control_chars_and_falls_back() {
        assert_eq!(sanitize_text("  \n\t  ", 16, "fallback"), "fallback");
        assert_eq!(sanitize_text(" ab\x07cd ", 3, "fallback"), "abc");
    }
}
