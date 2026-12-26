//! One global shortcut, registered from Rust only. The page never gets a shortcut permission, so it can neither
//! register nor unregister one.

use std::str::FromStr;

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::desktop_coord::{
    ShortcutApplyError as ApplyErr, ShortcutClaimError as ClaimErr, ShortcutConflict as Sc,
    ShortcutCoordinator, ShortcutOwner,
};

use super::settings::{Chord, Settings};

pub(crate) fn apply_coordinated(
    coord: &ShortcutCoordinator,
    (owner, chord, sc): (ShortcutOwner, &str, Shortcut),
    slot: &mut Option<Shortcut>,
    reg: impl Fn(Shortcut, bool) -> Result<(), String>,
    unreg: impl Fn(Shortcut),
) -> Result<(), ApplyErr<String>> {
    let prev = *slot;
    let swap = |_: &str, _: Option<&str>| {
        if let Some(old) = prev {
            unreg(old);
        }
        reg(sc, false)
    };
    let restore = |_: &str| reg(prev.ok_or_else(|| "no previous".to_owned())?, true);
    let res = coord.apply_with_rollback(owner, chord, swap, restore);
    *slot = match &res {
        Ok(()) => Some(sc),
        Err(ApplyErr::Claim(_)) => prev,
        Err(ApplyErr::RegisterFailed { restored, .. }) => restored.as_ref().and(prev),
    };
    res
}

pub(crate) fn apply_app_chord(
    app: &AppHandle,
    owner: ShortcutOwner,
    chord: &Chord,
    slot: &mut Option<Shortcut>,
    on_press: impl Fn(&AppHandle) + Send + Sync + Clone + 'static,
) -> Result<(), ApplyErr<String>> {
    let sc = parse_chord(chord).map_err(|()| ApplyErr::Claim(ClaimErr::InvalidShortcut))?;
    let (gs, coord) = (app.global_shortcut(), app.state::<ShortcutCoordinator>());
    let reg = |s, _| {
        let f = on_press.clone();
        gs.on_shortcut(s, move |a, _, e| {
            let _ = (e.state == ShortcutState::Pressed).then(|| f(a));
        })
        .map_err(|e| e.to_string())
    };
    let text = chord_text(chord);
    let unreg = |p| drop(gs.unregister(p));
    apply_coordinated(&coord, (owner, &text, sc), slot, reg, unreg)
}

pub(crate) fn coord_error(
    label: &str,
    err: &ApplyErr<String>,
    settings: bool,
    kept_previous: bool,
) -> String {
    use {ApplyErr::Claim, ClaimErr::Conflict};
    let why = match err {
        Claim(ClaimErr::InvalidShortcut) => Some("is not a supported shortcut".into()),
        Claim(Conflict(Sc::OwnedBy(o))) => Some(format!("is already used by {o}")),
        Claim(Conflict(Sc::ReservedPanicKey)) => Some("is reserved for emergency stop".into()),
        _ if settings => Some("is held by another app".into()),
        _ => None,
    };
    let base = match (settings, why) {
        (true, Some(w)) => format!("Global shortcut {label} {w} — choose a new key in Settings."),
        (false, Some(w)) => format!("{label} {w}."),
        _ => format!("Another app uses {label}."),
    };
    if kept_previous {
        format!("{base} Previous shortcut remains active.")
    } else {
        base
    }
}

pub(crate) fn apply_outcome(
    registration: &mut Registration,
    label: &str,
    res: Result<(), ApplyErr<String>>,
) {
    registration.registered = res.is_ok();
    let kept = registration.shortcut.is_some();
    registration.message = res.err().map(|e| coord_error(label, &e, false, kept));
}

#[derive(Default)]
pub struct Registration {
    pub registered: bool,
    pub message: Option<String>,
    shortcut: Option<Shortcut>,
}

/// A global shortcut exists only where capture is supported and the person turned it on.
pub fn should_register(settings: &Settings, supported: bool) -> bool {
    supported && settings.snapshot_enabled
}

pub fn apply(
    app: &AppHandle,
    settings: &Settings,
    registration: &mut Registration,
    supported: bool,
) {
    if !should_register(settings, supported) {
        if let Some(previous) = registration.shortcut.take() {
            let _ = app.global_shortcut().unregister(previous);
        }
        app.state::<ShortcutCoordinator>()
            .release(ShortcutOwner::PointAndChat);
        registration.registered = false;
        registration.message = None;
        return;
    }
    let chord = settings.snapshot_shortcut.clone();
    let owner = ShortcutOwner::PointAndChat;
    let res = apply_app_chord(app, owner, &chord, &mut registration.shortcut, request);
    apply_outcome(registration, &chord_text(&chord), res);
}

/// Both the File menu and the global shortcut respect the latest setting.
pub(crate) fn request(app: &AppHandle) {
    if app.state::<super::SnapShot>().enabled() {
        let _ = app.emit_to("main", "snapshot://requested", json!({}));
    }
}

fn key_token(key: &str) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let token = if key.chars().count() == 1 {
        if key == "+" {
            return None;
        }
        if key == " " {
            "Space".to_owned()
        } else {
            key.to_owned()
        }
    } else {
        key.to_owned()
    };
    Shortcut::from_str(&format!("super+{token}"))
        .ok()
        .map(|_| token)
}

pub fn parse_chord(chord: &Chord) -> Result<Shortcut, ()> {
    let key = key_token(&chord.key).ok_or(())?;
    let mut parts: Vec<&str> = Vec::new();
    let mut control = false;
    if chord.mod_key {
        parts.push(if cfg!(target_os = "macos") {
            "super"
        } else {
            "control"
        });
        control = !cfg!(target_os = "macos");
    }
    if chord.ctrl && !control {
        parts.push("control");
    }
    if chord.alt {
        parts.push("alt");
    }
    if chord.shift {
        parts.push("shift");
    }
    parts.push(key.as_str());
    Shortcut::from_str(&parts.join("+")).map_err(|_| ())
}

pub fn chord_text(chord: &Chord) -> String {
    let mut parts = Vec::new();
    let mut control = false;
    if chord.mod_key {
        parts.push(if cfg!(target_os = "macos") {
            "Cmd".to_owned()
        } else {
            "Ctrl".to_owned()
        });
        control = !cfg!(target_os = "macos");
    }
    if chord.ctrl && !control {
        parts.push("Ctrl".to_owned());
    }
    if chord.alt {
        parts.push(if cfg!(target_os = "macos") {
            "Option".to_owned()
        } else {
            "Alt".to_owned()
        });
    }
    if chord.shift {
        parts.push("Shift".to_owned());
    }
    parts.push(display_key(&chord.key));
    parts.join("+")
}

fn display_key(key: &str) -> String {
    let mut characters = key.chars();
    let Some(first) = characters.next() else {
        return String::new();
    };
    let rest = characters.as_str();
    if rest.is_empty() && first == ' ' {
        return "Space".to_owned();
    }
    format!("{}{rest}", first.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri_plugin_global_shortcut::{Code, Modifiers};

    fn chord(key: &str, mod_key: bool, shift: bool, alt: bool, ctrl: bool) -> Chord {
        Chord {
            key: key.to_owned(),
            mod_key,
            shift,
            alt,
            ctrl,
            ..Chord::default()
        }
    }

    #[test]
    fn the_default_chord_reads_as_a_person_writes_it() {
        let text = chord_text(&Chord::default());
        if cfg!(target_os = "macos") {
            assert_eq!(text, "Option+Space");
        } else {
            assert_eq!(text, "Alt+Space");
        }
    }

    #[test]
    fn chord_text_orders_and_deduplicates_the_modifiers() {
        let text = chord_text(&chord("k", true, true, true, true));
        if cfg!(target_os = "macos") {
            assert_eq!(text, "Cmd+Ctrl+Option+Shift+K");
        } else {
            assert_eq!(text, "Ctrl+Alt+Shift+K");
        }
        assert_eq!(
            chord_text(&chord(" ", false, false, false, true)),
            "Ctrl+Space"
        );
    }

    #[test]
    fn a_chord_becomes_the_plugin_shortcut() {
        let shortcut = parse_chord(&Chord::default()).unwrap();
        assert_eq!(shortcut.key, Code::Space);
        assert_eq!(shortcut.mods, Modifiers::ALT);
        let shortcut = parse_chord(&chord("F1", false, false, true, true)).unwrap();
        assert_eq!(shortcut.key, Code::F1);
        assert_eq!(shortcut.mods, Modifiers::CONTROL | Modifiers::ALT);
    }

    #[test]
    fn no_shortcut_is_registered_where_capture_is_unsupported() {
        let enabled = Settings {
            snapshot_enabled: true,
            ..Settings::default()
        };
        let disabled = Settings {
            snapshot_enabled: false,
            ..Settings::default()
        };
        assert!(should_register(&enabled, true));
        assert!(!should_register(&enabled, false));
        assert!(!should_register(&disabled, true));
        assert!(!should_register(&disabled, false));
    }

    #[test]
    fn a_key_the_plugin_cannot_read_is_refused_without_registering() {
        for key in ["", "10", "nope", "+", "shift"] {
            assert!(
                parse_chord(&chord(key, true, false, false, false)).is_err(),
                "{key}"
            );
        }
    }

    #[test]
    fn coordinated_apply_prevents_conflicts_rolls_back_and_restores() {
        let (c, active) = (ShortcutCoordinator::new(), std::cell::RefCell::new(vec![]));
        let ok = |sc, r| -> Result<(), String> {
            active.borrow_mut().push((sc, r));
            Ok(())
        };
        let unreg = |sc| active.borrow_mut().retain(|(s, _)| *s != sc);
        let a = parse_chord(&Chord::default()).unwrap();
        let b = parse_chord(&chord("8", true, true, false, false)).unwrap();
        let (o, ql, mut reg) = (
            ShortcutOwner::PointAndChat,
            ShortcutOwner::QuickLauncher,
            Registration::default(),
        );
        let res = apply_coordinated(&c, (o, "Cmd+Shift+9", a), &mut reg.shortcut, ok, unreg);
        apply_outcome(&mut reg, "Cmd+Shift+9", res);
        assert!(reg.registered && reg.shortcut == Some(a) && reg.message.is_none());
        assert!(c.try_claim(ql, "Alt+Space").is_ok());
        let no = |_, _| unreachable!();
        let res = apply_coordinated(&c, (o, "Option+Space", b), &mut reg.shortcut, no, unreg);
        apply_outcome(&mut reg, "⌥ Space", res);
        assert!(!reg.registered && reg.shortcut == Some(a));
        let msg = reg.message.as_deref().unwrap();
        assert!(
            msg.contains("Quick Launcher") && msg.contains("Previous shortcut remains active.")
        );
        assert!(
            coord_error(
                "?",
                &ApplyErr::Claim(ClaimErr::InvalidShortcut),
                true,
                false
            )
            .contains("not a supported shortcut")
        );
        let fb = |sc, r| {
            if sc != b {
                ok(sc, r)
            } else {
                Err("busy".into())
            }
        };
        let res = apply_coordinated(&c, (o, "Cmd+Shift+8", b), &mut reg.shortcut, fb, unreg);
        apply_outcome(&mut reg, "Cmd+Shift+8", res);
        assert!(!reg.registered && reg.shortcut == Some(a) && *active.borrow() == vec![(a, true)]);
        assert!(
            reg.message
                .as_deref()
                .unwrap()
                .contains("Previous shortcut remains active.")
        );
        let fail = |_, _| Err("busy".into());
        let res = apply_coordinated(&c, (o, "Cmd+Shift+8", b), &mut reg.shortcut, fail, unreg);
        apply_outcome(&mut reg, "Cmd+Shift+8", res);
        assert!(!reg.registered && reg.shortcut.is_none() && c.current_for(o).is_none());
        assert!(
            !reg.message
                .as_deref()
                .unwrap()
                .contains("Previous shortcut remains active.")
        );
    }

    #[test]
    fn swapped_quick_launcher_and_snapshot_chords_resolve_in_either_order() {
        let ql_default = crate::quick_launcher::default_shortcut();
        let snap_default = Chord::default();
        let ql_key = chord_text(&ql_default);
        let snap_key = chord_text(&snap_default);
        let ql_sc = parse_chord(&ql_default).unwrap();
        let snap_sc = parse_chord(&snap_default).unwrap();

        for snap_first in [false, true] {
            let coord = ShortcutCoordinator::new();
            let active = std::cell::RefCell::new(Vec::<Shortcut>::new());
            let reg_os = |sc, _| -> Result<(), String> {
                active.borrow_mut().push(sc);
                Ok(())
            };
            let unreg_os = |sc| active.borrow_mut().retain(|s| *s != sc);
            let mut ql_reg = Registration::default();
            let mut snap_reg = Registration::default();

            // Rust `.setup` only eagerly claims Quick Launcher's default (`Cmd+Shift+K`);
            // Snap Shot waits for Web hydration (`snapshot_configure`).
            let init = apply_coordinated(
                &coord,
                (ShortcutOwner::QuickLauncher, &ql_key, ql_sc),
                &mut ql_reg.shortcut,
                reg_os,
                unreg_os,
            );
            apply_outcome(&mut ql_reg, &ql_key, init);
            assert!(ql_reg.registered && !snap_reg.registered);

            // User kept swapped chords: QL = Alt+Space, SnapShot = Cmd+Shift+K.
            let configure_ql = |ql_reg: &mut Registration, snap_reg: &mut Registration| {
                let res = apply_coordinated(
                    &coord,
                    (ShortcutOwner::QuickLauncher, &snap_key, snap_sc),
                    &mut ql_reg.shortcut,
                    reg_os,
                    unreg_os,
                );
                apply_outcome(ql_reg, &snap_key, res);
                if !snap_reg.registered && snap_reg.message.is_some() {
                    // Peer retry mirrors `SnapShot::retry_if_unregistered` after QL releases `ql_key`.
                    let retry = apply_coordinated(
                        &coord,
                        (ShortcutOwner::PointAndChat, &ql_key, ql_sc),
                        &mut snap_reg.shortcut,
                        reg_os,
                        unreg_os,
                    );
                    apply_outcome(snap_reg, &ql_key, retry);
                }
            };
            let configure_snap = |snap_reg: &mut Registration| {
                let res = apply_coordinated(
                    &coord,
                    (ShortcutOwner::PointAndChat, &ql_key, ql_sc),
                    &mut snap_reg.shortcut,
                    reg_os,
                    unreg_os,
                );
                apply_outcome(snap_reg, &ql_key, res);
            };

            if snap_first {
                configure_snap(&mut snap_reg);
                assert!(!snap_reg.registered);
                configure_ql(&mut ql_reg, &mut snap_reg);
            } else {
                configure_ql(&mut ql_reg, &mut snap_reg);
                configure_snap(&mut snap_reg);
            }

            assert!(
                ql_reg.registered && ql_reg.shortcut == Some(snap_sc) && ql_reg.message.is_none()
            );
            assert!(
                snap_reg.registered
                    && snap_reg.shortcut == Some(ql_sc)
                    && snap_reg.message.is_none()
            );
        }
    }
}
