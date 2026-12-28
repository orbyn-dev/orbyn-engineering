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

#[derive(Default)]
pub(super) struct HotkeyState {
    pub(super) shortcut: Option<Shortcut>,
    pub(super) push_to_talk: bool,
    pub(super) desired: Option<(String, bool)>,
    pub(super) registered: bool,
}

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

fn retry_peers_if_unregistered(app: &AppHandle) {
    if let Some(ql) = app.try_state::<crate::quick_launcher::QuickLauncher>() {
        ql.retry_if_unregistered(app);
    }
    if let Some(snap) = app.try_state::<crate::snapshot::SnapShot>() {
        snap.retry_if_unregistered(app);
    }
}

fn apply_voice_shortcut(
    app: &AppHandle,
    coord: &ShortcutCoordinator,
    trimmed: &str,
    shortcut: Shortcut,
    push_to_talk: bool,
    prev_ptt: bool,
    slot: &mut Option<Shortcut>,
) -> Result<(), crate::desktop_coord::ShortcutApplyError<String>> {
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
    apply_coordinated(coord, spec, slot, reg, unreg)
}

fn pending_retry_spec(state: &HotkeyState) -> Option<(String, bool, Option<Shortcut>, bool)> {
    if state.registered {
        return None;
    }
    let (hotkey, push_to_talk) = state.desired.as_ref()?;
    Some((
        hotkey.clone(),
        *push_to_talk,
        state.shortcut,
        state.push_to_talk,
    ))
}

pub(super) fn configure_hotkey(
    inner: &Mutex<VoiceRuntimeState>,
    apply_lock: &Mutex<()>,
    app: &AppHandle,
    hotkey: &str,
    push_to_talk: bool,
) -> Result<DesktopVoiceHotkeyResult, String> {
    let apply_guard = apply_lock.lock().unwrap_or_else(PoisonError::into_inner);
    let trimmed = hotkey.trim();

    if trimmed.is_empty() {
        let previous = {
            let mut guard = inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
            guard.hotkey.push_to_talk = false;
            guard.hotkey.desired = None;
            guard.hotkey.registered = false;
            guard.hotkey.shortcut.take()
        };
        if let Some(prev) = previous {
            let _ = app.global_shortcut().unregister(prev);
        }
        if let Some(coord) = app.try_state::<ShortcutCoordinator>() {
            coord.release(ShortcutOwner::Voice);
        }
        drop(apply_guard);
        retry_peers_if_unregistered(app);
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

    // Release `inner` before calling OS global_shortcut APIs; `apply_guard` serializes hotkey mutations.
    let (mut slot, prev_ptt) = {
        let guard = inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
        (guard.hotkey.shortcut, guard.hotkey.push_to_talk)
    };
    let Some(coord) = app.try_state::<ShortcutCoordinator>() else {
        return Err(UNAVAILABLE.to_owned());
    };
    let result = apply_voice_shortcut(
        app,
        &coord,
        trimmed,
        shortcut,
        push_to_talk,
        prev_ptt,
        &mut slot,
    );
    if let Ok(mut guard) = inner.lock() {
        guard.hotkey.shortcut = slot;
        guard.hotkey.desired = Some((trimmed.to_owned(), push_to_talk));
        guard.hotkey.registered = result.is_ok();
        if result.is_ok() {
            guard.hotkey.push_to_talk = push_to_talk;
        } else if slot.is_none() {
            guard.hotkey.push_to_talk = false;
        }
    }
    drop(apply_guard);
    retry_peers_if_unregistered(app);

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

/// Re-attempts global voice hotkey registration once after another owner releases a chord.
/// Does not re-trigger peers so mutual retry cycles cannot occur.
pub(super) fn retry_if_unregistered(
    inner: &Mutex<VoiceRuntimeState>,
    apply_lock: &Mutex<()>,
    app: &AppHandle,
) {
    if !cfg!(any(target_os = "macos", windows)) {
        return;
    }
    let _apply = apply_lock.lock().unwrap_or_else(PoisonError::into_inner);
    let Some((hotkey, push_to_talk, mut slot, prev_ptt)) = inner
        .lock()
        .ok()
        .and_then(|guard| pending_retry_spec(&guard.hotkey))
    else {
        return;
    };
    let Ok(shortcut) = parse_voice_hotkey_shortcut(&hotkey) else {
        return;
    };
    let Some(coord) = app.try_state::<ShortcutCoordinator>() else {
        return;
    };
    let result = apply_voice_shortcut(
        app,
        &coord,
        &hotkey,
        shortcut,
        push_to_talk,
        prev_ptt,
        &mut slot,
    );
    if let Ok(mut guard) = inner.lock() {
        guard.hotkey.shortcut = slot;
        guard.hotkey.registered = result.is_ok();
        if result.is_ok() {
            guard.hotkey.push_to_talk = push_to_talk;
        } else if slot.is_none() {
            guard.hotkey.push_to_talk = false;
        }
    }
}

pub(super) fn unregister_hotkey(
    inner: &Mutex<VoiceRuntimeState>,
    apply_lock: &Mutex<()>,
    app: &AppHandle,
) {
    let _apply = apply_lock.lock().unwrap_or_else(PoisonError::into_inner);
    let previous = inner.lock().ok().and_then(|mut guard| {
        guard.hotkey.push_to_talk = false;
        guard.hotkey.desired = None;
        guard.hotkey.registered = false;
        guard.hotkey.shortcut.take()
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

    #[test]
    fn pending_retry_spec_only_retries_unregistered_desired_hotkey_and_claims_after_peer_release() {
        let mut state = HotkeyState::default();
        assert!(pending_retry_spec(&state).is_none());

        let coord = ShortcutCoordinator::new();
        let active = std::cell::RefCell::new(Vec::<Shortcut>::new());
        let reg_os = |sc, _| -> Result<(), String> {
            active.borrow_mut().push(sc);
            Ok(())
        };
        let unreg_os = |sc| active.borrow_mut().retain(|s| *s != sc);

        let shared_key = "Alt+Shift+Space";
        let shared_sc = parse_voice_hotkey_shortcut(shared_key).unwrap();
        let alt_key = "Alt+Shift+V";
        let alt_sc = parse_voice_hotkey_shortcut(alt_key).unwrap();

        // Peer (QuickLauncher) initially owns `shared_key`.
        let mut peer_slot = None;
        assert!(
            apply_coordinated(
                &coord,
                (ShortcutOwner::QuickLauncher, shared_key, shared_sc),
                &mut peer_slot,
                reg_os,
                unreg_os,
            )
            .is_ok()
        );

        // Voice attempts to claim `shared_key` and hits a conflict; desired hotkey is retained.
        let mut voice_slot = state.shortcut;
        let voice_first = apply_coordinated(
            &coord,
            (ShortcutOwner::Voice, shared_key, shared_sc),
            &mut voice_slot,
            reg_os,
            unreg_os,
        );
        assert!(voice_first.is_err());
        state.shortcut = voice_slot;
        state.desired = Some((shared_key.to_owned(), true));
        state.registered = false;

        let retry = pending_retry_spec(&state).expect("unregistered desired hotkey should retry");
        assert_eq!(retry.0, shared_key);
        assert!(retry.1);

        // Peer moves to `alt_key`, releasing `shared_key`.
        assert!(
            apply_coordinated(
                &coord,
                (ShortcutOwner::QuickLauncher, alt_key, alt_sc),
                &mut peer_slot,
                reg_os,
                unreg_os,
            )
            .is_ok()
        );

        // Voice retry succeeds and marks itself registered so subsequent retries are no-ops.
        let (hotkey, ptt, mut slot, _) = pending_retry_spec(&state).unwrap();
        let retry_sc = parse_voice_hotkey_shortcut(&hotkey).unwrap();
        assert!(
            apply_coordinated(
                &coord,
                (ShortcutOwner::Voice, &hotkey, retry_sc),
                &mut slot,
                reg_os,
                unreg_os,
            )
            .is_ok()
        );
        state.shortcut = slot;
        state.push_to_talk = ptt;
        state.registered = true;
        assert!(pending_retry_spec(&state).is_none());
        assert_eq!(state.shortcut, Some(shared_sc));
    }
}
