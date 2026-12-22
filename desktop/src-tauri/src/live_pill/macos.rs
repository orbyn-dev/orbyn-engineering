//! macOS non-activating floating panel configuration and anti-self-click filter for `live-pill`.
//!
//! Configures the underlying `NSWindow` / `NSPanel` so it floats above full-screen apps without
//! stealing focus, never hides on app deactivation, is excluded from `ScreenCaptureKit` capture
//! (`NSWindowSharingNone`), and drops synthetic `CGEvent`s tagged with `ORBYN_SYNTHETIC_EVENT_TAG`
//! targeted at the pill window so the agent can never click its own consent, mute, or end controls.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, msg_send};
use objc2_app_kit::{
    NSEvent, NSEventMask, NSPanel, NSWindow, NSWindowCollectionBehavior, NSWindowSharingType,
    NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol};
use tauri::WebviewWindow;

/// Floating/status window level (`NSStatusWindowLevel` = 25) so the pill stays above normal and
/// full-screen windows without activating the app.
pub const LIVE_PILL_WINDOW_LEVEL: isize = 25;

/// `kCGEventSourceUserData` field index read via `CGEventGetIntegerValueField`.
pub const K_CG_EVENT_SOURCE_USER_DATA: u32 = 42;

/// Cross-process tag (`"ORBYNSYN"`) written by `orbyn-computer` onto synthetic `CGEvent`s.
pub const ORBYN_SYNTHETIC_EVENT_TAG: i64 = 0x4F52_4259_4E53_594E;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
}

/// Platform status flags reported after configuring the native macOS window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MacPanelStatus {
    pub non_activating: bool,
    pub screen_capture_excluded: bool,
    pub anti_self_click_installed: bool,
    pub window_number: isize,
}

/// Computes the target `NSWindowCollectionBehavior` for the always-on-top pill.
pub fn live_pill_collection_behavior() -> NSWindowCollectionBehavior {
    NSWindowCollectionBehavior::CanJoinAllSpaces
        | NSWindowCollectionBehavior::FullScreenAuxiliary
        | NSWindowCollectionBehavior::IgnoresCycle
}

/// Computes the target `NSWindowStyleMask`.
///
/// `NSWindowStyleMask::NonactivatingPanel` is only valid on `NSPanel` instances (AppKit raises
/// `NSInternalInconsistencyException` if set on a plain `NSWindow`), so non-panel windows stay
/// borderless and rely on `focusable(false)` + `orderFrontRegardless`.
pub fn apply_panel_style_mask(current: NSWindowStyleMask, is_panel: bool) -> NSWindowStyleMask {
    if is_panel {
        current | NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel
    } else {
        NSWindowStyleMask::Borderless
    }
}

/// Event mask intercepted by the local anti-self-click `NSEvent` monitor.
pub fn anti_self_click_event_mask() -> NSEventMask {
    NSEventMask::LeftMouseDown
        | NSEventMask::LeftMouseUp
        | NSEventMask::RightMouseDown
        | NSEventMask::RightMouseUp
        | NSEventMask::OtherMouseDown
        | NSEventMask::OtherMouseUp
        | NSEventMask::LeftMouseDragged
        | NSEventMask::RightMouseDragged
        | NSEventMask::OtherMouseDragged
        | NSEventMask::ScrollWheel
        | NSEventMask::KeyDown
        | NSEventMask::KeyUp
        | NSEventMask::FlagsChanged
}

/// Pure predicate for the anti-self-click filter: drops any mouse/key event targeting the
/// `live-pill` window whose `CGEvent` user-data field carries `ORBYN_SYNTHETIC_EVENT_TAG`.
pub fn should_drop_synthetic_event(
    target_window_number: isize,
    event_window_number: isize,
    cg_event_user_data: i64,
) -> bool {
    target_window_number > 0
        && event_window_number == target_window_number
        && cg_event_user_data == ORBYN_SYNTHETIC_EVENT_TAG
}

struct SendMonitor(Retained<AnyObject>);

// SAFETY: `SendMonitor` is only created, inspected, and passed to `NSEvent::removeMonitor` on the
// macOS main thread via `app.run_on_main_thread`.
unsafe impl Send for SendMonitor {}

/// Owns the local `NSEvent` monitor handle and the live pill's active `NSWindow.windowNumber`.
#[derive(Default)]
pub struct MacLivePillMonitor {
    target_window_number: Arc<AtomicIsize>,
    monitor: Mutex<Option<SendMonitor>>,
}

impl MacLivePillMonitor {
    /// Updates the tracked `live-pill` window number and ensures the local `NSEvent` monitor is
    /// installed on the main thread. Returns `true` when the monitor is active.
    pub fn ensure_installed(&self, window_number: isize) -> bool {
        if window_number <= 0 {
            self.target_window_number.store(0, Ordering::SeqCst);
            return false;
        }
        self.target_window_number
            .store(window_number, Ordering::SeqCst);
        let Ok(mut slot) = self.monitor.lock() else {
            return false;
        };
        if slot.is_some() {
            return true;
        }
        let target = Arc::clone(&self.target_window_number);
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            let tracked = target.load(Ordering::SeqCst);
            if tracked <= 0 {
                return event.as_ptr();
            }
            // SAFETY: AppKit passes a valid non-null `NSEvent` reference for the duration of the
            // local monitor callback on the main thread.
            let event_ref = unsafe { event.as_ref() };
            let event_window_number = event_ref.windowNumber();
            if event_window_number != tracked {
                return event.as_ptr();
            }
            // SAFETY: `-[NSEvent CGEvent]` returns a borrowed `CGEventRef` (or null) valid for the
            // lifetime of `event_ref`.
            let cg_event: *mut c_void = unsafe { msg_send![event_ref, CGEvent] };
            if !cg_event.is_null() {
                // SAFETY: `cg_event` is non-null and borrowed from the live `NSEvent`.
                let user_data =
                    unsafe { CGEventGetIntegerValueField(cg_event, K_CG_EVENT_SOURCE_USER_DATA) };
                if should_drop_synthetic_event(tracked, event_window_number, user_data) {
                    return std::ptr::null_mut();
                }
            }
            event.as_ptr()
        });
        // SAFETY: Called on the macOS main thread while `NSApplication` is running.
        let handle = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                anti_self_click_event_mask(),
                &block,
            )
        };
        if let Some(handle) = handle {
            *slot = Some(SendMonitor(handle));
            true
        } else {
            false
        }
    }

    /// Removes the local `NSEvent` monitor (must be called on the main thread).
    pub fn remove(&self) {
        self.target_window_number.store(0, Ordering::SeqCst);
        let Ok(mut slot) = self.monitor.lock() else {
            return;
        };
        if let Some(SendMonitor(handle)) = slot.take() {
            // SAFETY: `handle` was returned by `addLocalMonitorForEventsMatchingMask_handler` and
            // is removed on the macOS main thread.
            unsafe { NSEvent::removeMonitor(&handle) };
        }
    }

    /// Removes the monitor synchronously when already executing on the macOS main thread.
    /// Returns `true` if cleanup ran on the main thread, or `false` if the caller should dispatch
    /// to the main thread instead.
    pub fn remove_if_on_main_thread(&self) -> bool {
        if MainThreadMarker::new().is_some() {
            self.remove();
            true
        } else {
            false
        }
    }
}

impl Drop for MacLivePillMonitor {
    fn drop(&mut self) {
        let _ = self.remove_if_on_main_thread();
    }
}

/// Applies non-activating floating panel behavior, ScreenCaptureKit exclusion, and the
/// anti-self-click `NSEvent` monitor to the `live-pill` window. Must run on the main thread.
pub fn configure_window(
    window: &WebviewWindow,
    monitor: &MacLivePillMonitor,
) -> Result<MacPanelStatus, &'static str> {
    let raw = window.ns_window().map_err(|_| "unavailable")?;
    if raw.is_null() {
        return Err("unavailable");
    }
    // SAFETY: `window.ns_window()` returns a valid `NSWindow*` owned by Tauri on the main thread.
    let ns_window: &NSWindow = unsafe { &*(raw as *const NSWindow) };

    let is_panel = ns_window.isKindOfClass(NSPanel::class());
    let next_mask = apply_panel_style_mask(ns_window.styleMask(), is_panel);
    ns_window.setStyleMask(next_mask);
    if is_panel {
        // SAFETY: `isKindOfClass(NSPanel::class())` confirmed the window is an `NSPanel`.
        let panel: &NSPanel = unsafe { &*(raw as *const NSPanel) };
        panel.setFloatingPanel(true);
        panel.setBecomesKeyOnlyIfNeeded(true);
    }

    ns_window.setLevel(LIVE_PILL_WINDOW_LEVEL);
    ns_window.setHidesOnDeactivate(false);
    ns_window.setCollectionBehavior(live_pill_collection_behavior());
    ns_window.setSharingType(NSWindowSharingType::None);
    ns_window.setHasShadow(false);
    ns_window.setOpaque(false);
    ns_window.setMovableByWindowBackground(false);

    let window_number = ns_window.windowNumber();
    let anti_self_click_installed = if window_number > 0 {
        monitor.ensure_installed(window_number)
    } else {
        false
    };
    if !anti_self_click_installed {
        eprintln!(
            "live_pill: macOS anti-self-click NSEvent monitor inactive (window_number={window_number})"
        );
    }

    // Truthfully report whether `NSWindowStyleMask::NonactivatingPanel` was applied. Plain
    // `NSWindow` subclasses (such as tao's `TaoWindow`) cannot take `NonactivatingPanel` and
    // rely on `focusable(false)` + `orderFrontRegardless` instead.
    Ok(MacPanelStatus {
        non_activating: is_panel,
        screen_capture_excluded: true,
        anti_self_click_installed,
        window_number,
    })
}

/// Brings the `live-pill` window to the front without activating the application or stealing focus.
pub fn show_no_activate(window: &WebviewWindow) {
    if let Ok(raw) = window.ns_window()
        && !raw.is_null()
    {
        // SAFETY: `window.ns_window()` returns a valid `NSWindow*` on the main thread.
        let ns_window: &NSWindow = unsafe { &*(raw as *const NSWindow) };
        ns_window.setLevel(LIVE_PILL_WINDOW_LEVEL);
        ns_window.orderFrontRegardless();
        return;
    }
    let _ = window.show();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_events_targeting_live_pill_are_dropped_while_human_and_other_window_events_pass() {
        assert!(should_drop_synthetic_event(
            42,
            42,
            ORBYN_SYNTHETIC_EVENT_TAG
        ));
        // Real human click on the pill (user data = 0) passes through.
        assert!(!should_drop_synthetic_event(42, 42, 0));
        // Synthetic click on another window passes through.
        assert!(!should_drop_synthetic_event(
            42,
            99,
            ORBYN_SYNTHETIC_EVENT_TAG
        ));
        // Untracked / closed pill window drops nothing.
        assert!(!should_drop_synthetic_event(
            0,
            0,
            ORBYN_SYNTHETIC_EVENT_TAG
        ));
        assert!(!should_drop_synthetic_event(
            -1,
            -1,
            ORBYN_SYNTHETIC_EVENT_TAG
        ));
    }

    #[test]
    fn panel_style_mask_only_sets_nonactivating_panel_bit_for_nspanel_instances() {
        let base = NSWindowStyleMask::Borderless;
        let for_panel = apply_panel_style_mask(base, true);
        assert!(for_panel.contains(NSWindowStyleMask::NonactivatingPanel));
        assert!(for_panel.contains(NSWindowStyleMask::Borderless));

        let for_plain_window = apply_panel_style_mask(NSWindowStyleMask::Titled, false);
        assert!(!for_plain_window.contains(NSWindowStyleMask::NonactivatingPanel));
        assert_eq!(for_plain_window, NSWindowStyleMask::Borderless);
    }

    #[test]
    fn collection_behavior_joins_all_spaces_fullscreen_auxiliary_and_ignores_cycle() {
        let behavior = live_pill_collection_behavior();
        assert!(behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces));
        assert!(behavior.contains(NSWindowCollectionBehavior::FullScreenAuxiliary));
        assert!(behavior.contains(NSWindowCollectionBehavior::IgnoresCycle));
    }

    #[test]
    fn anti_self_click_mask_covers_mouse_and_keyboard_inputs() {
        let mask = anti_self_click_event_mask();
        assert!(mask.contains(NSEventMask::LeftMouseDown));
        assert!(mask.contains(NSEventMask::RightMouseDown));
        assert!(mask.contains(NSEventMask::KeyDown));
        assert!(mask.contains(NSEventMask::KeyUp));
        assert_eq!(LIVE_PILL_WINDOW_LEVEL, 25);
        assert_eq!(K_CG_EVENT_SOURCE_USER_DATA, 42);
        assert_eq!(ORBYN_SYNTHETIC_EVENT_TAG, 0x4F52_4259_4E53_594E);
    }

    #[test]
    fn ensure_installed_refuses_non_positive_window_numbers() {
        let monitor = MacLivePillMonitor::default();
        assert!(!monitor.ensure_installed(0));
        assert!(!monitor.ensure_installed(-1));
    }
}
