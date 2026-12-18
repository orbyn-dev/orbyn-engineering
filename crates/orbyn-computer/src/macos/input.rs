//! macOS pointer, keyboard, window activation, and ownership-checked clipboard paste via
//! CoreGraphics (`CGEvent`) and AppKit (`NSRunningApplication`, `NSPasteboard`).

use std::time::{Duration, Instant};

use objc2::rc::{Retained, autoreleasepool};
use objc2::{ClassType, msg_send};
use objc2_app_kit::{
    NSApplicationActivationOptions, NSPasteboard, NSPasteboardTypeString, NSRunningApplication,
};
use objc2_foundation::NSString;

use super::ax::{raise_window_ax, read_focused_element_value};
use super::cf::{CFTypeRef, CGPoint, Cf};
use crate::normalize::denormalize_point;
use crate::types::{
    ComputerError, KeyAction, KeyModifier, NativeWindow, PASTE_RESTORE_REFUSED_MESSAGE,
    PasteOptions, PasteResult, PointerAction, PointerButton,
};

const K_CG_HID_EVENT_TAP: u32 = 0;
const K_CG_MOUSE_EVENT_CLICK_STATE: u32 = 1;
const K_CG_SCROLL_EVENT_UNIT_PIXEL: u32 = 0;

const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
const K_CG_EVENT_LEFT_MOUSE_UP: u32 = 2;
const K_CG_EVENT_RIGHT_MOUSE_DOWN: u32 = 3;
const K_CG_EVENT_RIGHT_MOUSE_UP: u32 = 4;
const K_CG_EVENT_MOUSE_MOVED: u32 = 5;
const K_CG_EVENT_LEFT_MOUSE_DRAGGED: u32 = 6;
const K_CG_EVENT_RIGHT_MOUSE_DRAGGED: u32 = 7;
const K_CG_EVENT_OTHER_MOUSE_DOWN: u32 = 25;
const K_CG_EVENT_OTHER_MOUSE_UP: u32 = 26;
const K_CG_EVENT_OTHER_MOUSE_DRAGGED: u32 = 27;

const K_CG_MOUSE_BUTTON_LEFT: u32 = 0;
const K_CG_MOUSE_BUTTON_RIGHT: u32 = 1;
const K_CG_MOUSE_BUTTON_CENTER: u32 = 2;

pub const K_CG_EVENT_FLAG_MASK_SHIFT: u64 = 0x0002_0000;
pub const K_CG_EVENT_FLAG_MASK_CONTROL: u64 = 0x0004_0000;
pub const K_CG_EVENT_FLAG_MASK_ALTERNATE: u64 = 0x0008_0000;
pub const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x0010_0000;

const KEYCODE_V: u16 = 9;
const MAX_UNICODE_CHUNK_UTF16: usize = 20;
const PASTE_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Plain-text pasteboard types whose text can be written back as UTF-8 without losing content.
/// macOS reports both the modern UTI and the legacy alias for a plain string pasteboard.
const RESTORABLE_PLAIN_TEXT_TYPES: &[&str] = &[
    "public.utf8-plain-text",
    "public.utf16-plain-text",
    "public.utf16-external-plain-text",
    "NSStringPboardType",
];

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreateMouseEvent(
        source: CFTypeRef,
        mouse_type: u32,
        mouse_cursor_position: CGPoint,
        mouse_button: u32,
    ) -> CFTypeRef;
    fn CGEventCreateScrollWheelEvent2(
        source: CFTypeRef,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> CFTypeRef;
    fn CGEventCreateKeyboardEvent(source: CFTypeRef, virtual_key: u16, key_down: bool)
    -> CFTypeRef;
    fn CGEventKeyboardSetUnicodeString(
        event: CFTypeRef,
        string_length: usize,
        unicode_string: *const u16,
    );
    fn CGEventSetFlags(event: CFTypeRef, flags: u64);
    fn CGEventSetIntegerValueField(event: CFTypeRef, field: u32, value: i64);
    fn CGEventPost(tap: u32, event: CFTypeRef);
}

fn button_codes(button: PointerButton) -> (u32, u32, u32, u32) {
    match button {
        PointerButton::Left => (
            K_CG_EVENT_LEFT_MOUSE_DOWN,
            K_CG_EVENT_LEFT_MOUSE_UP,
            K_CG_EVENT_LEFT_MOUSE_DRAGGED,
            K_CG_MOUSE_BUTTON_LEFT,
        ),
        PointerButton::Right => (
            K_CG_EVENT_RIGHT_MOUSE_DOWN,
            K_CG_EVENT_RIGHT_MOUSE_UP,
            K_CG_EVENT_RIGHT_MOUSE_DRAGGED,
            K_CG_MOUSE_BUTTON_RIGHT,
        ),
        PointerButton::Middle => (
            K_CG_EVENT_OTHER_MOUSE_DOWN,
            K_CG_EVENT_OTHER_MOUSE_UP,
            K_CG_EVENT_OTHER_MOUSE_DRAGGED,
            K_CG_MOUSE_BUTTON_CENTER,
        ),
    }
}

fn post_mouse_event(
    event_type: u32,
    point: CGPoint,
    button: u32,
    click_state: Option<i64>,
) -> Result<(), ComputerError> {
    // SAFETY: `CGEventCreateMouseEvent` returns a new +1 `CGEventRef` or null.
    let event =
        Cf::owned(unsafe { CGEventCreateMouseEvent(std::ptr::null(), event_type, point, button) })
            .ok_or_else(|| {
                ComputerError::PlatformError("failed to create CGEvent mouse event".into())
            })?;

    if let Some(clicks) = click_state {
        // SAFETY: `event` is a live `CGEventRef`.
        unsafe {
            CGEventSetIntegerValueField(event.as_ptr(), K_CG_MOUSE_EVENT_CLICK_STATE, clicks);
        }
    }
    // SAFETY: `event` is a live `CGEventRef` posted to the HID event tap.
    unsafe {
        CGEventPost(K_CG_HID_EVENT_TAP, event.as_ptr());
    }
    Ok(())
}

/// Executes a normalized `0..=1000` pointer action against `window`.
pub fn perform_pointer(window: &NativeWindow, action: &PointerAction) -> Result<(), ComputerError> {
    match *action {
        PointerAction::Move { x, y } => {
            let (sx, sy) = denormalize_point(x, y, window.bounds)?;
            post_mouse_event(
                K_CG_EVENT_MOUSE_MOVED,
                CGPoint { x: sx, y: sy },
                K_CG_MOUSE_BUTTON_LEFT,
                None,
            )
        }
        PointerAction::Click {
            x,
            y,
            button,
            click_count,
        } => {
            let (sx, sy) = denormalize_point(x, y, window.bounds)?;
            let pt = CGPoint { x: sx, y: sy };
            let (down, up, _, btn) = button_codes(button);
            let clicks = click_count.max(1);
            for n in 1..=clicks {
                let state = Some(i64::from(n));
                post_mouse_event(down, pt, btn, state)?;
                post_mouse_event(up, pt, btn, state)?;
            }
            Ok(())
        }
        PointerAction::Down { x, y, button } => {
            let (sx, sy) = denormalize_point(x, y, window.bounds)?;
            let (down, _, _, btn) = button_codes(button);
            post_mouse_event(down, CGPoint { x: sx, y: sy }, btn, Some(1))
        }
        PointerAction::Up { x, y, button } => {
            let (sx, sy) = denormalize_point(x, y, window.bounds)?;
            let (_, up, _, btn) = button_codes(button);
            post_mouse_event(up, CGPoint { x: sx, y: sy }, btn, Some(1))
        }
        PointerAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
            button,
        } => {
            let (fx, fy) = denormalize_point(from_x, from_y, window.bounds)?;
            let (tx, ty) = denormalize_point(to_x, to_y, window.bounds)?;
            let (down, up, dragged, btn) = button_codes(button);
            post_mouse_event(down, CGPoint { x: fx, y: fy }, btn, Some(1))?;
            const STEPS: usize = 4;
            for step in 1..=STEPS {
                let t = step as f64 / STEPS as f64;
                let pt = CGPoint {
                    x: fx + (tx - fx) * t,
                    y: fy + (ty - fy) * t,
                };
                post_mouse_event(dragged, pt, btn, None)?;
            }
            post_mouse_event(up, CGPoint { x: tx, y: ty }, btn, Some(1))
        }
        PointerAction::Scroll {
            x,
            y,
            delta_x,
            delta_y,
        } => {
            let (sx, sy) = denormalize_point(x, y, window.bounds)?;
            if !delta_x.is_finite() || !delta_y.is_finite() {
                return Err(ComputerError::InvalidCoordinates(
                    "scroll deltas must be finite".to_string(),
                ));
            }
            post_mouse_event(
                K_CG_EVENT_MOUSE_MOVED,
                CGPoint { x: sx, y: sy },
                K_CG_MOUSE_BUTTON_LEFT,
                None,
            )?;
            let dy = delta_y
                .round()
                .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
            let dx = delta_x
                .round()
                .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
            // SAFETY: `CGEventCreateScrollWheelEvent2` is non-variadic and returns a new +1 `CGEventRef` or null.
            let event = Cf::owned(unsafe {
                CGEventCreateScrollWheelEvent2(
                    std::ptr::null(),
                    K_CG_SCROLL_EVENT_UNIT_PIXEL,
                    2,
                    dy,
                    dx,
                    0,
                )
            })
            .ok_or_else(|| {
                ComputerError::PlatformError("failed to create CGEvent scroll event".into())
            })?;
            // SAFETY: `event` is a live `CGEventRef`.
            unsafe {
                CGEventPost(K_CG_HID_EVENT_TAP, event.as_ptr());
            }
            Ok(())
        }
    }
}

/// Converts a slice of [`KeyModifier`] values into macOS `CGEventFlags`.
pub fn modifiers_to_flags(modifiers: &[KeyModifier]) -> u64 {
    let mut flags = 0_u64;
    for m in modifiers {
        flags |= match m {
            KeyModifier::Shift => K_CG_EVENT_FLAG_MASK_SHIFT,
            KeyModifier::Control => K_CG_EVENT_FLAG_MASK_CONTROL,
            KeyModifier::Alt => K_CG_EVENT_FLAG_MASK_ALTERNATE,
            KeyModifier::Meta => K_CG_EVENT_FLAG_MASK_COMMAND,
        };
    }
    flags
}

/// Maps a key name (case-insensitive) to a macOS ANSI virtual keycode.
pub fn key_name_to_keycode(key: &str) -> Option<u16> {
    match key.to_ascii_lowercase().as_str() {
        "a" => Some(0),
        "s" => Some(1),
        "d" => Some(2),
        "f" => Some(3),
        "h" => Some(4),
        "g" => Some(5),
        "z" => Some(6),
        "x" => Some(7),
        "c" => Some(8),
        "v" => Some(9),
        "b" => Some(11),
        "q" => Some(12),
        "w" => Some(13),
        "e" => Some(14),
        "r" => Some(15),
        "y" => Some(16),
        "t" => Some(17),
        "1" => Some(18),
        "2" => Some(19),
        "3" => Some(20),
        "4" => Some(21),
        "6" => Some(22),
        "5" => Some(23),
        "=" | "equal" => Some(24),
        "9" => Some(25),
        "7" => Some(26),
        "-" | "minus" => Some(27),
        "8" => Some(28),
        "0" => Some(29),
        "]" | "bracketright" => Some(30),
        "o" => Some(31),
        "u" => Some(32),
        "[" | "bracketleft" => Some(33),
        "i" => Some(34),
        "p" => Some(35),
        "return" | "enter" => Some(36),
        "l" => Some(37),
        "j" => Some(38),
        "'" | "quote" => Some(39),
        "k" => Some(40),
        ";" | "semicolon" => Some(41),
        "\\" | "backslash" => Some(42),
        "," | "comma" => Some(43),
        "/" | "slash" => Some(44),
        "n" => Some(45),
        "m" => Some(46),
        "." | "period" => Some(47),
        "tab" => Some(48),
        " " | "space" => Some(49),
        "`" | "backquote" | "grave" => Some(50),
        "backspace" | "delete" => Some(51),
        "escape" | "esc" => Some(53),
        "f1" => Some(122),
        "f2" => Some(120),
        "f3" => Some(99),
        "f4" => Some(118),
        "f5" => Some(96),
        "f6" => Some(97),
        "f7" => Some(98),
        "f8" => Some(100),
        "f9" => Some(101),
        "f10" => Some(109),
        "f11" => Some(103),
        "f12" => Some(111),
        "home" => Some(115),
        "pageup" => Some(116),
        "forwarddelete" => Some(117),
        "end" => Some(119),
        "pagedown" => Some(121),
        "left" | "arrowleft" => Some(123),
        "right" | "arrowright" => Some(124),
        "down" | "arrowdown" => Some(125),
        "up" | "arrowup" => Some(126),
        _ => None,
    }
}

fn post_key_event(keycode: u16, key_down: bool, flags: u64) -> Result<(), ComputerError> {
    // SAFETY: `CGEventCreateKeyboardEvent` returns a new +1 `CGEventRef` or null.
    let event =
        Cf::owned(unsafe { CGEventCreateKeyboardEvent(std::ptr::null(), keycode, key_down) })
            .ok_or_else(|| {
                ComputerError::PlatformError("failed to create CGEvent keyboard event".into())
            })?;
    if flags != 0 {
        // SAFETY: `event` is a live `CGEventRef`.
        unsafe {
            CGEventSetFlags(event.as_ptr(), flags);
        }
    }
    // SAFETY: `event` is a live `CGEventRef`.
    unsafe {
        CGEventPost(K_CG_HID_EVENT_TAP, event.as_ptr());
    }
    Ok(())
}

/// Executes a keyboard action via CoreGraphics `CGEvent`.
pub fn perform_key(action: &KeyAction) -> Result<(), ComputerError> {
    match action {
        KeyAction::Press { key, modifiers } => {
            let code = key_name_to_keycode(key)
                .ok_or_else(|| ComputerError::InvalidInput(format!("unknown key: {key}")))?;
            let flags = modifiers_to_flags(modifiers);
            post_key_event(code, true, flags)?;
            post_key_event(code, false, flags)
        }
        KeyAction::Down { key, modifiers } => {
            let code = key_name_to_keycode(key)
                .ok_or_else(|| ComputerError::InvalidInput(format!("unknown key: {key}")))?;
            post_key_event(code, true, modifiers_to_flags(modifiers))
        }
        KeyAction::Up { key, modifiers } => {
            let code = key_name_to_keycode(key)
                .ok_or_else(|| ComputerError::InvalidInput(format!("unknown key: {key}")))?;
            post_key_event(code, false, modifiers_to_flags(modifiers))
        }
        KeyAction::TypeText { text } => {
            let utf16: Vec<u16> = text.encode_utf16().collect();
            for chunk in utf16.chunks(MAX_UNICODE_CHUNK_UTF16) {
                for key_down in [true, false] {
                    // SAFETY: `CGEventCreateKeyboardEvent` returns a new +1 `CGEventRef` or null.
                    let event = Cf::owned(unsafe {
                        CGEventCreateKeyboardEvent(std::ptr::null(), 0, key_down)
                    })
                    .ok_or_else(|| {
                        ComputerError::PlatformError("failed to create unicode key event".into())
                    })?;
                    // SAFETY: `event` is live and `chunk` is a valid UTF-16 slice of length `chunk.len()`.
                    unsafe {
                        CGEventKeyboardSetUnicodeString(
                            event.as_ptr(),
                            chunk.len(),
                            chunk.as_ptr(),
                        );
                        CGEventPost(K_CG_HID_EVENT_TAP, event.as_ptr());
                    }
                }
            }
            Ok(())
        }
    }
}

/// Brings `window`'s owning application to the foreground and raises `window` via AX if permitted.
pub fn activate_window(window: &NativeWindow) -> Result<(), ComputerError> {
    autoreleasepool(|_| {
        let pid = i32::try_from(window.pid)
            .map_err(|_| ComputerError::InvalidInput(format!("invalid pid {}", window.pid)))?;
        // SAFETY: `NSRunningApplication` responds to `+runningApplicationWithProcessIdentifier:`.
        let app: Option<Retained<NSRunningApplication>> = unsafe {
            msg_send![NSRunningApplication::class(), runningApplicationWithProcessIdentifier: pid]
        };
        let app = app.ok_or(ComputerError::WindowNotFound(window.id))?;
        #[allow(deprecated)]
        let activated = app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
        if !activated {
            return Err(ComputerError::PlatformError(format!(
                "failed to activate application pid {}",
                window.pid
            )));
        }
        let _ = raise_window_ax(window.pid, window.id);
        Ok(())
    })
}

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

        let dispatch = post_key_event(KEYCODE_V, true, K_CG_EVENT_FLAG_MASK_COMMAND)
            .and_then(|()| post_key_event(KEYCODE_V, false, K_CG_EVENT_FLAG_MASK_COMMAND));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycode_mapping_covers_common_keys_and_rejects_unknown() {
        assert_eq!(key_name_to_keycode("a"), Some(0));
        assert_eq!(key_name_to_keycode("A"), Some(0));
        assert_eq!(key_name_to_keycode("v"), Some(9));
        assert_eq!(key_name_to_keycode("Return"), Some(36));
        assert_eq!(key_name_to_keycode("enter"), Some(36));
        assert_eq!(key_name_to_keycode("Tab"), Some(48));
        assert_eq!(key_name_to_keycode("escape"), Some(53));
        assert_eq!(key_name_to_keycode("ArrowLeft"), Some(123));
        assert_eq!(key_name_to_keycode("F1"), Some(122));
        assert_eq!(key_name_to_keycode("nonexistent_key_xyz"), None);
    }

    #[test]
    fn modifier_flags_combine_correctly() {
        assert_eq!(modifiers_to_flags(&[]), 0);
        assert_eq!(
            modifiers_to_flags(&[KeyModifier::Meta]),
            K_CG_EVENT_FLAG_MASK_COMMAND
        );
        assert_eq!(
            modifiers_to_flags(&[KeyModifier::Shift, KeyModifier::Control, KeyModifier::Alt]),
            K_CG_EVENT_FLAG_MASK_SHIFT
                | K_CG_EVENT_FLAG_MASK_CONTROL
                | K_CG_EVENT_FLAG_MASK_ALTERNATE
        );
    }
}
