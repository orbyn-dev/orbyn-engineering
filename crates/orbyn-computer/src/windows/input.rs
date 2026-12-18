#![cfg(windows)]

use std::mem::size_of;
use std::time::{Duration, Instant};

mod clipboard;

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_0, VK_A, VK_BACK, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU,
    VK_NEXT, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_COMMA,
    VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE,
    VK_TAB, VK_UP, VK_V,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, IsIconic, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_RESTORE, SetForegroundWindow, ShowWindow, WHEEL_DELTA,
};

use crate::normalize::denormalize_point;
use crate::types::{
    ComputerError, KeyAction, KeyModifier, NativeWindow, PasteOptions, PasteResult, PointerAction,
    PointerButton,
};

use super::apps::hwnd_from_u64;
use super::uia;

const PASTE_POLL_INTERVAL_MS: u64 = 25;

const ABS_VIRTUAL: MOUSE_EVENT_FLAGS = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;

pub(crate) fn perform_pointer(
    window: &NativeWindow,
    action: &PointerAction,
) -> Result<(), ComputerError> {
    match *action {
        PointerAction::Move { x, y } => {
            let (dx, dy) = normalized_to_virtual_desktop(window, x, y)?;
            send_inputs(&[abs_mouse(dx, dy, MOUSEEVENTF_MOVE)])
        }
        PointerAction::Click {
            x,
            y,
            button,
            click_count,
        } => {
            let (dx, dy) = normalized_to_virtual_desktop(window, x, y)?;
            let (down, up) = button_flags(button);
            let clicks = click_count.max(1);
            let mut inputs = Vec::with_capacity(1 + usize::from(clicks) * 2);
            inputs.push(abs_mouse(dx, dy, MOUSEEVENTF_MOVE));
            for _ in 0..clicks {
                inputs.push(abs_mouse(dx, dy, down));
                inputs.push(abs_mouse(dx, dy, up));
            }
            send_inputs(&inputs)
        }
        PointerAction::Down { x, y, button } => {
            let (dx, dy) = normalized_to_virtual_desktop(window, x, y)?;
            let (down, _) = button_flags(button);
            send_inputs(&[abs_mouse(dx, dy, MOUSEEVENTF_MOVE), abs_mouse(dx, dy, down)])
        }
        PointerAction::Up { x, y, button } => {
            let (dx, dy) = normalized_to_virtual_desktop(window, x, y)?;
            let (_, up) = button_flags(button);
            send_inputs(&[abs_mouse(dx, dy, MOUSEEVENTF_MOVE), abs_mouse(dx, dy, up)])
        }
        PointerAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
            button,
        } => {
            let (fx, fy) = normalized_to_virtual_desktop(window, from_x, from_y)?;
            let (tx, ty) = normalized_to_virtual_desktop(window, to_x, to_y)?;
            let (down, up) = button_flags(button);
            send_inputs(&[
                abs_mouse(fx, fy, MOUSEEVENTF_MOVE),
                abs_mouse(fx, fy, down),
                abs_mouse(tx, ty, MOUSEEVENTF_MOVE),
                abs_mouse(tx, ty, up),
            ])
        }
        PointerAction::Scroll {
            x,
            y,
            delta_x,
            delta_y,
        } => {
            if !delta_x.is_finite() || !delta_y.is_finite() {
                return Err(ComputerError::InvalidInput(
                    "scroll deltas must be finite".to_string(),
                ));
            }
            let (dx, dy) = normalized_to_virtual_desktop(window, x, y)?;
            let mut inputs = vec![abs_mouse(dx, dy, MOUSEEVENTF_MOVE)];
            if delta_y != 0.0 {
                let amount = (delta_y * f64::from(WHEEL_DELTA)).round() as i32;
                inputs.push(mouse_input(0, 0, amount as u32, MOUSEEVENTF_WHEEL));
            }
            if delta_x != 0.0 {
                let amount = (delta_x * f64::from(WHEEL_DELTA)).round() as i32;
                inputs.push(mouse_input(0, 0, amount as u32, MOUSEEVENTF_HWHEEL));
            }
            send_inputs(&inputs)
        }
    }
}

pub(crate) fn perform_key(window: &NativeWindow, action: &KeyAction) -> Result<(), ComputerError> {
    match action {
        KeyAction::Press { key, modifiers } => {
            let vk = key_name_to_vk(key)?;
            let mod_vks: Vec<VIRTUAL_KEY> = modifiers.iter().map(|m| modifier_to_vk(*m)).collect();
            let mut inputs = Vec::with_capacity(mod_vks.len() * 2 + 2);
            for &m in &mod_vks {
                inputs.push(vk_input(m, 0));
            }
            inputs.push(vk_input(vk, 0));
            inputs.push(vk_input(vk, KEYEVENTF_KEYUP));
            for &m in mod_vks.iter().rev() {
                inputs.push(vk_input(m, KEYEVENTF_KEYUP));
            }
            send_to_foreground(window, &inputs)
        }
        KeyAction::Down { key, modifiers } => {
            let vk = key_name_to_vk(key)?;
            let mut inputs = Vec::with_capacity(modifiers.len() + 1);
            for &m in modifiers {
                inputs.push(vk_input(modifier_to_vk(m), 0));
            }
            inputs.push(vk_input(vk, 0));
            send_to_foreground(window, &inputs)
        }
        KeyAction::Up { key, modifiers } => {
            let vk = key_name_to_vk(key)?;
            let mut inputs = Vec::with_capacity(modifiers.len() + 1);
            inputs.push(vk_input(vk, KEYEVENTF_KEYUP));
            for &m in modifiers.iter().rev() {
                inputs.push(vk_input(modifier_to_vk(m), KEYEVENTF_KEYUP));
            }
            send_to_foreground(window, &inputs)
        }
        KeyAction::TypeText { text } => {
            if text.is_empty() {
                return Ok(());
            }
            let units: Vec<u16> = text.encode_utf16().collect();
            let mut inputs = Vec::with_capacity(units.len() * 2);
            for unit in units {
                inputs.push(unicode_input(unit, KEYEVENTF_UNICODE));
                inputs.push(unicode_input(unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
            }
            send_to_foreground(window, &inputs)
        }
    }
}

pub(crate) fn activate_window(window: &NativeWindow) -> Result<(), ComputerError> {
    let hwnd = hwnd_from_u64(window.id)?;
    // SAFETY: `hwnd` was validated by `IsWindow` and `IsIconic` only reads minimized state.
    if unsafe { IsIconic(hwnd) } != 0 {
        // SAFETY: `hwnd` is a validated live window handle.
        unsafe {
            ShowWindow(hwnd, SW_RESTORE);
        }
    }
    // SAFETY: `hwnd` is a validated live window handle.
    let activated = unsafe { SetForegroundWindow(hwnd) } != 0;
    check_foreground(hwnd, activated)
}

fn check_foreground(
    hwnd: windows_sys::Win32::Foundation::HWND,
    activated: bool,
) -> Result<(), ComputerError> {
    // SAFETY: GetForegroundWindow takes no arguments and returns a borrowed handle.
    let current = unsafe { GetForegroundWindow() };
    verify_focus(activated, current == hwnd)
}

fn verify_focus(activated: bool, target_is_foreground: bool) -> Result<(), ComputerError> {
    if activated && target_is_foreground {
        Ok(())
    } else {
        Err(ComputerError::PlatformError(
            "The selected window does not have keyboard focus.".into(),
        ))
    }
}

fn send_to_foreground(window: &NativeWindow, inputs: &[INPUT]) -> Result<(), ComputerError> {
    check_foreground(hwnd_from_u64(window.id)?, true)?;
    send_inputs(inputs)
}

pub(crate) fn safe_paste(
    window: &NativeWindow,
    text: &str,
    options: &PasteOptions,
) -> Result<PasteResult, ComputerError> {
    activate_window(window)?;

    let before_value = uia::focused_element_value();
    let mut clipboard = clipboard::PasteClipboard::write(text, options.restore_clipboard, || {
        check_foreground(hwnd_from_u64(window.id)?, true)
    })?;
    send_to_foreground(
        window,
        &[
            vk_input(VK_CONTROL, 0),
            vk_input(VK_V, 0),
            vk_input(VK_V, KEYEVENTF_KEYUP),
            vk_input(VK_CONTROL, KEYEVENTF_KEYUP),
        ],
    )?;

    let deadline = Instant::now() + Duration::from_millis(options.paste_read_timeout_ms);
    let mut consumed = false;
    loop {
        if let Some(after_value) = uia::focused_element_value()
            && before_value.as_deref() != Some(after_value.as_str())
        {
            consumed = true;
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(remaining.min(Duration::from_millis(PASTE_POLL_INTERVAL_MS)));
    }

    let restored = clipboard.restore()?;

    if consumed {
        Ok(PasteResult::Consumed { restored })
    } else {
        Ok(PasteResult::PasteNotConsumed {
            restored,
            reason: format!(
                "focused UIA element value did not change within {}ms after Ctrl+V",
                options.paste_read_timeout_ms
            ),
        })
    }
}

fn normalized_to_virtual_desktop(
    window: &NativeWindow,
    norm_x: f64,
    norm_y: f64,
) -> Result<(i32, i32), ComputerError> {
    let (screen_x, screen_y) = denormalize_point(norm_x, norm_y, window.bounds)?;

    // SAFETY: `GetSystemMetrics` reads read-only virtual desktop dimensions.
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    // SAFETY: `GetSystemMetrics` reads read-only virtual desktop dimensions.
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    // SAFETY: `GetSystemMetrics` reads read-only virtual desktop dimensions.
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    // SAFETY: `GetSystemMetrics` reads read-only virtual desktop dimensions.
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };

    if vw <= 1 || vh <= 1 {
        return Err(ComputerError::PlatformError(
            "virtual desktop dimensions are invalid".to_string(),
        ));
    }

    let abs_x = (((screen_x - f64::from(vx)) * 65535.0) / f64::from(vw - 1))
        .round()
        .clamp(0.0, 65535.0) as i32;
    let abs_y = (((screen_y - f64::from(vy)) * 65535.0) / f64::from(vh - 1))
        .round()
        .clamp(0.0, 65535.0) as i32;
    Ok((abs_x, abs_y))
}

fn button_flags(button: PointerButton) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
    match button {
        PointerButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        PointerButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        PointerButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    }
}

fn abs_mouse(dx: i32, dy: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    mouse_input(dx, dy, 0, flags | ABS_VIRTUAL)
}

fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn vk_input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn unicode_input(code_unit: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: code_unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_inputs(inputs: &[INPUT]) -> Result<(), ComputerError> {
    if inputs.is_empty() {
        return Ok(());
    }
    let count = u32::try_from(inputs.len())
        .map_err(|_| ComputerError::InvalidInput("too many input events".to_string()))?;
    // SAFETY: `inputs` is a contiguous slice of `count` valid `INPUT` structs with size `size_of::<INPUT>()`.
    let sent = unsafe { SendInput(count, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    if sent != count {
        return Err(ComputerError::PlatformError(format!(
            "SendInput delivered {sent} of {count} events"
        )));
    }
    Ok(())
}

fn modifier_to_vk(modifier: KeyModifier) -> VIRTUAL_KEY {
    match modifier {
        KeyModifier::Shift => VK_SHIFT,
        KeyModifier::Control => VK_CONTROL,
        KeyModifier::Alt => VK_MENU,
        KeyModifier::Meta => VK_LWIN,
    }
}

fn key_name_to_vk(key: &str) -> Result<VIRTUAL_KEY, ComputerError> {
    let lower = key.trim().to_ascii_lowercase();
    match lower.as_str() {
        "enter" | "return" => return Ok(VK_RETURN),
        "tab" => return Ok(VK_TAB),
        "escape" | "esc" => return Ok(VK_ESCAPE),
        "backspace" | "back" => return Ok(VK_BACK),
        "delete" | "del" => return Ok(VK_DELETE),
        "space" | " " => return Ok(VK_SPACE),
        "left" | "arrowleft" => return Ok(VK_LEFT),
        "right" | "arrowright" => return Ok(VK_RIGHT),
        "up" | "arrowup" => return Ok(VK_UP),
        "down" | "arrowdown" => return Ok(VK_DOWN),
        "home" => return Ok(VK_HOME),
        "end" => return Ok(VK_END),
        "pageup" | "prior" => return Ok(VK_PRIOR),
        "pagedown" | "next" => return Ok(VK_NEXT),
        "insert" | "ins" => return Ok(VK_INSERT),
        "shift" => return Ok(VK_SHIFT),
        "control" | "ctrl" => return Ok(VK_CONTROL),
        "alt" | "menu" => return Ok(VK_MENU),
        "meta" | "win" | "super" | "command" | "cmd" => return Ok(VK_LWIN),
        ";" | ":" => return Ok(VK_OEM_1),
        "=" | "+" => return Ok(VK_OEM_PLUS),
        "," | "<" => return Ok(VK_OEM_COMMA),
        "-" | "_" => return Ok(VK_OEM_MINUS),
        "." | ">" => return Ok(VK_OEM_PERIOD),
        "/" | "?" => return Ok(VK_OEM_2),
        "`" | "~" => return Ok(VK_OEM_3),
        "[" | "{" => return Ok(VK_OEM_4),
        "\\" | "|" => return Ok(VK_OEM_5),
        "]" | "}" => return Ok(VK_OEM_6),
        "'" | "\"" => return Ok(VK_OEM_7),
        _ => {}
    }

    if let Some(num_str) = lower.strip_prefix('f')
        && let Ok(n) = num_str.parse::<u16>()
        && (1..=12).contains(&n)
    {
        return Ok(VK_F1 + (n - 1));
    }

    let mut chars = lower.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        if ch.is_ascii_lowercase() {
            return Ok(VK_A + (ch as u16 - b'a' as u16));
        }
        if ch.is_ascii_digit() {
            return Ok(VK_0 + (ch as u16 - b'0' as u16));
        }
    }

    Err(ComputerError::InvalidInput(format!(
        "unsupported Windows key name: {key:?}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_input_requires_both_activation_and_current_focus() {
        assert!(verify_focus(false, false).is_err());
        assert!(verify_focus(false, true).is_err());
        assert!(verify_focus(true, false).is_err());
        assert!(verify_focus(true, true).is_ok());
    }
}
