//! Native macOS floating Drag-to-Grant TCC Companion (`NSPanel` + `NSDraggingSource` + Quartz docking).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSBezierPath, NSColor, NSDragOperation, NSDraggingContext, NSDraggingItem,
    NSDraggingSession, NSDraggingSource, NSEvent, NSFont, NSFontAttributeName, NSFontWeightMedium,
    NSFontWeightSemibold, NSForegroundColorAttributeName, NSImage, NSPanel, NSPasteboardWriting,
    NSResponder, NSScreen, NSStringDrawing, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowSharingType, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSAttributedStringKey, NSBundle, NSDictionary, NSObjectProtocol,
    NSPoint, NSRect, NSSize, NSString, NSURL,
};
use tauri::AppHandle;

#[cfg(test)]
use super::drag_companion::{COMPANION_HEIGHT, COMPANION_WIDTH};
use super::drag_companion::{
    Rect2D, SettingsPresence, TccStep, bundle_pill_label, dock_below_system_settings,
    fallback_centered_frame, is_system_settings_owner,
};
use super::permissions_guide::PermissionPane;

pub const SUPPORTED: bool = true;
const WINDOW_LEVEL: isize = crate::desktop_coord::window_levels::TCC_COMPANION;
type CFTypeRef = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CgRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(a: CFTypeRef) -> isize;
    fn CFArrayGetValueAtIndex(a: CFTypeRef, idx: isize) -> CFTypeRef;
    fn CFDictionaryGetValue(d: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, len: isize, enc: u32) -> u8;
    fn CFNumberGetValue(n: CFTypeRef, ty: i32, out: *mut c_void) -> u8;
    fn CFRelease(cf: CFTypeRef);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGWindowOwnerName: CFTypeRef;
    static kCGWindowLayer: CFTypeRef;
    static kCGWindowBounds: CFTypeRef;
    fn CGWindowListCopyWindowInfo(option: u32, rel: u32) -> CFTypeRef;
    fn CGRectMakeWithDictionaryRepresentation(dict: CFTypeRef, rect: *mut CgRect) -> u8;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(display: u32) -> CgRect;
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
const ESCAPE_KEY_CODE: u16 = 53;
const DRAG_HINT: &str = "Drag this into the list above";
type LivePanel = (Retained<OrbynTccCompanionPanel>, Retained<OrbynTccCardView>);
thread_local! { static LIVE: RefCell<HashMap<u64, LivePanel>> = RefCell::new(HashMap::new()); }

fn ns_rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
fn rgba(c: [f64; 4]) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(c[0], c[1], c[2], c[3])
}
fn fill_rr(r: [f64; 4], rad: f64, col: &NSColor) {
    col.setFill();
    let p = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
        ns_rect(r[0], r[1], r[2], r[3]),
        rad,
        rad,
    );
    p.fill();
}
fn fill_dot(x: f64, y: f64, d: f64, col: &NSColor) {
    col.setFill();
    NSBezierPath::bezierPathWithOvalInRect(ns_rect(x, y, d, d)).fill();
}

pub fn default_bundle_path() -> Option<String> {
    let p = NSBundle::mainBundle().bundlePath().to_string();
    (!p.trim().is_empty()).then(|| p.trim().to_owned())
}

pub fn open_settings_url_only(pane: PermissionPane) -> Result<(), String> {
    let mut cmd = std::process::Command::new("/usr/bin/open");
    crate::child_env::for_tool(&mut cmd);
    let st = cmd
        .arg(pane.settings_url())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("Failed to open System Settings: {e}"))?;
    st.success()
        .then_some(())
        .ok_or_else(|| format!("open exited with {st}"))
}

pub fn find_system_settings_window_rect() -> Option<Rect2D> {
    find_system_settings_window_rect_with_option((1 << 0) | (1 << 4))
}

pub fn missing_settings_presence() -> SettingsPresence {
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    let Some(app) = apps.iter().find(|app| {
        !app.isTerminated()
            && app.bundleIdentifier().is_some_and(|id| {
                id.to_string()
                    .eq_ignore_ascii_case("com.apple.systempreferences")
            })
    }) else {
        return SettingsPresence::NotRunning;
    };
    if app.isHidden() || find_system_settings_window_rect_with_option(1 << 4).is_some() {
        SettingsPresence::HiddenOrOtherSpace
    } else {
        SettingsPresence::RunningWithoutWindow
    }
}

fn find_system_settings_window_rect_with_option(option: u32) -> Option<Rect2D> {
    // SAFETY: CoreGraphics/CoreFoundation FFI; returned CFArray is always released.
    unsafe {
        let list = CGWindowListCopyWindowInfo(option, 0);
        if list.is_null() {
            return None;
        }
        let mut best: Option<(f64, Rect2D)> = None;
        for idx in 0..CFArrayGetCount(list) {
            let d = CFArrayGetValueAtIndex(list, idx);
            let owner = (!d.is_null())
                .then(|| cf_str(CFDictionaryGetValue(d, kCGWindowOwnerName)))
                .flatten();
            if !owner.is_some_and(|o| is_system_settings_owner(&o)) {
                continue;
            }
            let (mut layer, mut cg) = (-1_i32, CgRect::default());
            let (lr, br) = (
                CFDictionaryGetValue(d, kCGWindowLayer),
                CFDictionaryGetValue(d, kCGWindowBounds),
            );
            let ok = !lr.is_null()
                && !br.is_null()
                && CFNumberGetValue(lr, 3, (&raw mut layer).cast()) != 0
                && layer == 0
                && CGRectMakeWithDictionaryRepresentation(br, &raw mut cg) != 0
                && cg.w >= 240.0
                && cg.h >= 180.0;
            if ok && best.is_none_or(|(a, _)| cg.w * cg.h > a) {
                best = Some((cg.w * cg.h, Rect2D::new(cg.x, cg.y, cg.w, cg.h)));
            }
        }
        CFRelease(list);
        best.map(|(_, r)| r)
    }
}

unsafe fn cf_str(val: CFTypeRef) -> Option<String> {
    let mut buf = [0_i8; 256];
    // SAFETY: Borrowed CFStringRef; buf is NUL-terminated when non-zero is returned.
    if val.is_null() || unsafe { CFStringGetCString(val, buf.as_mut_ptr(), 256, 0x0800_0100) } == 0
    {
        return None;
    }
    unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

fn rect_from_ns(r: NSRect) -> Rect2D {
    Rect2D::new(r.origin.x, r.origin.y, r.size.width, r.size.height)
}

fn screen_metrics(mtm: Option<MainThreadMarker>, cg: Option<Rect2D>) -> (f64, Rect2D) {
    if let Some(mtm) = mtm {
        let screens = NSScreen::screens(mtm);
        if let Some(primary) = screens.firstObject().or_else(|| NSScreen::mainScreen(mtm)) {
            let h = primary.frame().size.height;
            if h.is_finite() && h > 0.0 {
                let pvis = rect_from_ns(primary.visibleFrame());
                let vis = cg
                    .and_then(|c| {
                        let (cx, cy) = (c.x + c.width * 0.5, h - (c.y + c.height * 0.5));
                        screens.iter().find(|s| {
                            let f = s.frame();
                            (f.origin.x..=f.origin.x + f.size.width).contains(&cx)
                                && (f.origin.y..=f.origin.y + f.size.height).contains(&cy)
                        })
                    })
                    .map_or(pvis, |s| rect_from_ns(s.visibleFrame()));
                return (h, vis);
            }
        }
    }
    // SAFETY: Pure thread-safe Quartz display query fallback when off main thread or headless.
    let b = unsafe { CGDisplayBounds(CGMainDisplayID()) };
    let (w, h) = (b.w.max(1024.0), b.h.max(640.0));
    (h, Rect2D::new(0.0, 48.0, w, (h - 76.0).max(400.0)))
}

fn initial_panel_frame(mtm: MainThreadMarker) -> Rect2D {
    if let Some(cg) = find_system_settings_window_rect() {
        let (h, vis) = screen_metrics(Some(mtm), Some(cg));
        return dock_below_system_settings(cg, h, vis);
    }
    fallback_centered_frame(screen_metrics(Some(mtm), None).1)
}

pub fn drag_pill_rect(w: f64, h: f64) -> NSRect {
    ns_rect(w - 242.0, (h - 40.0) * 0.5, 204.0, 40.0)
}
pub fn close_button_rect(w: f64, h: f64) -> NSRect {
    ns_rect(w - 32.0, (h - 24.0) * 0.5, 24.0, 24.0)
}
fn hit(p: NSPoint, r: NSRect) -> bool {
    (r.origin.x..=r.origin.x + r.size.width).contains(&p.x)
        && (r.origin.y..=r.origin.y + r.size.height).contains(&p.y)
}
pub fn companion_style_mask() -> NSWindowStyleMask {
    NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel
}
pub fn companion_collection_behavior() -> NSWindowCollectionBehavior {
    NSWindowCollectionBehavior::CanJoinAllSpaces
        | NSWindowCollectionBehavior::FullScreenAuxiliary
        | NSWindowCollectionBehavior::IgnoresCycle
}

define_class!(
    // SAFETY: Main-thread `NSPanel` subclass with no ivars or custom `Drop`.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbynTccCompanionPanel"]
    struct OrbynTccCompanionPanel;
    unsafe impl NSObjectProtocol for OrbynTccCompanionPanel {}
    impl OrbynTccCompanionPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool { true }
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, sender: Option<&AnyObject>) {
            if let Some(v) = self.contentView() {
                // SAFETY: Delegates Escape cancel to `OrbynTccCardView::cancelOperation:`.
                unsafe { let _: () = msg_send![&v, cancelOperation: sender]; }
            }
        }
    }
);

struct CardIvars {
    path: String,
    step: RefCell<TccStep>,
    dismissed: Arc<AtomicBool>,
    drag: RefCell<(Option<NSPoint>, bool)>,
}

define_class!(
    // SAFETY: Main-thread `NSView` subclass with no custom `Drop`.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbynTccCompanionCardView"]
    #[ivars = CardIvars]
    struct OrbynTccCardView;
    unsafe impl NSObjectProtocol for OrbynTccCardView {}
    // SAFETY: Returns `NSDragOperation::Copy` so macOS System Settings accepts the dropped `.app`.
    unsafe impl NSDraggingSource for OrbynTccCardView {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn dragging_source_operation_mask(
            &self,
            _: &NSDraggingSession,
            _: NSDraggingContext,
        ) -> NSDragOperation {
            NSDragOperation::Copy
        }
    }
    impl OrbynTccCardView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool { true }
        #[unsafe(method(needsPanelToBecomeKey))]
        fn needs_panel_to_become_key(&self) -> bool { true }
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool { true }
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _: Option<&AnyObject>) { self.dismiss(); }
        #[unsafe(method(keyDown:))]
        fn key_down(&self, ev: &NSEvent) {
            if ev.keyCode() == ESCAPE_KEY_CODE {
                self.dismiss();
            } else {
                // SAFETY: Forward non-Escape key events to `NSView::keyDown:`.
                unsafe { msg_send![super(self), keyDown: ev] }
            }
        }
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) { self.paint_card(); }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, ev: &NSEvent) {
            let p = self.convertPoint_fromView(ev.locationInWindow(), None);
            let b = self.bounds().size;
            if hit(p, close_button_rect(b.width, b.height)) {
                self.dismiss();
                return;
            }
            let in_pill = hit(p, drag_pill_rect(b.width, b.height));
            *self.ivars().drag.borrow_mut() = (in_pill.then_some(p), false);
        }
        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, ev: &NSEvent) {
            let (down, started) = *self.ivars().drag.borrow();
            let Some(start) = down.filter(|_| !started) else {
                return;
            };
            let cur = self.convertPoint_fromView(ev.locationInWindow(), None);
            if (cur.x - start.x).hypot(cur.y - start.y) < 3.0 {
                return;
            }
            self.ivars().drag.borrow_mut().1 = true;
            self.start_drag(ev);
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _: &NSEvent) {
            *self.ivars().drag.borrow_mut() = (None, false);
        }
    }
);

impl OrbynTccCardView {
    fn new(
        mtm: MainThreadMarker,
        frame: NSRect,
        path: String,
        step: TccStep,
        dismissed: Arc<AtomicBool>,
    ) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(CardIvars {
            path,
            step: RefCell::new(step),
            dismissed,
            drag: RefCell::new((None, false)),
        });
        // SAFETY: Designated initializer `initWithFrame:` on `NSView`.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn dismiss(&self) {
        self.ivars().dismissed.store(true, Ordering::SeqCst);
        if let Some(w) = self.window() {
            w.orderOut(None);
        }
    }

    fn set_step(&self, step: TccStep) {
        *self.ivars().step.borrow_mut() = step;
        self.setNeedsDisplay(true);
    }

    fn start_drag(&self, ev: &NSEvent) {
        let ns_path = NSString::from_str(&self.ivars().path);
        let url = NSURL::fileURLWithPath(&ns_path);
        let writer: &ProtocolObject<dyn NSPasteboardWriting> = ProtocolObject::from_ref(&*url);
        let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), writer);
        let pill = drag_pill_rect(self.bounds().size.width, self.bounds().size.height);
        let icon: Retained<NSImage> = NSWorkspace::sharedWorkspace().iconForFile(&ns_path);
        icon.setSize(NSSize::new(40.0, 40.0));
        let f = ns_rect(
            pill.origin.x + (pill.size.width - 40.0) * 0.5,
            pill.origin.y,
            40.0,
            40.0,
        );
        // SAFETY: `icon` is a valid `NSImage` drag representation.
        unsafe { item.setDraggingFrame_contents(f, Some(&icon)) };
        let items = NSArray::from_retained_slice(&[item]);
        let _ = self.beginDraggingSessionWithItems_event_source(
            &items,
            ev,
            ProtocolObject::from_ref(self),
        );
    }

    fn paint_card(&self) {
        let (w, h) = (self.bounds().size.width, self.bounds().size.height);
        let white = NSColor::whiteColor();
        let (cobalt, blue) = (
            rgba([0.145, 0.388, 0.922, 1.0]),
            rgba([0.376, 0.647, 0.98, 1.0]),
        );
        let (green, dim) = (
            rgba([0.063, 0.725, 0.506, 1.0]),
            rgba([0.45, 0.45, 0.50, 1.0]),
        );

        let card_r = ns_rect(1.0, 1.0, w - 2.0, h - 2.0);
        let card = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(card_r, 16.0, 16.0);
        rgba([0.094, 0.094, 0.106, 0.96]).setFill();
        card.fill();
        rgba([1.0, 1.0, 1.0, 0.15]).setStroke();
        card.setLineWidth(1.0);
        card.stroke();

        // Watching Orbyn BotFace + Draggable pill: [Orbyn icon] Orbyn Computer Use ⋮⋮
        let (by, pill, c) = (
            (h - 38.0) * 0.5,
            drag_pill_rect(w, h),
            close_button_rect(w, h),
        );
        let (px, py, pw, ph) = (
            pill.origin.x,
            pill.origin.y,
            pill.size.width,
            pill.size.height,
        );
        for (r, rad, col) in [
            ([14.0, by, 38.0, 38.0], 11.0, &cobalt),
            ([25.0, by + 18.0, 4.5, 9.0], 2.25, &white),
            ([36.5, by + 18.0, 4.5, 9.0], 2.25, &white),
            ([px, py, pw, ph], 20.0, &rgba([0.96, 0.96, 0.97, 1.0])),
            ([px + 10.0, py + 10.0, 20.0, 20.0], 6.0, &cobalt),
            ([px + 15.5, py + 17.5, 2.5, 5.0], 1.2, &white),
            ([px + 22.0, py + 17.5, 2.5, 5.0], 1.2, &white),
        ] {
            fill_rr(r, rad, col);
        }
        let step = *self.ivars().step.borrow();
        let (c1, c2) = match step {
            TccStep::Accessibility => (&blue, &dim),
            TccStep::ScreenRecording => (&green, &blue),
            TccStep::Complete => (&green, &green),
        };
        let copy = step.headline();
        fill_dot(64.0, 21.0, 7.0, c1);
        fill_dot(76.0, 21.0, 7.0, c2);
        let c_bg = rgba([1.0, 1.0, 1.0, 0.09]);
        fill_dot(c.origin.x, c.origin.y, c.size.width, &c_bg);
        for i in 0..6 {
            let gx = px + pw - 20.0 + f64::from(i / 3) * 5.0;
            fill_dot(gx, py + 12.5 + f64::from(i % 3) * 5.0, 2.4, &dim);
        }
        let w1 = [0.98, 0.98, 0.99, 1.0];
        let g1 = [0.68, 0.68, 0.73, 1.0];
        let dk = [0.094, 0.094, 0.106, 1.0];
        draw_text(copy, [64.0, h - 34.0], 13.0, true, w1);
        draw_text(DRAG_HINT, [89.0, 17.5], 11.5, false, g1);
        let lbl = bundle_pill_label(&self.ivars().path);
        draw_text(&lbl, [px + 36.0, py + 12.0], 12.5, true, dk);
        let (x_col, x_pos) = (
            [0.82, 0.82, 0.86, 1.0],
            [c.origin.x + 7.5, c.origin.y + 3.0],
        );
        draw_text("×", x_pos, 14.0, false, x_col);
    }
}

fn draw_text(text: &str, pos: [f64; 2], size: f64, semibold: bool, color: [f64; 4]) {
    let (ns_text, col) = (NSString::from_str(text), rgba(color));
    // SAFETY: Standard AppKit font weight + string attribute keys paired with NSFont/NSColor.
    unsafe {
        let w = if semibold {
            NSFontWeightSemibold
        } else {
            NSFontWeightMedium
        };
        let font = NSFont::systemFontOfSize_weight(size, w);
        let keys = [NSFontAttributeName, NSForegroundColorAttributeName];
        let attrs =
            NSDictionary::<NSAttributedStringKey, AnyObject>::from_slices(&keys, &[&*font, &*col]);
        ns_text.drawAtPoint_withAttributes(NSPoint::new(pos[0], pos[1]), Some(&attrs));
    }
}

pub struct MacCompanionHandle {
    id: u64,
}

impl MacCompanionHandle {
    pub fn open(
        app: &AppHandle,
        path: String,
        step: TccStep,
        dismissed: Arc<AtomicBool>,
    ) -> Result<Arc<Self>, String> {
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        app.run_on_main_thread(move || {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let t = initial_panel_frame(mtm);
            let rect = ns_rect(t.x, t.y, t.width, t.height);
            // SAFETY: Designated initializer `initWithContentRect:styleMask:backing:defer:` on `NSPanel`.
            let panel: Retained<OrbynTccCompanionPanel> = unsafe {
                msg_send![mtm.alloc::<OrbynTccCompanionPanel>(), initWithContentRect: rect, styleMask: companion_style_mask(), backing: NSBackingStoreType::Buffered, defer: false]
            };
            panel.setFloatingPanel(true);
            panel.setBecomesKeyOnlyIfNeeded(true);
            panel.setLevel(WINDOW_LEVEL);
            panel.setHidesOnDeactivate(false);
            panel.setOpaque(false);
            panel.setBackgroundColor(Some(&NSColor::clearColor()));
            panel.setHasShadow(true);
            panel.setSharingType(NSWindowSharingType::None);
            panel.setCollectionBehavior(companion_collection_behavior());
            panel.setMovableByWindowBackground(false);
            let view_r = ns_rect(0.0, 0.0, t.width, t.height);
            let card_view = OrbynTccCardView::new(mtm, view_r, path, step, dismissed);
            panel.setContentView(Some(&card_view));
            panel.setInitialFirstResponder(Some(&card_view));
            panel.orderFrontRegardless();
            LIVE.with(|s| s.borrow_mut().insert(id, (panel, card_view)));
        })
        .map_err(|e| format!("Failed to open macOS TCC companion panel: {e}"))?;
        Ok(Arc::new(Self { id }))
    }

    fn with_live(
        &self,
        app: &AppHandle,
        f: impl FnOnce(&mut HashMap<u64, LivePanel>, u64) + Send + 'static,
    ) {
        let id = self.id;
        let _ = app.run_on_main_thread(move || LIVE.with(|s| f(&mut s.borrow_mut(), id)));
    }
    pub fn dock_below(&self, app: &AppHandle, cg: Rect2D) {
        self.with_live(app, move |m, id| {
            let Some((p, _)) = m.get(&id) else {
                return;
            };
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let (h, vis) = screen_metrics(Some(mtm), Some(cg));
            let r = dock_below_system_settings(cg, h, vis);
            let cur = p.frame();
            if (cur.origin.x - r.x).abs() > 0.5
                || (cur.origin.y - r.y).abs() > 0.5
                || (cur.size.width - r.width).abs() > 0.5
                || (cur.size.height - r.height).abs() > 0.5
            {
                p.setFrame_display(ns_rect(r.x, r.y, r.width, r.height), true);
            }
        });
    }
    pub fn update_step(&self, app: &AppHandle, step: TccStep) {
        self.with_live(app, move |m, id| {
            if let Some((_, v)) = m.get(&id) {
                v.set_step(step);
            }
        });
    }
    pub fn close(&self, app: &AppHandle) {
        self.with_live(app, |m, id| {
            if let Some((p, _)) = m.remove(&id) {
                p.orderOut(None);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_flags_hit_rects_and_file_url_pasteboard_writer() {
        assert!(
            companion_style_mask()
                .contains(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel)
        );
        assert!(
            companion_collection_behavior().contains(NSWindowCollectionBehavior::CanJoinAllSpaces)
        );
        let (pill, close) = (
            drag_pill_rect(COMPANION_WIDTH, COMPANION_HEIGHT),
            close_button_rect(COMPANION_WIDTH, COMPANION_HEIGHT),
        );
        assert!(pill.origin.x > 0.0 && pill.origin.x + pill.size.width <= close.origin.x);
        let url =
            NSURL::fileURLWithPath(&NSString::from_str("/Applications/Orbyn Computer Use.app"));
        assert!(url.isFileURL());
        let w: &ProtocolObject<dyn NSPasteboardWriting> = ProtocolObject::from_ref(&*url);
        let _ = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), w);
        assert_eq!(ESCAPE_KEY_CODE, 53);
    }
}
