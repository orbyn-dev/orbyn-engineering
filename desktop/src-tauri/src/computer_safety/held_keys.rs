//! Held-key tracker and guaranteed `KeyUp` release (`HeldInputRelease`).
//!
//! Ensures synthetic modifiers (`Shift`, `Meta`/`Cmd`, `Ctrl`, `Alt`) and keys held by
//! Computer Use are idempotently released on pause, abort, error, or window close so
//! OS modifiers are never left stuck.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Mutex;

// Windows virtual-key codes (WinUser.h).
const VK_SHIFT_CODE: u16 = 0x10;
const VK_CONTROL_CODE: u16 = 0x11;
const VK_MENU_CODE: u16 = 0x12;
const VK_LWIN_CODE: u16 = 0x5B;
const VK_RWIN_CODE: u16 = 0x5C;
const VK_LSHIFT_CODE: u16 = 0xA0;
const VK_RSHIFT_CODE: u16 = 0xA1;
const VK_LCONTROL_CODE: u16 = 0xA2;
const VK_RCONTROL_CODE: u16 = 0xA3;
const VK_LMENU_CODE: u16 = 0xA4;
const VK_RMENU_CODE: u16 = 0xA5;

// macOS virtual key codes (HIToolbox/Events.h).
const K_VK_RIGHT_COMMAND: u16 = 54;
const K_VK_COMMAND: u16 = 55;
const K_VK_SHIFT: u16 = 56;
const K_VK_OPTION: u16 = 58;
const K_VK_CONTROL: u16 = 59;
const K_VK_RIGHT_SHIFT: u16 = 60;
const K_VK_RIGHT_OPTION: u16 = 61;
const K_VK_RIGHT_CONTROL: u16 = 62;

/// A synthetic modifier or key that Computer Use may hold down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldKey {
    Shift,
    RightShift,
    Meta,
    RightMeta,
    Ctrl,
    RightCtrl,
    Alt,
    RightAlt,
    KeyCode(u16),
}

impl HeldKey {
    #[allow(dead_code)] // Used by Windows hook and cross-platform tests.
    pub fn from_windows_vk(vk: u16) -> Self {
        match vk {
            VK_SHIFT_CODE | VK_LSHIFT_CODE => Self::Shift,
            VK_RSHIFT_CODE => Self::RightShift,
            VK_CONTROL_CODE | VK_LCONTROL_CODE => Self::Ctrl,
            VK_RCONTROL_CODE => Self::RightCtrl,
            VK_MENU_CODE | VK_LMENU_CODE => Self::Alt,
            VK_RMENU_CODE => Self::RightAlt,
            VK_LWIN_CODE => Self::Meta,
            VK_RWIN_CODE => Self::RightMeta,
            other => Self::KeyCode(other),
        }
    }

    #[allow(dead_code)] // Used by Windows dispatcher and cross-platform tests.
    pub(crate) fn to_windows_vk(self) -> u16 {
        match self {
            Self::Shift => VK_SHIFT_CODE,
            Self::RightShift => VK_RSHIFT_CODE,
            Self::Meta => VK_LWIN_CODE,
            Self::RightMeta => VK_RWIN_CODE,
            Self::Ctrl => VK_CONTROL_CODE,
            Self::RightCtrl => VK_RCONTROL_CODE,
            Self::Alt => VK_MENU_CODE,
            Self::RightAlt => VK_RMENU_CODE,
            Self::KeyCode(code) => code,
        }
    }

    #[allow(dead_code)] // Used by macOS keycode mapping and cross-platform tests.
    pub fn from_macos_keycode(code: u16) -> Self {
        match code {
            K_VK_SHIFT => Self::Shift,
            K_VK_RIGHT_SHIFT => Self::RightShift,
            K_VK_COMMAND => Self::Meta,
            K_VK_RIGHT_COMMAND => Self::RightMeta,
            K_VK_CONTROL => Self::Ctrl,
            K_VK_RIGHT_CONTROL => Self::RightCtrl,
            K_VK_OPTION => Self::Alt,
            K_VK_RIGHT_OPTION => Self::RightAlt,
            other => Self::KeyCode(other),
        }
    }

    #[allow(dead_code)] // Used by macOS dispatcher and cross-platform tests.
    pub(crate) fn to_macos_keycode(self) -> u16 {
        match self {
            Self::Shift => K_VK_SHIFT,
            Self::RightShift => K_VK_RIGHT_SHIFT,
            Self::Meta => K_VK_COMMAND,
            Self::RightMeta => K_VK_RIGHT_COMMAND,
            Self::Ctrl => K_VK_CONTROL,
            Self::RightCtrl => K_VK_RIGHT_CONTROL,
            Self::Alt => K_VK_OPTION,
            Self::RightAlt => K_VK_RIGHT_OPTION,
            Self::KeyCode(code) => code,
        }
    }
}

/// Platform seam for synthesizing a `KeyUp` event for a held key.
pub trait KeyReleaseDispatcher: Send + Sync {
    fn dispatch_key_up(&self, key: HeldKey) -> Result<(), String>;
}

/// Tracks keys currently held down by Computer Use and guarantees idempotent release.
#[derive(Default)]
pub struct HeldInputRelease {
    held: Mutex<BTreeSet<HeldKey>>,
}

impl HeldInputRelease {
    /// Records that Computer Use pressed and is currently holding `key`.
    #[allow(dead_code)] // Integration API invoked by the Computer Use input driver.
    pub fn mark_down(&self, key: HeldKey) {
        if let Ok(mut held) = self.held.lock() {
            held.insert(key);
        }
    }

    /// Records that Computer Use released `key` normally.
    #[allow(dead_code)] // Integration API invoked by the Computer Use input driver.
    pub fn mark_up(&self, key: HeldKey) {
        if let Ok(mut held) = self.held.lock() {
            held.remove(&key);
        }
    }

    /// Returns the number of keys currently tracked as held.
    pub fn count(&self) -> usize {
        self.held.lock().map(|held| held.len()).unwrap_or(0)
    }

    /// Returns a snapshot of currently held keys.
    #[cfg(test)]
    pub fn held_keys(&self) -> Vec<HeldKey> {
        self.held
            .lock()
            .map(|held| held.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Atomically drains all tracked held keys and dispatches a `KeyUp` for every one.
    ///
    /// Returns the keys whose `KeyUp` dispatch succeeded. Any key whose dispatch returns `Err`
    /// is logged and retained in the held set so `count()` remains accurate and a subsequent
    /// `release_all` retries only the unreleased keys. Strictly idempotent once all keys succeed.
    /// Recovers from a poisoned mutex so a prior panic can never leave OS modifiers stuck.
    pub fn release_all(&self, dispatcher: &dyn KeyReleaseDispatcher) -> Vec<HeldKey> {
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let keys: Vec<HeldKey> = std::mem::take(&mut *held).into_iter().collect();
        drop(held);

        let mut released = Vec::with_capacity(keys.len());
        let mut failed = Vec::new();
        for key in keys {
            match dispatcher.dispatch_key_up(key) {
                Ok(()) => released.push(key),
                Err(err) => {
                    tracing::warn!(
                        ?key,
                        error = %err,
                        "failed to dispatch key-up; retaining key in held set"
                    );
                    failed.push(key);
                }
            }
        }
        if !failed.is_empty() {
            let mut held = self
                .held
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for key in failed {
                held.insert(key);
            }
        }
        released
    }
}

/// Native OS `KeyUp` dispatcher (macOS `CGEvent`, Windows `SendInput`).
pub struct PlatformKeyReleaseDispatcher;

impl KeyReleaseDispatcher for PlatformKeyReleaseDispatcher {
    fn dispatch_key_up(&self, key: HeldKey) -> Result<(), String> {
        platform::dispatch_key_up(key)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::HeldKey;
    use std::ffi::c_void;

    type Boolean = u8;
    type CGEventRef = *mut c_void;
    type CGEventSourceRef = *const c_void;
    type CGKeyCode = u16;
    type CGEventTapLocation = u32;

    const K_CG_HID_EVENT_TAP: CGEventTapLocation = 0;
    const K_CG_EVENT_SOURCE_USER_DATA: u32 = 42;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> Boolean;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateKeyboardEvent(
            source: CGEventSourceRef,
            virtual_key: CGKeyCode,
            key_down: bool,
        ) -> CGEventRef;
        fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
        fn CGEventPost(tap: CGEventTapLocation, event: CGEventRef);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(value: *const c_void);
    }

    pub fn dispatch_key_up(key: HeldKey) -> Result<(), String> {
        // SAFETY: `AXIsProcessTrusted` takes no arguments and only reads the Accessibility grant.
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Ok(());
        }
        let code = key.to_macos_keycode();
        // SAFETY: passing null source asks CoreGraphics for the default source; non-null result
        // owns a +1 reference released immediately after `CGEventPost`.
        let event = unsafe { CGEventCreateKeyboardEvent(std::ptr::null(), code, false) };
        if event.is_null() {
            return Err("failed to create CGEvent keyboard up event".to_owned());
        }
        // SAFETY: `event` is a valid non-null CGEventRef created above; tag synthetic release.
        unsafe {
            CGEventSetIntegerValueField(
                event,
                K_CG_EVENT_SOURCE_USER_DATA,
                orbyn_contracts::ORBYN_SYNTHETIC_EVENT_TAG,
            );
            CGEventPost(K_CG_HID_EVENT_TAP, event);
            CFRelease(event.cast());
        }
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use super::HeldKey;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
        SendInput,
    };

    pub fn dispatch_key_up(key: HeldKey) -> Result<(), String> {
        let mut flags = KEYEVENTF_KEYUP;
        if matches!(
            key,
            HeldKey::Meta | HeldKey::RightMeta | HeldKey::RightCtrl | HeldKey::RightAlt
        ) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key.to_windows_vk(),
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: orbyn_contracts::ORBYN_SYNTHETIC_EVENT_TAG as usize,
                },
            },
        };
        // SAFETY: `input` is a properly initialized `INPUT` struct and count is 1.
        let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
        if sent == 0 {
            return Err("SendInput failed to dispatch key-up".to_owned());
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use super::HeldKey;

    pub fn dispatch_key_up(key: HeldKey) -> Result<(), String> {
        Err(format!(
            "key-up release for {key:?} is unsupported on this platform"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct RecordingDispatcher {
        released: Mutex<Vec<HeldKey>>,
    }

    impl KeyReleaseDispatcher for RecordingDispatcher {
        fn dispatch_key_up(&self, key: HeldKey) -> Result<(), String> {
            self.released.lock().unwrap().push(key);
            Ok(())
        }
    }

    #[test]
    fn releases_all_held_modifiers_and_keys_idempotently() {
        let tracker = HeldInputRelease::default();
        let dispatcher = RecordingDispatcher::default();

        tracker.mark_down(HeldKey::Shift);
        tracker.mark_down(HeldKey::Meta);
        tracker.mark_down(HeldKey::Ctrl);
        tracker.mark_down(HeldKey::Alt);
        tracker.mark_down(HeldKey::KeyCode(0x24));
        tracker.mark_up(HeldKey::Alt);

        assert_eq!(tracker.count(), 4);
        assert!(!tracker.held_keys().contains(&HeldKey::Alt));

        let first = tracker.release_all(&dispatcher);
        assert_eq!(first.len(), 4);
        assert!(first.contains(&HeldKey::Shift));
        assert!(first.contains(&HeldKey::Meta));
        assert!(first.contains(&HeldKey::Ctrl));
        assert!(first.contains(&HeldKey::KeyCode(0x24)));
        assert_eq!(tracker.count(), 0);
        assert_eq!(dispatcher.released.lock().unwrap().len(), 4);

        // Second release_all is strictly idempotent.
        let second = tracker.release_all(&dispatcher);
        assert!(second.is_empty());
        assert_eq!(dispatcher.released.lock().unwrap().len(), 4);
    }

    #[test]
    fn release_all_when_empty_dispatches_nothing() {
        let tracker = HeldInputRelease::default();
        let dispatcher = RecordingDispatcher::default();
        assert!(tracker.release_all(&dispatcher).is_empty());
        assert!(dispatcher.released.lock().unwrap().is_empty());
    }

    #[test]
    fn computer_safety_panic_stop_and_stop_release_tracked_held_keys() {
        use super::super::{ComputerSafety, ExecutionPhase};
        use std::sync::Arc;

        assert_eq!(HeldKey::from_windows_vk(0xA0), HeldKey::Shift);
        assert_eq!(HeldKey::from_windows_vk(0xA2), HeldKey::Ctrl);

        let spy = Arc::new(RecordingDispatcher::default());
        let safety = ComputerSafety::with_key_release_dispatcher(spy.clone());
        safety.mark_key_down(HeldKey::Shift);
        safety.mark_key_down(HeldKey::Alt);
        safety.mark_key_down(HeldKey::KeyCode(42));
        safety.mark_key_up(HeldKey::Alt);
        assert_eq!(safety.status().held_key_count, 2);

        let aborted = safety.panic_stop_inner(None);
        assert_eq!(
            (aborted.phase, aborted.held_key_count),
            (ExecutionPhase::Aborted, 0)
        );
        let released = spy.released.lock().unwrap().clone();
        assert_eq!(released.len(), 2);
        assert!(released.contains(&HeldKey::Shift));
        assert!(released.contains(&HeldKey::KeyCode(42)));

        safety.panic_stop_inner(None);
        assert_eq!(spy.released.lock().unwrap().len(), 2);

        safety.mark_key_down(HeldKey::Meta);
        safety.mark_key_up(HeldKey::Meta);
        assert_eq!(safety.status().held_key_count, 0);
        safety.mark_key_down(HeldKey::Ctrl);
        assert_eq!(safety.stop_with_app(None).held_key_count, 0);
        assert_eq!(spy.released.lock().unwrap().last(), Some(&HeldKey::Ctrl));
    }

    #[test]
    fn preserves_right_side_modifiers_for_windows_and_macos_keycodes() {
        assert_eq!(HeldKey::from_windows_vk(0x10), HeldKey::Shift);
        assert_eq!(HeldKey::from_windows_vk(0xA0), HeldKey::Shift);
        assert_eq!(HeldKey::from_windows_vk(0xA1), HeldKey::RightShift);
        assert_eq!(HeldKey::from_windows_vk(0x11), HeldKey::Ctrl);
        assert_eq!(HeldKey::from_windows_vk(0xA2), HeldKey::Ctrl);
        assert_eq!(HeldKey::from_windows_vk(0xA3), HeldKey::RightCtrl);
        assert_eq!(HeldKey::from_windows_vk(0x12), HeldKey::Alt);
        assert_eq!(HeldKey::from_windows_vk(0xA4), HeldKey::Alt);
        assert_eq!(HeldKey::from_windows_vk(0xA5), HeldKey::RightAlt);
        assert_eq!(HeldKey::from_windows_vk(0x5B), HeldKey::Meta);
        assert_eq!(HeldKey::from_windows_vk(0x5C), HeldKey::RightMeta);
        assert_eq!(HeldKey::from_windows_vk(0x41), HeldKey::KeyCode(0x41));

        assert_eq!(HeldKey::Shift.to_windows_vk(), 0x10);
        assert_eq!(HeldKey::RightShift.to_windows_vk(), 0xA1);
        assert_eq!(HeldKey::Ctrl.to_windows_vk(), 0x11);
        assert_eq!(HeldKey::RightCtrl.to_windows_vk(), 0xA3);
        assert_eq!(HeldKey::Alt.to_windows_vk(), 0x12);
        assert_eq!(HeldKey::RightAlt.to_windows_vk(), 0xA5);
        assert_eq!(HeldKey::Meta.to_windows_vk(), 0x5B);
        assert_eq!(HeldKey::RightMeta.to_windows_vk(), 0x5C);
        assert_eq!(HeldKey::KeyCode(0x41).to_windows_vk(), 0x41);

        assert_eq!(HeldKey::from_macos_keycode(56), HeldKey::Shift);
        assert_eq!(HeldKey::from_macos_keycode(60), HeldKey::RightShift);
        assert_eq!(HeldKey::from_macos_keycode(55), HeldKey::Meta);
        assert_eq!(HeldKey::from_macos_keycode(54), HeldKey::RightMeta);
        assert_eq!(HeldKey::from_macos_keycode(59), HeldKey::Ctrl);
        assert_eq!(HeldKey::from_macos_keycode(62), HeldKey::RightCtrl);
        assert_eq!(HeldKey::from_macos_keycode(58), HeldKey::Alt);
        assert_eq!(HeldKey::from_macos_keycode(61), HeldKey::RightAlt);
        assert_eq!(HeldKey::from_macos_keycode(12), HeldKey::KeyCode(12));

        assert_eq!(HeldKey::Shift.to_macos_keycode(), 56);
        assert_eq!(HeldKey::RightShift.to_macos_keycode(), 60);
        assert_eq!(HeldKey::Meta.to_macos_keycode(), 55);
        assert_eq!(HeldKey::RightMeta.to_macos_keycode(), 54);
        assert_eq!(HeldKey::Ctrl.to_macos_keycode(), 59);
        assert_eq!(HeldKey::RightCtrl.to_macos_keycode(), 62);
        assert_eq!(HeldKey::Alt.to_macos_keycode(), 58);
        assert_eq!(HeldKey::RightAlt.to_macos_keycode(), 61);
        assert_eq!(HeldKey::KeyCode(12).to_macos_keycode(), 12);
    }

    struct FailingOnceDispatcher {
        fail_keys: Mutex<BTreeSet<HeldKey>>,
        attempts: Mutex<Vec<HeldKey>>,
    }

    impl KeyReleaseDispatcher for FailingOnceDispatcher {
        fn dispatch_key_up(&self, key: HeldKey) -> Result<(), String> {
            self.attempts.lock().unwrap().push(key);
            if self.fail_keys.lock().unwrap().remove(&key) {
                return Err(format!("simulated SendInput UIPI error for {key:?}"));
            }
            Ok(())
        }
    }

    #[test]
    fn release_all_retains_failed_keys_and_retries_only_unreleased() {
        use super::super::ComputerSafety;
        use std::sync::Arc;

        let dispatcher = Arc::new(FailingOnceDispatcher {
            fail_keys: Mutex::new(BTreeSet::from([HeldKey::RightMeta, HeldKey::RightShift])),
            attempts: Mutex::new(Vec::new()),
        });
        let safety = ComputerSafety::with_key_release_dispatcher(dispatcher.clone());
        safety.mark_key_down(HeldKey::Shift);
        safety.mark_key_down(HeldKey::RightShift);
        safety.mark_key_down(HeldKey::RightMeta);
        assert_eq!(safety.status().held_key_count, 3);

        // First stop fails on RightShift and RightMeta; Shift succeeds, failed keys remain tracked.
        let status = safety.stop_with_app(None);
        assert_eq!(status.held_key_count, 2);

        // Second stop retries only the 2 retained failed keys and succeeds.
        let status = safety.stop_with_app(None);
        assert_eq!(status.held_key_count, 0);

        let attempts = dispatcher.attempts.lock().unwrap().clone();
        assert_eq!(
            attempts,
            vec![
                HeldKey::Shift,
                HeldKey::RightShift,
                HeldKey::RightMeta,
                HeldKey::RightShift,
                HeldKey::RightMeta,
            ]
        );
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn unsupported_platform_dispatcher_returns_error_and_retains_held_keys() {
        let err = PlatformKeyReleaseDispatcher
            .dispatch_key_up(HeldKey::RightCtrl)
            .expect_err("unsupported platform must not silently return Ok");
        assert!(
            err.contains("unsupported on this platform"),
            "unexpected error message: {err}"
        );

        let tracker = HeldInputRelease::default();
        tracker.mark_down(HeldKey::RightCtrl);
        let released = tracker.release_all(&PlatformKeyReleaseDispatcher);
        assert!(released.is_empty());
        assert_eq!(tracker.count(), 1);
        assert_eq!(tracker.held_keys(), vec![HeldKey::RightCtrl]);
    }
}
