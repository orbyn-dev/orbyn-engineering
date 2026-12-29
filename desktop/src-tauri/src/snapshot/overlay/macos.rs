//! Native macOS full-screen interactive Point & Chat selection overlay (`NSPanel` + `NSView`).
//! Spawns one coordinated borderless transparent panel per connected `NSScreen` so the user can
//! hover, click, or drag on any display, and activates cleanly for modal `Esc` handling.

#![cfg(target_os = "macos")]

mod accessibility;
mod precision;
use precision::Preview;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSBackingStoreType, NSBezierPath, NSColor,
    NSCursor, NSEvent, NSEventMask, NSPanel, NSResponder, NSRunningApplication, NSTrackingArea,
    NSTrackingAreaOptions, NSView, NSWindingRule, NSWindow, NSWindowCollectionBehavior,
    NSWindowSharingType, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSRect};
use tauri::AppHandle;

use super::macos_windows::{
    all_screens_for_overlay, clamp_rect, draw_pill_clamped, frontmost_other_app, ns_rect, rgba,
    snapshot_window_candidates,
};
use super::region::Drag;
use super::{
    Point, Rect, SelectionOutcome, WindowCandidate, appkit_point_to_cg, cg_rect_to_view_local,
    format_dimensions_badge, format_hover_pill, pick_hovered_window, recv_outcome_with_stop,
    view_local_rect_to_cg,
};

pub const OVERLAY_WINDOW_LEVEL: isize = crate::desktop_coord::window_levels::POINT_AND_CHAT;
const ESC_KEY_CODE: u16 = 53;
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(50);

static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

struct SessionShared {
    session_id: u64,
    primary_height: f64,
    self_pid: i32,
    excluded_apps: Vec<String>,
    candidates: Vec<WindowCandidate>,
    active_screen: Cell<usize>,
    hovered: RefCell<Option<WindowCandidate>>,
    keyboard_point: Cell<Option<Point>>,
    preview: Cell<Preview>,
    await_option_release: Cell<bool>,
    sender: RefCell<Option<mpsc::Sender<SelectionOutcome>>>,
}

struct LiveOverlay {
    panels: Vec<(
        Retained<OrbynPointAndChatPanel>,
        Retained<OrbynSelectionView>,
    )>,
    key_monitor: Option<Retained<AnyObject>>,
    previous_app: Option<Retained<NSRunningApplication>>,
    shared: Rc<SessionShared>,
}

thread_local! {
    static LIVE_OVERLAYS: RefCell<HashMap<u64, LiveOverlay>> = RefCell::new(HashMap::new());
}

/// Borderless modal panel mask (without `NonactivatingPanel` so activating the overlay grants
/// key focus and delivers `Esc` even when triggered from a background app via global shortcut).
pub fn overlay_style_mask() -> NSWindowStyleMask {
    NSWindowStyleMask::Borderless
}

pub fn overlay_collection_behavior() -> NSWindowCollectionBehavior {
    NSWindowCollectionBehavior::CanJoinAllSpaces
        | NSWindowCollectionBehavior::FullScreenAuxiliary
        | NSWindowCollectionBehavior::IgnoresCycle
}

define_class!(
    // SAFETY: Main-thread `NSPanel` subclass allowing borderless key focus for `Esc`; no Drop.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbynPointAndChatPanel"]
    struct OrbynPointAndChatPanel;
    unsafe impl NSObjectProtocol for OrbynPointAndChatPanel {}
    impl OrbynPointAndChatPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }
        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            false
        }
    }
);

impl OrbynPointAndChatPanel {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        // SAFETY: Designated `NSPanel` initializer invoked on the macOS main thread.
        unsafe {
            msg_send![
                super(this),
                initWithContentRect: frame,
                styleMask: overlay_style_mask(),
                backing: NSBackingStoreType::Buffered,
                defer: false
            ]
        }
    }
}

struct SelectionIvars {
    screen_index: usize,
    screen_frame: Rect,
    monitor_scale: f64,
    shared: Rc<SessionShared>,
    drag: Cell<Option<Drag>>,
}

define_class!(
    // SAFETY: Main-thread `NSView` subclass with `RefCell` state and no custom Drop.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbynPointAndChatSelectionView"]
    #[ivars = SelectionIvars]
    struct OrbynSelectionView;
    unsafe impl NSObjectProtocol for OrbynSelectionView {}
    impl OrbynSelectionView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }
        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            self.addCursorRect_cursor(self.bounds(), &NSCursor::crosshairCursor());
        }
        #[unsafe(method(cursorUpdate:))]
        fn cursor_update(&self, _: &NSEvent) {
            NSCursor::crosshairCursor().set();
        }
        #[unsafe(method(keyDown:))]
        fn key_down(&self, ev: &NSEvent) {
            if ev.keyCode() == ESC_KEY_CODE {
                finish_session(&self.ivars().shared, SelectionOutcome::Cancelled);
            }
        }
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _: Option<&AnyObject>) {
            finish_session(&self.ivars().shared, SelectionOutcome::Cancelled);
        }
        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _: &NSEvent) {
            finish_session(&self.ivars().shared, SelectionOutcome::Cancelled);
        }
        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, _: &NSEvent) {
            // VoiceOver uses Control+Option. Changing modifiers alone must not
            // replace a keyboard choice with the window under a stationary pointer.
            // Mouse movement or a new click explicitly returns to pointer targeting.
            if self.ivars().shared.keyboard_point.get().is_none() {
                self.refresh_modifiers();
            }
        }
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, ev: &NSEvent) {
            let p = self.convertPoint_fromView(ev.locationInWindow(), None);
            self.update_hover(Point::new(p.x, p.y));
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, ev: &NSEvent) {
            let p = self.convertPoint_fromView(ev.locationInWindow(), None);
            let pt = Point::new(p.x, p.y);
            let before = self.ivars().shared.preview.get();
            self.update_hover(pt);
            if before != self.ivars().shared.preview.get() {
                self.ivars().shared.preview.set(Preview::Element(None));
            }
            self.ivars().drag.set(Some(Drag::new(pt)));
            self.setNeedsDisplay(true);
        }
        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, ev: &NSEvent) {
            let p = self.convertPoint_fromView(ev.locationInWindow(), None);
            let cur = Point::new(p.x, p.y);
            let drag = &self.ivars().drag;
            drag.set(drag.get().map(|d| d.moved(cur)));
            self.setNeedsDisplay(true);
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, ev: &NSEvent) {
            let p = self.convertPoint_fromView(ev.locationInWindow(), None);
            let end = Point::new(p.x, p.y);
            let Some(drag) = self.ivars().drag.take() else { return };
            let drag = drag.moved(end);
            let shared = &self.ivars().shared;
            if let Some(vr) = drag.marquee() {
                let cg = view_local_rect_to_cg(vr, self.ivars().screen_frame, shared.primary_height);
                if let Some(blocked) = super::protected_overlap(cg, &shared.candidates, shared.self_pid, &shared.excluded_apps) {
                    return finish_session(shared, blocked);
                }
                let pinned = match super::region::pin(cg, &precision::inventory(shared), shared.self_pid,
                    &|id, name| orbyn_contracts::is_protected_app(id, name, &shared.excluded_apps)) {
                    Ok(pinned) => pinned,
                    Err(blocked) => return finish_session(shared, blocked.into()),
                };
                finish_session(
                    shared,
                    SelectionOutcome::Region {
                        pinned,
                        display_x: cg.x,
                        display_y: cg.y,
                        width: cg.width,
                        height: cg.height,
                        monitor_scale: self.ivars().monitor_scale,
                    },
                );
                return;
            }
            if drag.is_click() {
                self.commit_click(end, ev);
            } else {
                self.setNeedsDisplay(true);
            }
        }
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            self.paint_overlay();
        }
    }
);

impl OrbynSelectionView {
    fn new(mtm: MainThreadMarker, frame: NSRect, ivars: SelectionIvars) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(ivars);
        // SAFETY: Designated `NSView` initializer on the main thread.
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        let opts = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect
            | NSTrackingAreaOptions::CursorUpdate;
        // SAFETY: `view` is a live `NSView` owning the tracking area on the main thread.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                frame,
                opts,
                Some(&view),
                None,
            )
        };
        view.addTrackingArea(&area);
        view
    }

    fn update_hover(&self, local: Point) {
        let shared = &self.ivars().shared;
        shared.keyboard_point.set(None);
        let prev_screen = shared.active_screen.replace(self.ivars().screen_index);
        if prev_screen != self.ivars().screen_index
            && let Some(window) = self.window()
        {
            window.makeKeyWindow();
            let _ = window.makeFirstResponder(Some(self));
        }
        let global = Point::new(
            self.ivars().screen_frame.x + local.x,
            self.ivars().screen_frame.y + local.y,
        );
        let next = pick_hovered_window(
            appkit_point_to_cg(global, shared.primary_height),
            &shared.candidates,
            shared.self_pid,
            &shared.excluded_apps,
        )
        .cloned();
        let preview = self.preview(
            appkit_point_to_cg(global, shared.primary_height),
            next.as_ref(),
        );
        let changed = shared.preview.replace(preview) != preview
            || prev_screen != self.ivars().screen_index
            || shared.hovered.borrow().as_ref().map(|w| w.window_id)
                != next.as_ref().map(|w| w.window_id);
        *shared.hovered.borrow_mut() = next;
        if changed {
            repaint_session(shared.session_id);
        }
    }

    fn paint_overlay(&self) {
        let bounds = self.bounds();
        let vr = Rect::new(0.0, 0.0, bounds.size.width, bounds.size.height);
        let shared = &self.ivars().shared;
        let is_active_screen = shared.active_screen.get() == self.ivars().screen_index;
        let drag = self.ivars().drag.get();
        let marquee = drag.and_then(Drag::marquee);
        let highlight = marquee.map(|r| (r, true)).or_else(|| {
            if !is_active_screen || drag.is_some_and(|d| !d.is_click()) {
                return None;
            }
            shared.hovered.borrow().as_ref().and_then(|w| {
                let local = cg_rect_to_view_local(
                    shared.preview.get().bounds(w.bounds)?,
                    self.ivars().screen_frame,
                    shared.primary_height,
                );
                Some((clamp_rect(local, vr), false))
            })
        });

        let backdrop = NSBezierPath::bezierPathWithRect(bounds);
        if let Some((rect, is_marquee)) = highlight
            && rect.is_valid()
        {
            let rad = if is_marquee { 4.0 } else { 10.0 };
            backdrop.appendBezierPath(&NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                ns_rect(rect),
                rad,
                rad,
            ));
            backdrop.setWindingRule(NSWindingRule::EvenOdd);
        }
        rgba([0.0, 0.0, 0.0, 0.22]).setFill();
        backdrop.fill();

        if let Some((rect, is_marquee)) = highlight
            && rect.is_valid()
        {
            let rad = if is_marquee { 4.0 } else { 10.0 };
            let frame =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ns_rect(rect), rad, rad);
            rgba([0.231, 0.510, 0.965, if is_marquee { 0.08 } else { 0.04 }]).setFill();
            frame.fill();
            rgba([1.0, 1.0, 1.0, 0.55]).setStroke();
            frame.setLineWidth(3.5);
            frame.stroke();
            rgba([0.231, 0.510, 0.965, 0.96]).setStroke();
            frame.setLineWidth(2.0);
            frame.stroke();
            if is_marquee {
                let badge =
                    format_dimensions_badge(rect.width, rect.height, self.ivars().monitor_scale);
                draw_pill_clamped(&badge, 12.0, Some(rect), vr);
                return;
            }
        }
        if is_active_screen {
            let app_name = shared.hovered.borrow().as_ref().map(|w| w.app_name.clone());
            draw_pill_clamped(
                &shared.preview.get().hint(app_name.as_deref()),
                12.5,
                None,
                vr,
            );
        }
    }
}

fn repaint_session(session_id: u64) {
    LIVE_OVERLAYS.with(|m| {
        if let Some(entry) = m.borrow().get(&session_id) {
            for (_, view) in &entry.panels {
                view.setNeedsDisplay(true);
            }
        }
    });
}

fn finish_session(shared: &Rc<SessionShared>, outcome: SelectionOutcome) {
    let Some(tx) = shared.sender.borrow_mut().take() else {
        return;
    };
    let restore_prev = matches!(
        outcome,
        SelectionOutcome::Cancelled
            | SelectionOutcome::UnverifiedRegion
            | SelectionOutcome::Excluded { .. }
    );
    // Keep `_entry` alive on stack until after `finish_session` returns so calling views stay valid.
    let _entry = LIVE_OVERLAYS.with(|m| m.borrow_mut().remove(&shared.session_id));
    if let Some(ref entry) = _entry {
        teardown_overlay(entry, restore_prev);
    }
    let _ = tx.send(outcome);
}

fn teardown_overlay(entry: &LiveOverlay, restore_previous_app: bool) {
    if let Some(ref monitor) = entry.key_monitor {
        // SAFETY: `monitor` was returned by `addLocalMonitorForEventsMatchingMask_handler`.
        unsafe { NSEvent::removeMonitor(monitor) };
    }
    for (panel, _) in &entry.panels {
        panel.orderOut(None);
        panel.close();
    }
    NSCursor::arrowCursor().set();
    if restore_previous_app
        && let Some(ref prev) = entry.previous_app
        && let Some(mtm) = MainThreadMarker::new()
    {
        NSApplication::sharedApplication(mtm).yieldActivationToApplication(prev);
        let _ = prev.activateWithOptions(NSApplicationActivationOptions::empty());
    }
}

pub fn run_selection(
    app: &AppHandle,
    self_pid: i32,
    own_bundle_id: &str,
    mut excluded_apps: Vec<String>,
    stop: Arc<AtomicBool>,
    active_session: &Mutex<Option<u64>>,
) -> Result<SelectionOutcome, String> {
    if stop.load(Ordering::SeqCst) {
        return Ok(SelectionOutcome::Cancelled);
    }
    let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut guard) = active_session.lock() {
        *guard = Some(session_id);
    }
    if !own_bundle_id.is_empty() {
        excluded_apps.push(own_bundle_id.to_owned());
    }
    let (tx, rx) = mpsc::channel();
    let stop_main = Arc::clone(&stop);
    let dispatch = app.run_on_main_thread(move || {
        // Guard against cancel() racing before this main-thread closure executes.
        if stop_main.load(Ordering::SeqCst) {
            let _ = tx.send(SelectionOutcome::Cancelled);
            return;
        }
        let Some(mtm) = MainThreadMarker::new() else {
            let _ = tx.send(SelectionOutcome::Cancelled);
            return;
        };
        let previous_app = frontmost_other_app(self_pid);
        let (screens, active_idx, primary_height, mouse) = all_screens_for_overlay(mtm);
        let candidates = snapshot_window_candidates();
        let initial_hover = pick_hovered_window(
            appkit_point_to_cg(Point::new(mouse.x, mouse.y), primary_height),
            &candidates,
            self_pid,
            &excluded_apps,
        )
        .cloned();
        let shared = Rc::new(SessionShared {
            session_id,
            primary_height,
            self_pid,
            excluded_apps,
            candidates,
            active_screen: Cell::new(active_idx),
            hovered: RefCell::new(initial_hover),
            keyboard_point: Cell::new(None),
            preview: Cell::new(Preview::Window),
            await_option_release: Cell::new(precision::option_down()),
            sender: RefCell::new(Some(tx)),
        });

        let mut panels = Vec::with_capacity(screens.len());
        for (idx, screen) in screens.iter().enumerate() {
            let panel = OrbynPointAndChatPanel::new(mtm, ns_rect(screen.frame));
            // SAFETY: `Retained<OrbynPointAndChatPanel>` owns release; prevent double-release.
            unsafe { panel.setReleasedWhenClosed(false) };
            panel.setFloatingPanel(true);
            panel.setBecomesKeyOnlyIfNeeded(false);
            panel.setLevel(OVERLAY_WINDOW_LEVEL);
            panel.setHidesOnDeactivate(false);
            panel.setOpaque(false);
            panel.setBackgroundColor(Some(&NSColor::clearColor()));
            panel.setHasShadow(false);
            panel.setSharingType(NSWindowSharingType::None);
            panel.setCollectionBehavior(overlay_collection_behavior());
            panel.setMovableByWindowBackground(false);
            panel.setAcceptsMouseMovedEvents(true);

            let vf = ns_rect(Rect::new(0.0, 0.0, screen.frame.width, screen.frame.height));
            let view = OrbynSelectionView::new(
                mtm,
                vf,
                SelectionIvars {
                    screen_index: idx,
                    screen_frame: screen.frame,
                    monitor_scale: screen.scale,
                    shared: Rc::clone(&shared),
                    drag: Cell::new(None),
                },
            );
            accessibility::configure(&panel, &view);
            panel.setContentView(Some(&view));
            panel.orderFrontRegardless();
            panels.push((panel, view));
        }

        let key_monitor = accessibility::monitor(&shared);
        if let Some((active_panel, active_view)) = panels.get(active_idx) {
            active_panel.makeKeyAndOrderFront(None);
            active_view.refresh_modifiers();
            let _ = active_panel.makeFirstResponder(Some(active_view));
        }
        NSApplication::sharedApplication(mtm).activate();
        NSCursor::crosshairCursor().set();
        let focused = panels.get(active_idx).map(|(_, view)| view.clone());
        LIVE_OVERLAYS.with(|m| {
            m.borrow_mut().insert(
                session_id,
                LiveOverlay {
                    panels,
                    key_monitor,
                    previous_app,
                    shared,
                },
            )
        });
        accessibility::announce_start(focused);
    });

    if let Err(err) = dispatch {
        clear_session_slot(active_session, session_id);
        return Err(format!(
            "Failed to launch macOS Point & Chat overlay: {err}"
        ));
    }
    let outcome = recv_outcome_with_stop(&rx, &stop, CANCEL_POLL_INTERVAL, || {
        dismiss_session(app, session_id);
    });
    clear_session_slot(active_session, session_id);
    Ok(outcome)
}

fn clear_session_slot(active_session: &Mutex<Option<u64>>, session_id: u64) {
    if let Ok(mut guard) = active_session.lock()
        && *guard == Some(session_id)
    {
        *guard = None;
    }
}

pub fn dismiss_session(app: &AppHandle, session_id: u64) {
    let _ = app.run_on_main_thread(move || {
        if let Some(entry) = LIVE_OVERLAYS.with(|m| m.borrow_mut().remove(&session_id)) {
            teardown_overlay(&entry, true);
            if let Some(tx) = entry.shared.sender.borrow_mut().take() {
                let _ = tx.send(SelectionOutcome::Cancelled);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_panel_configuration_and_clamp_rect() {
        assert_eq!(
            OVERLAY_WINDOW_LEVEL,
            crate::desktop_coord::window_levels::POINT_AND_CHAT
        );
        assert_eq!(OVERLAY_WINDOW_LEVEL, 20);
        const { assert!(OVERLAY_WINDOW_LEVEL < crate::desktop_coord::window_levels::LIVE_PILL) };
        const { assert!(OVERLAY_WINDOW_LEVEL > crate::desktop_coord::window_levels::QUICK_LAUNCHER) };
        let mask = overlay_style_mask();
        assert!(mask.contains(NSWindowStyleMask::Borderless));
        assert!(!mask.contains(NSWindowStyleMask::NonactivatingPanel));
        assert!(overlay_collection_behavior().contains(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
        ));
        assert_eq!(
            clamp_rect(
                Rect::new(-100.0, 800.0, 300.0, 200.0),
                Rect::new(0.0, 0.0, 1440.0, 900.0)
            ),
            Rect::new(0.0, 800.0, 200.0, 100.0)
        );
    }
}
