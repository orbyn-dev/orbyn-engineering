//! Ownership-checked clipboard paste on macOS via `NSPasteboard` and `CGEvent` (`Cmd+V`).

use std::time::{Duration, Instant};

use objc2::msg_send;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

use super::ax::read_focused_element_value;
use super::input::{K_CG_EVENT_FLAG_MASK_COMMAND, key_name_to_keycode, post_key_event};
use crate::types::{
    ComputerError, NativeWindow, PASTE_RESTORE_REFUSED_MESSAGE, PasteOptions, PasteResult,
};

const ANSI_FALLBACK_KEYCODE_V: u16 = 9;
const PASTE_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Plain-text pasteboard types whose text can be written back as UTF-8 without losing content.
/// macOS reports both the modern UTI and the legacy alias for a plain string pasteboard.
const RESTORABLE_PLAIN_TEXT_TYPES: &[&str] = &[
    "public.utf8-plain-text",
    "public.utf16-plain-text",
    "public.utf16-external-plain-text",
    "NSStringPboardType",
];

fn pasteboard_type_names(pasteboard: &NSPasteboard) -> Vec<String> {
    let Some(types) = pasteboard.types() else {
        return Vec::new();
    };
    (0..types.count())
        .map(|index| types.objectAtIndex(index).to_string())
        .collect()
}

fn pasteboard_item_count(pasteboard: &NSPasteboard) -> usize {
    // SAFETY: `pasteboardItems` returns an autoreleased array inspected synchronously
    // inside the caller's autorelease pool and while the pasteboard is unchanged.
    let entries: *mut objc2::runtime::AnyObject = unsafe { msg_send![pasteboard, pasteboardItems] };
    if entries.is_null() {
        0
    } else {
        // SAFETY: `entries` is a non-null NSArray of NSPasteboardItem.
        unsafe { msg_send![entries, count] }
    }
}

/// A clipboard can be restored only when it is empty, or holds one plain-text item with only
/// text aliases (macOS reports both a UTI and the legacy `NSStringPboardType` for plain text).
/// Rich, file, or private formats are refused rather than lossily overwritten with plain text.
fn restore_formats_are_safe(types: &[String], item_count: usize, has_text: bool) -> bool {
    if !has_text {
        return types.is_empty() && item_count == 0;
    }
    item_count == 1
        && !types.is_empty()
        && types
            .iter()
            .all(|name| RESTORABLE_PLAIN_TEXT_TYPES.contains(&name.as_str()))
}

/// Safely pastes `text` into the active window using `Cmd+V`, verifying consumption without
/// blind retries and restoring the previous clipboard only if `changeCount` still matches.
pub fn safe_paste(
    window: &NativeWindow,
    text: &str,
    options: &PasteOptions,
) -> Result<PasteResult, ComputerError> {
    autoreleasepool(|_| {
        let pasteboard = NSPasteboard::generalPasteboard();
        // SAFETY: `NSPasteboardTypeString` is a static Cocoa constant string.
        let string_type = unsafe { NSPasteboardTypeString };
        let initial_count = pasteboard.changeCount();
        let previous = pasteboard.stringForType(string_type).map(|s| s.to_string());
        if options.restore_clipboard {
            let formats = pasteboard_type_names(&pasteboard);
            let items = pasteboard_item_count(&pasteboard);
            if !restore_formats_are_safe(&formats, items, previous.is_some())
                || pasteboard.changeCount() != initial_count
            {
                return Err(ComputerError::ClipboardError(
                    PASTE_RESTORE_REFUSED_MESSAGE.into(),
                ));
            }
        }

        let restore = || {
            pasteboard.clearContents();
            match &previous {
                Some(prev) => pasteboard.setString_forType(&NSString::from_str(prev), string_type),
                None => true,
            }
        };
        let cleared = pasteboard.clearContents();
        let ns_text = NSString::from_str(text);
        if !pasteboard.setString_forType(&ns_text, string_type) {
            if options.restore_clipboard && pasteboard.changeCount() == cleared {
                restore();
            }
            return Err(ComputerError::ClipboardError(
                "failed to write string to NSPasteboard".to_string(),
            ));
        }
        let written_count = pasteboard.changeCount();

        let before_value = read_focused_element_value(window.pid);

        let keycode_v = key_name_to_keycode("v").unwrap_or(ANSI_FALLBACK_KEYCODE_V);
        let dispatch = post_key_event(keycode_v, true, K_CG_EVENT_FLAG_MASK_COMMAND)
            .and_then(|()| post_key_event(keycode_v, false, K_CG_EVENT_FLAG_MASK_COMMAND));
        if let Err(error) = dispatch {
            if options.restore_clipboard && pasteboard.changeCount() == written_count {
                restore();
            }
            return Err(error);
        }

        let deadline = Instant::now() + Duration::from_millis(options.paste_read_timeout_ms);
        let mut consumed = false;
        let mut reason = String::new();

        loop {
            if pasteboard.changeCount() != written_count {
                consumed = true;
                break;
            }
            if let Some(after) = read_focused_element_value(window.pid)
                && before_value.as_deref() != Some(after.as_str())
            {
                consumed = true;
                break;
            }
            if Instant::now() >= deadline {
                reason = if before_value.is_none() {
                    "AX focused value unavailable or secure; paste consumption unverified"
                        .to_string()
                } else {
                    format!(
                        "focused element value did not change within {}ms",
                        options.paste_read_timeout_ms
                    )
                };
                break;
            }
            std::thread::sleep(PASTE_POLL_INTERVAL);
        }

        let restored = if options.restore_clipboard && pasteboard.changeCount() == written_count {
            restore()
        } else {
            false
        };

        if consumed {
            Ok(PasteResult::Consumed { restored })
        } else {
            Ok(PasteResult::PasteNotConsumed { restored, reason })
        }
    })
}

#[cfg(test)]
#[path = "paste_tests.rs"]
mod paste_tests;
