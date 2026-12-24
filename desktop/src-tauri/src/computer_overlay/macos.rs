//! Native macOS non-activating, click-through `NSPanel` for `DesktopDrawingOverlay` at
//! `desktop_coord::window_levels::COMPUTER_OVERLAY` (`10`), with `CanJoinAllSpaces |
//! FullScreenAuxiliary | IgnoresCycle`, `NSWindowSharingType::None`, and `ignoresMouseEvents`.

#![cfg(target_os = "macos")]

use super::types::OverlayDisplayBounds;
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBackingStoreType, NSColor, NSPanel, NSResponder, NSScreen,
    NSWindow, NSWindowCollectionBehavior, NSWindowSharingType, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSPoint, NSRect, NSSize};
use std::cell::RefCell;
use tauri::WebviewWindow;

pub const OVERLAY_WINDOW_LEVEL: isize = crate::desktop_coord::window_levels::COMPUTER_OVERLAY;
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CgRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(display: u32) -> CgRect;
}
pub fn overlay_style_mask() -> NSWindowStyleMask {
    NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel
}
pub fn overlay_collection_behavior() -> NSWindowCollectionBehavior {
    NSWindowCollectionBehavior::CanJoinAllSpaces
        | NSWindowCollectionBehavior::FullScreenAuxiliary
        | NSWindowCollectionBehavior::IgnoresCycle
}
pub fn appkit_rect_from_top_left(b: OverlayDisplayBounds, primary_h: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(b.x, primary_h - (b.y + b.height)),
        NSSize::new(b.width.max(1.0), b.height.max(1.0)),
    )
}

define_class!(
    // SAFETY: Main-thread click-through `NSPanel` subclass that never becomes key or main; no Drop.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbynComputerOverlayPanel"]
    struct OrbynComputerOverlayPanel;
    unsafe impl NSObjectProtocol for OrbynComputerOverlayPanel {}
    impl OrbynComputerOverlayPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool { false }
        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool { false }
    }
);

impl OrbynComputerOverlayPanel {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        // SAFETY: Designated `NSPanel` initializer invoked strictly on the macOS main thread.
        unsafe {
            msg_send![super(this), initWithContentRect: frame, styleMask: overlay_style_mask(), backing: NSBackingStoreType::Buffered, defer: false]
        }
    }
}

thread_local! {
    static OVERLAY_PANEL: RefCell<Option<(usize, Retained<OrbynComputerOverlayPanel>)>> = const { RefCell::new(None) };
}

fn configure_panel(panel: &OrbynComputerOverlayPanel) {
    // SAFETY: Panel lifetime is managed by Rust `Retained<Self>` in `OVERLAY_PANEL`.
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setFloatingPanel(true);
    panel.setBecomesKeyOnlyIfNeeded(true);
    panel.setLevel(OVERLAY_WINDOW_LEVEL);
    panel.setHidesOnDeactivate(false);
    panel.setCollectionBehavior(overlay_collection_behavior());
    panel.setSharingType(NSWindowSharingType::None);
    panel.setIgnoresMouseEvents(true);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    panel.setMovableByWindowBackground(false);
}

pub fn show_overlay_panel(window: &WebviewWindow, bounds: OverlayDisplayBounds) {
    let (Some(mtm), Ok(raw)) = (MainThreadMarker::new(), window.ns_window()) else {
        let _ = window.show();
        return;
    };
    if raw.is_null() {
        let _ = window.show();
        return;
    }
    let host_ptr = raw as usize;
    // SAFETY: `window.ns_window()` returns a valid `NSWindow*` owned by Tauri on the main thread.
    let ns_window: &NSWindow = unsafe { &*raw.cast::<NSWindow>() };
    ns_window.setSharingType(NSWindowSharingType::None);
    ns_window.setIgnoresMouseEvents(true);
    ns_window.orderOut(None);

    let ph = NSScreen::screens(mtm)
        .firstObject()
        .map(|s| s.frame().size.height)
        .filter(|h| h.is_finite() && *h > 0.0)
        .unwrap_or_else(|| {
            // SAFETY: Pure thread-safe CoreGraphics display bounds query fallback.
            let h = unsafe { CGDisplayBounds(CGMainDisplayID()) }.h;
            if h.is_finite() && h > 0.0 { h } else { 900.0 }
        });
    let frame = appkit_rect_from_top_left(bounds, ph);
    OVERLAY_PANEL.with(|slot| {
        let mut g = slot.borrow_mut();
        if g.as_ref().is_none_or(|(p, _)| *p != host_ptr) {
            if let Some((_, old)) = g.take() {
                old.setContentView(None);
                old.orderOut(None);
                old.close();
            }
            let panel = OrbynComputerOverlayPanel::new(mtm, frame);
            configure_panel(&panel);
            if let Some(view) = ns_window.contentView() {
                panel.setContentView(Some(&view));
            }
            *g = Some((host_ptr, panel));
        }
        let Some((_, panel)) = g.as_ref() else { return };
        configure_panel(panel);
        panel.setFrame_display(frame, true);
        if let Some(view) = panel.contentView() {
            let local = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);
            view.setFrame(local);
            let resize = NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable;
            view.setAutoresizingMask(resize);
            for sub in view.subviews().iter() {
                sub.setFrame(local);
            }
        }
        panel.orderFrontRegardless();
    });
}

pub fn hide_overlay_panel(window: &WebviewWindow) {
    OVERLAY_PANEL.with(|slot| {
        if let Some((_, p)) = slot.borrow().as_ref() {
            p.orderOut(None);
        }
    });
    let _ = window.hide();
}

pub fn destroy_overlay_panel(window: &WebviewWindow) {
    let raw_ok = window.ns_window().ok().filter(|r| !r.is_null());
    OVERLAY_PANEL.with(|slot| {
        if let Some((ptr, panel)) = slot.take() {
            if let Some(view) = panel.contentView() {
                panel.setContentView(None);
                if let Some(raw) = raw_ok.filter(|r| *r as usize == ptr) {
                    // SAFETY: `raw` is the live Tauri `NSWindow*` on the main thread.
                    unsafe { &*raw.cast::<NSWindow>() }.setContentView(Some(&view));
                }
            }
            panel.orderOut(None);
            panel.close();
        }
    });
    let _ = window.destroy();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_panel_level_mask_collection_and_multi_monitor_appkit_rects() {
        use crate::desktop_coord::window_levels as wl;
        assert_eq!(OVERLAY_WINDOW_LEVEL, wl::COMPUTER_OVERLAY);
        const {
            assert!(wl::QUICK_LAUNCHER < OVERLAY_WINDOW_LEVEL);
            assert!(OVERLAY_WINDOW_LEVEL < wl::POINT_AND_CHAT);
            assert!(OVERLAY_WINDOW_LEVEL < wl::LIVE_PILL);
        };
        let m = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let b = NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle;
        assert!(overlay_style_mask().contains(m) && overlay_collection_behavior().contains(b));
        for (x, y, w, h, ex, ey) in [
            (0.0, 0.0, 1440.0, 900.0, 0.0, 0.0),
            (1440.0, 0.0, 2560.0, 1440.0, 1440.0, -540.0),
            (-1920.0, -180.0, 1920.0, 1080.0, -1920.0, 0.0),
            (0.0, -1080.0, 1920.0, 1080.0, 0.0, 900.0),
        ] {
            let d = OverlayDisplayBounds {
                x,
                y,
                width: w,
                height: h,
            };
            let r = appkit_rect_from_top_left(d, 900.0);
            assert_eq!(
                (r.origin.x, r.origin.y, r.size.width, r.size.height),
                (ex, ey, w, h)
            );
        }
    }
}
