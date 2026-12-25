//! Validation for user-configured Streaming Voice keyboard shortcuts.

pub(in crate::plugins) fn validate_voice_hotkey(hotkey: &str) -> std::result::Result<(), String> {
    let trimmed = hotkey.trim();
    if trimmed.is_empty() {
        return Err("Voice hotkey must not be empty.".into());
    }
    let mut has_modifier = false;
    let mut has_key = false;
    for raw in trimmed.split('+') {
        let part = raw.trim();
        if part.is_empty() {
            return Err(
                "Voice shortcut must use modifiers and one key, like Option+Shift+Space.".into(),
            );
        }
        let lower = part.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "option"
                | "alt"
                | "cmd"
                | "command"
                | "meta"
                | "super"
                | "ctrl"
                | "control"
                | "shift"
                | "mod"
        ) {
            has_modifier = true;
            continue;
        }
        if is_voice_hotkey_key(&lower) {
            if has_key {
                return Err(
                    "Voice shortcut must have exactly one key, like Option+Shift+Space.".into(),
                );
            }
            has_key = true;
            continue;
        }
        return Err(format!(
            "Voice shortcut key '{part}' is not supported. Use a letter, number, Space, Enter, Escape, or F1-F24."
        ));
    }
    if !has_key {
        return Err("Voice shortcut must include a key, like Option+Shift+Space.".into());
    }
    if !has_modifier {
        return Err(
            "Voice shortcut must include a modifier such as Option, Command, or Control.".into(),
        );
    }
    Ok(())
}

fn is_voice_hotkey_key(part: &str) -> bool {
    if part.len() == 1 {
        return part.as_bytes()[0].is_ascii_alphanumeric();
    }
    if let Some(rest) = part.strip_prefix('f') {
        let Ok(number) = rest.parse::<u8>() else {
            return false;
        };
        return rest == number.to_string() && (1..=24).contains(&number);
    }
    matches!(
        part,
        "space"
            | "esc"
            | "escape"
            | "enter"
            | "tab"
            | "backspace"
            | "delete"
            | "insert"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "arrowup"
            | "arrowdown"
            | "arrowleft"
            | "arrowright"
    )
}
