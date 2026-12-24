//! Held-key tracker and guaranteed `KeyUp` release (`HeldInputRelease`).
//!
//! Ensures synthetic modifiers (`Shift`, `Meta`/`Cmd`, `Ctrl`, `Alt`) and keys held by
//! Computer Use are idempotently released on pause, abort, error, or window close so
//! OS modifiers are never left stuck.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Mutex;

/// A synthetic modifier or key that Computer Use may hold down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldKey {
    Shift,
    Meta,
    Ctrl,
    Alt,
    KeyCode(u16),
}

impl HeldKey {
    #[allow(dead_code)] // Used by Windows hook and cross-platform tests.
    pub fn from_windows_vk(vk: u16) -> Self {
        match vk {
            0x10 | 0xA0 | 0xA1 => Self::Shift,
            0x11 | 0xA2 | 0xA3 => Self::Ctrl,
            0x12 | 0xA4 | 0xA5 => Self::Alt,
            0x5B | 0x5C => Self::Meta,
            other => Self::KeyCode(other),
        }
    }

    #[allow(dead_code)] // Used by macOS key tracking and cross-platform tests.
    pub fn from_macos_keycode(code: u16) -> Self {
        match code {
            56 | 60 => Self::Shift,
            55 | 54 => Self::Meta,
            59 | 62 => Self::Ctrl,
            58 | 61 => Self::Alt,
            other => Self::KeyCode(other),
        }
    }

    #[allow(dead_code)] // Used by ComputerSafety synthetic key tracking.
    pub fn from_platform_key_code(code: u16) -> Self {
        #[cfg(windows)]
        {
            Self::from_windows_vk(code)
        }
        #[cfg(target_os = "macos")]
        {
            Self::from_macos_keycode(code)
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            Self::KeyCode(code)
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
    #[allow(dead_code)] // Integration API for diagnostics and tests.
    pub fn held_keys(&self) -> Vec<HeldKey> {
        self.held
            .lock()
            .map(|held| held.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Atomically drains all tracked held keys and dispatches a `KeyUp` for every one.
    ///
    /// Strictly idempotent: a subsequent call after `release_all` dispatches nothing.
    /// Recovers from a poisoned mutex so a prior panic can never leave OS modifiers stuck.
    pub fn release_all(&self, dispatcher: &dyn KeyReleaseDispatcher) -> Vec<HeldKey> {
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let keys: Vec<HeldKey> = std::mem::take(&mut *held).into_iter().collect();
        drop(held);
        for &key in &keys {
            let _ = dispatcher.dispatch_key_up(key);
        }
        keys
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

    // macOS virtual key codes (HIToolbox/Events.h)
    const K_VK_COMMAND: CGKeyCode = 55;
    const K_VK_SHIFT: CGKeyCode = 56;
    const K_VK_OPTION: CGKeyCode = 58;
    const K_VK_CONTROL: CGKeyCode = 59;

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

    fn key_code(key: HeldKey) -> CGKeyCode {
        match key {
            HeldKey::Shift => K_VK_SHIFT,
            HeldKey::Meta => K_VK_COMMAND,
            HeldKey::Ctrl => K_VK_CONTROL,
            HeldKey::Alt => K_VK_OPTION,
            HeldKey::KeyCode(code) => code,
        }
    }

    pub fn dispatch_key_up(key: HeldKey) -> Result<(), String> {
        // SAFETY: `AXIsProcessTrusted` takes no arguments and only reads the Accessibility grant.
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Ok(());
        }
        let code = key_code(key);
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
        SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_SHIFT,
    };

    fn virtual_key(key: HeldKey) -> u16 {
        match key {
            HeldKey::Shift => VK_SHIFT,
            HeldKey::Meta => VK_LWIN,
            HeldKey::Ctrl => VK_CONTROL,
            HeldKey::Alt => VK_MENU,
            HeldKey::KeyCode(code) => code,
        }
    }

    pub fn dispatch_key_up(key: HeldKey) -> Result<(), String> {
        let mut flags = KEYEVENTF_KEYUP;
        if matches!(key, HeldKey::Meta) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: virtual_key(key),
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

    pub fn dispatch_key_up(_key: HeldKey) -> Result<(), String> {
        Ok(())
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
        assert_eq!(HeldKey::from_macos_keycode(55), HeldKey::Meta);

        let spy = Arc::new(RecordingDispatcher::default());
        let safety = ComputerSafety::with_key_release_dispatcher(spy.clone());
        safety.mark_key_down(HeldKey::Shift);
        safety.mark_key_down(HeldKey::Alt);
        safety.record_synthetic_key(42);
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
        assert!(released.contains(&HeldKey::from_platform_key_code(42)));

        safety.panic_stop_inner(None);
        assert_eq!(spy.released.lock().unwrap().len(), 2);

        safety.record_synthetic_key(55);
        safety.release_synthetic_key(55);
        assert_eq!(safety.status().held_key_count, 0);
        safety.mark_key_down(HeldKey::Ctrl);
        assert_eq!(safety.stop_with_app(None).held_key_count, 0);
        assert_eq!(spy.released.lock().unwrap().last(), Some(&HeldKey::Ctrl));
    }
}
