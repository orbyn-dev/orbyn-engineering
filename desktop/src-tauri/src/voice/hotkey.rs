//! Global shortcut parsing and registration for desktop Streaming Voice.

use std::str::FromStr;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::desktop_coord::{ShortcutCoordinator, ShortcutOwner};
use crate::snapshot::shortcut::{apply_coordinated, coord_error};

use super::{EVENT_VOICE_HOTKEY, UNAVAILABLE, VoiceRuntimeState};

/// Result returned by `voice_configure_hotkey`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceHotkeyResult {
    pub registered: bool,
    pub hotkey: String,
    pub push_to_talk: bool,
    pub error: Option<String>,
}

/// Parses a human-readable hotkey string (e.g. `"Option+Shift+Space"`) into a [`Shortcut`].
pub fn parse_voice_hotkey_shortcut(hotkey: &str) -> Result<Shortcut, String> {
    let trimmed = hotkey.trim();
    if trimmed.is_empty() {
        return Err("Voice hotkey must not be empty.".to_owned());
    }
    let mut parts: Vec<String> = Vec::new();
    let mut has_modifier = false;
    let mut has_key = false;

    for raw in trimmed.split('+') {
        let part = raw.trim();
        if part.is_empty() {
            return Err("Voice shortcut must use modifiers and one key.".to_owned());
        }
        let lower = part.to_ascii_lowercase();
        match lower.as_str() {
            "option" | "alt" => {
                has_modifier = true;
                parts.push("alt".to_owned());
            }
            "cmd" | "command" | "meta" | "super" => {
                has_modifier = true;
                parts.push("super".to_owned());
            }
            "ctrl" | "control" => {
                has_modifier = true;
                parts.push("control".to_owned());
            }
            "shift" => {
                has_modifier = true;
                parts.push("shift".to_owned());
            }
            "mod" => {
                has_modifier = true;
                parts.push(if cfg!(target_os = "macos") {
                    "super".to_owned()
                } else {
                    "control".to_owned()
                });
            }
            "space" => {
                if has_key {
                    return Err("Voice shortcut must have exactly one key.".to_owned());
                }
                has_key = true;
                parts.push("Space".to_owned());
            }
            "esc" | "escape" => {
                if has_key {
                    return Err("Voice shortcut must have exactly one key.".to_owned());
                }
                has_key = true;
                parts.push("Escape".to_owned());
            }
            _ => {
                if has_key {
                    return Err("Voice shortcut must have exactly one key.".to_owned());
                }
                has_key = true;
                parts.push(part.to_owned());
            }
        }
    }

    if !has_modifier || !has_key {
        return Err("Voice shortcut must include at least one modifier and one key.".to_owned());
    }
    Shortcut::from_str(&parts.join("+"))
        .map_err(|_| format!("Voice shortcut '{trimmed}' is not supported."))
}

pub(super) fn configure_hotkey(
    inner: &Mutex<VoiceRuntimeState>,
    apply_lock: &Mutex<()>,
    app: &AppHandle,
    hotkey: &str,
    push_to_talk: bool,
) -> Result<DesktopVoiceHotkeyResult, String> {
    let _apply = apply_lock.lock().unwrap_or_else(PoisonError::into_inner);
    let trimmed = hotkey.trim();

    if trimmed.is_empty() {
        let previous = {
            let mut guard = inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
            guard.hotkey_push_to_talk = false;
            guard.hotkey_shortcut.take()
        };
        if let Some(prev) = previous {
            let _ = app.global_shortcut().unregister(prev);
        }
        if let Some(coord) = app.try_state::<ShortcutCoordinator>() {
            coord.release(ShortcutOwner::Voice);
        }
        return Ok(DesktopVoiceHotkeyResult {
            registered: false,
            hotkey: String::new(),
            push_to_talk,
            error: None,
        });
    }

    if !cfg!(any(target_os = "macos", windows)) {
        return Ok(DesktopVoiceHotkeyResult {
            registered: false,
            hotkey: trimmed.to_owned(),
            push_to_talk,
            error: Some("Global voice shortcuts are not supported on this platform.".to_owned()),
        });
    }

    // Validate the new shortcut BEFORE unregistering any existing shortcut.
    let shortcut = match parse_voice_hotkey_shortcut(trimmed) {
        Ok(shortcut) => shortcut,
        Err(message) => {
            return Ok(DesktopVoiceHotkeyResult {
                registered: false,
                hotkey: trimmed.to_owned(),
                push_to_talk,
                error: Some(message),
            });
        }
    };

    // Release `inner` before calling OS global_shortcut APIs; `_apply` serializes hotkey mutations.
    let (mut slot, prev_ptt) = {
        let guard = inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
        (guard.hotkey_shortcut, guard.hotkey_push_to_talk)
    };
    let Some(coord) = app.try_state::<ShortcutCoordinator>() else {
        return Err(UNAVAILABLE.to_owned());
    };
    let gs = app.global_shortcut();
    let reg = |sc, restore| {
        let ptt = if restore { prev_ptt } else { push_to_talk };
        gs.on_shortcut(sc, move |app, _, event| {
            let action = match (ptt, event.state) {
                (true, ShortcutState::Pressed) => "press",
                (true, ShortcutState::Released) => "release",
                (false, ShortcutState::Pressed) => "toggle",
                _ => return,
            };
            let _ = app.emit_to("main", EVENT_VOICE_HOTKEY, json!({ "action": action }));
        })
        .map_err(|e| e.to_string())
    };
    let spec = (ShortcutOwner::Voice, trimmed, shortcut);
    let unreg = |p| drop(gs.unregister(p));
    let result = apply_coordinated(&coord, spec, &mut slot, reg, unreg);
    if let Ok(mut guard) = inner.lock() {
        guard.hotkey_shortcut = slot;
        if result.is_ok() {
            guard.hotkey_push_to_talk = push_to_talk;
        } else if slot.is_none() {
            guard.hotkey_push_to_talk = false;
        }
    }

    match result {
        Ok(()) => Ok(DesktopVoiceHotkeyResult {
            registered: true,
            hotkey: trimmed.to_owned(),
            push_to_talk,
            error: None,
        }),
        Err(err) => Ok(DesktopVoiceHotkeyResult {
            registered: false,
            hotkey: trimmed.to_owned(),
            push_to_talk,
            error: Some(coord_error(trimmed, &err, true, slot.is_some())),
        }),
    }
}

pub(super) fn unregister_hotkey(
    inner: &Mutex<VoiceRuntimeState>,
    apply_lock: &Mutex<()>,
    app: &AppHandle,
) {
    let _apply = apply_lock.lock().unwrap_or_else(PoisonError::into_inner);
    let previous = inner.lock().ok().and_then(|mut guard| {
        guard.hotkey_push_to_talk = false;
        guard.hotkey_shortcut.take()
    });
    if let Some(shortcut) = previous {
        let _ = app.global_shortcut().unregister(shortcut);
    }
    if let Some(coordinator) = app.try_state::<ShortcutCoordinator>() {
        coordinator.release(ShortcutOwner::Voice);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_voice_hotkey_shortcut_handles_default_and_invalid_strings() {
        assert!(parse_voice_hotkey_shortcut("Option+Shift+Space").is_ok());
        assert!(parse_voice_hotkey_shortcut("Alt+Shift+Space").is_ok());
        assert!(parse_voice_hotkey_shortcut("Cmd+Shift+V").is_ok());
        assert!(parse_voice_hotkey_shortcut("").is_err());
        assert!(parse_voice_hotkey_shortcut("Space").is_err());
        assert!(parse_voice_hotkey_shortcut("Option+").is_err());
    }
}
