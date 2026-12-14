//! Keyboard, scroll, and command-bar input handlers for the terminal dock (`#3391`).

use super::terminal::{TerminalDockState, TerminalSplitter};

pub(crate) fn handle_splitter_key(splitter: &mut TerminalSplitter, ks: &gpui::Keystroke) -> bool {
    match ks.key.as_str() {
        "up" => {
            splitter.nudge_up(ks.modifiers.shift);
            true
        }
        "down" => {
            splitter.nudge_down(ks.modifiers.shift);
            true
        }
        _ => false,
    }
}

pub(crate) fn handle_body_scroll(state: &mut TerminalDockState, delta: gpui::ScrollDelta) -> bool {
    let lines = match delta {
        gpui::ScrollDelta::Lines(pt) => pt.y.round() as i32,
        gpui::ScrollDelta::Pixels(pt) => (f32::from(pt.y) / 16.0).round() as i32,
    };
    if lines == 0 {
        return false;
    }
    if let Some(tab) = state.active_tab_mut() {
        tab.emulator.scroll_display(lines);
        return true;
    }
    false
}

pub(crate) fn handle_body_key(state: &mut TerminalDockState, ks: &gpui::Keystroke) -> bool {
    if ks.modifiers.platform && ks.key.eq_ignore_ascii_case("k") {
        state.clear_active_tab();
        return true;
    }
    let (Some(bytes), Some(ad)) = (keystroke_to_pty_bytes(ks), &state.adapter) else {
        return false;
    };
    let _ = ad.write_input(&bytes);
    state.pump_pty_output();
    true
}

pub(crate) fn handle_footer_key(state: &mut TerminalDockState, ks: &gpui::Keystroke) -> bool {
    if (ks.modifiers.platform && ks.key.eq_ignore_ascii_case("k"))
        || (ks.modifiers.control
            && (ks.key.eq_ignore_ascii_case("k") || ks.key.eq_ignore_ascii_case("l")))
    {
        state.clear_active_tab();
        return true;
    }
    match ks.key.as_str() {
        "escape" => {
            if !state.input_buffer.is_empty() {
                state.input_buffer.clear();
                return true;
            }
            false
        }
        "enter" => {
            if state.submit_command_line().is_err()
                && let Some(tab) = state.active_tab_mut()
            {
                tab.emulator
                    .feed_bytes(b"\x1b[33m[disconnected]\x1b[0m shell PTY not connected\r\n");
            } else {
                state.pump_pty_output();
            }
            true
        }
        "backspace" => {
            state.input_buffer.pop();
            true
        }
        _ if !ks.modifiers.platform && !ks.modifiers.control => {
            if ks.key == "space" || ks.key_char.as_deref() == Some(" ") {
                state.input_buffer.push(' ');
                return true;
            }
            if let Some(ch) = ks
                .key_char
                .as_deref()
                .filter(|s| !s.is_empty() && s.chars().all(|c| !c.is_control()))
            {
                state.input_buffer.push_str(ch);
                return true;
            }
            if !ks.modifiers.alt
                && ks.key.len() == 1
                && let Some(c) = ks.key.chars().next().filter(|c| !c.is_control())
            {
                state.input_buffer.push(if ks.modifiers.shift {
                    c.to_ascii_uppercase()
                } else {
                    c
                });
                return true;
            }
            false
        }
        _ => false,
    }
}

pub(crate) fn keystroke_to_pty_bytes(ks: &gpui::Keystroke) -> Option<Vec<u8>> {
    if ks.modifiers.platform {
        return None;
    }
    let mut bytes = if ks.modifiers.control {
        ctrl_key_bytes(ks)?
    } else {
        base_key_bytes(ks)?
    };
    if ks.modifiers.alt && ks.key != "escape" {
        bytes.insert(0, 0x1b);
    }
    Some(bytes)
}

fn ctrl_key_bytes(ks: &gpui::Keystroke) -> Option<Vec<u8>> {
    if ks.key == "space" || ks.key == "@" {
        return Some(vec![0x00]);
    }
    if ks.key.len() == 1 {
        let b = ks.key.as_bytes()[0].to_ascii_lowercase();
        let ctrl = match b {
            b'a'..=b'z' => Some(b - b'a' + 1),
            b'[' => Some(0x1b),
            b'\\' => Some(0x1c),
            b']' => Some(0x1d),
            b'^' => Some(0x1e),
            b'_' => Some(0x1f),
            _ => None,
        };
        if let Some(code) = ctrl {
            return Some(vec![code]);
        }
    }
    None
}

fn base_key_bytes(ks: &gpui::Keystroke) -> Option<Vec<u8>> {
    let named = match ks.key.as_str() {
        "enter" => Some(b"\r".as_slice()),
        "backspace" => Some(b"\x7f".as_slice()),
        "tab" => Some(if ks.modifiers.shift {
            b"\x1b[Z".as_slice()
        } else {
            b"\t".as_slice()
        }),
        "backtab" => Some(b"\x1b[Z".as_slice()),
        "escape" => Some(b"\x1b".as_slice()),
        "up" => Some(b"\x1b[A".as_slice()),
        "down" => Some(b"\x1b[B".as_slice()),
        "right" => Some(b"\x1b[C".as_slice()),
        "left" => Some(b"\x1b[D".as_slice()),
        "home" => Some(b"\x1b[H".as_slice()),
        "end" => Some(b"\x1b[F".as_slice()),
        "insert" => Some(b"\x1b[2~".as_slice()),
        "delete" => Some(b"\x1b[3~".as_slice()),
        "pageup" => Some(b"\x1b[5~".as_slice()),
        "pagedown" => Some(b"\x1b[6~".as_slice()),
        "f1" => Some(b"\x1bOP".as_slice()),
        "f2" => Some(b"\x1bOQ".as_slice()),
        "f3" => Some(b"\x1bOR".as_slice()),
        "f4" => Some(b"\x1bOS".as_slice()),
        "f5" => Some(b"\x1b[15~".as_slice()),
        "f6" => Some(b"\x1b[17~".as_slice()),
        "f7" => Some(b"\x1b[18~".as_slice()),
        "f8" => Some(b"\x1b[19~".as_slice()),
        "f9" => Some(b"\x1b[20~".as_slice()),
        "f10" => Some(b"\x1b[21~".as_slice()),
        "f11" => Some(b"\x1b[23~".as_slice()),
        "f12" => Some(b"\x1b[24~".as_slice()),
        "space" => Some(b" ".as_slice()),
        _ => None,
    };
    if let Some(seq) = named {
        return Some(seq.to_vec());
    }
    if ks.key_char.as_deref() == Some(" ") {
        return Some(b" ".to_vec());
    }
    if !ks.modifiers.alt
        && let Some(ch) = ks.key_char.as_deref().filter(|s| !s.is_empty())
    {
        return Some(ch.as_bytes().to_vec());
    }
    if ks.key.len() == 1 {
        let ch = ks.key.chars().next()?;
        if !ch.is_control() {
            let out = if ks.modifiers.shift {
                ch.to_ascii_uppercase()
            } else {
                ch
            };
            return Some(out.encode_utf8(&mut [0u8; 4]).as_bytes().to_vec());
        }
    }
    None
}

pub(crate) fn echo_input_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() * 2);
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' | b'\n' => {
                out.extend_from_slice(b"\r\n$ ");
                if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            0x7f | 0x08 => out.extend_from_slice(b"\x08 \x08"),
            0x03 => out.extend_from_slice(b"^C\r\n$ "),
            0x0c => out.extend_from_slice(b"\x1b[2J\x1b[H$ "),
            b'\t' => out.extend_from_slice(b"    "),
            0x1b => {
                if bytes.get(i + 1) == Some(&b'[') {
                    i += 2;
                    while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                    }
                } else if bytes.get(i + 1) == Some(&b'O') && i + 2 < bytes.len() {
                    i += 2;
                }
            }
            b if b < 0x20 => {}
            b => out.push(b),
        }
        i += 1;
    }
    out
}
