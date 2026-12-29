//! Quartz window enumeration (`CGWindowListCopyWindowInfo`), multi-monitor `NSScreen` discovery,
//! and frontmost-app capture for the macOS Point & Chat selection overlay.

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBezierPath, NSColor, NSEvent, NSFont, NSFontAttributeName, NSFontWeightSemibold,
    NSForegroundColorAttributeName, NSRunningApplication, NSScreen, NSStringDrawing, NSWorkspace,
};
use objc2_foundation::{
    MainThreadMarker, NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString,
};

use super::{Rect, WindowCandidate};

const CG_ON_SCREEN_NO_DESKTOP: u32 = (1 << 0) | (1 << 4);
const CF_UTF8: u32 = 0x0800_0100;
const MAX_CF_STR_BYTES: usize = 4096;
type CFTypeRef = *const c_void;

#[derive(Clone, Copy)]
pub(super) struct ScreenSpec {
    pub frame: Rect,
    pub scale: f64,
}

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
    fn CFDictionaryGetValue(d: CFTypeRef, k: CFTypeRef) -> CFTypeRef;
    fn CFStringGetLength(s: CFTypeRef) -> isize;
    fn CFStringGetMaximumSizeForEncoding(len: isize, enc: u32) -> isize;
    fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, len: isize, enc: u32) -> u8;
    fn CFNumberGetValue(n: CFTypeRef, ty: i32, out: *mut c_void) -> u8;
    fn CFRelease(cf: CFTypeRef);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGWindowNumber: CFTypeRef;
    static kCGWindowOwnerPID: CFTypeRef;
    static kCGWindowOwnerName: CFTypeRef;
    static kCGWindowName: CFTypeRef;
    static kCGWindowLayer: CFTypeRef;
    static kCGWindowAlpha: CFTypeRef;
    static kCGWindowBounds: CFTypeRef;
    fn CGWindowListCopyWindowInfo(option: u32, rel: u32) -> CFTypeRef;
    fn CGRectMakeWithDictionaryRepresentation(dict: CFTypeRef, rect: *mut CgRect) -> u8;
    fn CGGetActiveDisplayList(max: u32, ids: *mut u32, count: *mut u32) -> i32;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(display: u32) -> CgRect;
}

#[link(name = "proc")]
unsafe extern "C" {
    fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}

fn is_dock_surface(w: &WindowCandidate) -> bool {
    if !super::compositor::candidate(w) {
        return false;
    }
    let mut path = [0u8; 4096];
    let mut ids = [0u32; 32];
    let mut count = 0;
    // SAFETY: libproc and Quartz receive writable buffers with their exact capacities.
    unsafe {
        if proc_pidpath(w.owner_pid, path.as_mut_ptr().cast(), path.len() as u32) <= 0
            || CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) != 0
        {
            return false;
        }
    }
    let Ok(executable) = CStr::from_bytes_until_nul(&path) else {
        return false;
    };
    ids.iter().take(count as usize).any(|&id| {
        // SAFETY: Quartz returns the active display's bounds by value in global points.
        let b = unsafe { CGDisplayBounds(id) };
        super::compositor::matches_surface(w, executable.to_bytes(), Rect::new(b.x, b.y, b.w, b.h))
    })
}

unsafe fn cf_i32(val: CFTypeRef) -> Option<i32> {
    let mut out = 0_i32;
    (!val.is_null() && unsafe { CFNumberGetValue(val, 3, (&raw mut out).cast()) } != 0)
        .then_some(out)
}

unsafe fn cf_f64(val: CFTypeRef) -> Option<f64> {
    let mut out = 0_f64;
    (!val.is_null() && unsafe { CFNumberGetValue(val, 6, (&raw mut out).cast()) } != 0)
        .then_some(out)
}

unsafe fn cf_str(val: CFTypeRef) -> Option<String> {
    if val.is_null() {
        return None;
    }
    // SAFETY: `val` is a borrowed CFStringRef; size is bounded to `MAX_CF_STR_BYTES`.
    let len = unsafe { CFStringGetLength(val) };
    if len <= 0 {
        return Some(String::new());
    }
    let max = unsafe { CFStringGetMaximumSizeForEncoding(len, CF_UTF8) };
    let cap = usize::try_from(max)
        .ok()
        .and_then(|n| n.checked_add(1))
        .unwrap_or(MAX_CF_STR_BYTES)
        .clamp(2, MAX_CF_STR_BYTES);
    let mut buf = vec![0_i8; cap];
    if unsafe { CFStringGetCString(val, buf.as_mut_ptr(), cap as isize, CF_UTF8) } == 0 {
        return None;
    }
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

pub(super) fn frontmost_other_app(self_pid: i32) -> Option<Retained<NSRunningApplication>> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .filter(|app| {
            // SAFETY: `NSRunningApplication` responds to `-processIdentifier` returning `pid_t`.
            let pid: i32 = unsafe { msg_send![&**app, processIdentifier] };
            pid != self_pid
        })
}

pub(crate) fn snapshot_window_candidates() -> Vec<WindowCandidate> {
    let mut pid_apps: HashMap<i32, (String, String)> = HashMap::new();
    for app in NSWorkspace::sharedWorkspace().runningApplications().iter() {
        // SAFETY: `NSRunningApplication` responds to `-processIdentifier` returning `pid_t`.
        let pid: i32 = unsafe { msg_send![&*app, processIdentifier] };
        let id = app
            .bundleIdentifier()
            .map_or_else(String::new, |s| s.to_string());
        let name = app
            .localizedName()
            .map_or_else(String::new, |s| s.to_string());
        pid_apps.insert(pid, (id, name));
    }
    // SAFETY: CoreGraphics/CoreFoundation FFI; returned CFArray is always released below.
    let list = unsafe { CGWindowListCopyWindowInfo(CG_ON_SCREEN_NO_DESKTOP, 0) };
    if list.is_null() {
        return Vec::new();
    }
    let mut out = Vec::new();
    unsafe {
        for idx in 0..CFArrayGetCount(list) {
            let d = CFArrayGetValueAtIndex(list, idx);
            if d.is_null() {
                out.clear();
                break;
            }
            // Keep unidentified windows as blockers in Quartz z-order.
            let wid = cf_i32(CFDictionaryGetValue(d, kCGWindowNumber))
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0);
            let pid = cf_i32(CFDictionaryGetValue(d, kCGWindowOwnerPID)).unwrap_or(0);
            let br = CFDictionaryGetValue(d, kCGWindowBounds);
            let mut cg = CgRect::default();
            if br.is_null() || CGRectMakeWithDictionaryRepresentation(br, &raw mut cg) == 0 {
                out.clear();
                break;
            }
            let owner = cf_str(CFDictionaryGetValue(d, kCGWindowOwnerName)).unwrap_or_default();
            let (app_id, fb_name) = pid_apps.get(&pid).cloned().unwrap_or_default();
            let mut window = WindowCandidate {
                dock_surface: false,
                window_id: wid,
                owner_pid: pid,
                layer: cf_i32(CFDictionaryGetValue(d, kCGWindowLayer)).unwrap_or(-1),
                app_id,
                app_name: if owner.is_empty() { fb_name } else { owner },
                title: cf_str(CFDictionaryGetValue(d, kCGWindowName)).unwrap_or_default(),
                bounds: Rect::new(cg.x, cg.y, cg.w, cg.h),
                alpha: cf_f64(CFDictionaryGetValue(d, kCGWindowAlpha)).unwrap_or(f64::NAN),
            };
            window.dock_surface = is_dock_surface(&window);
            out.push(window);
        }
        CFRelease(list);
    }
    out
}

/// Returns specs for every connected `NSScreen`, the index containing `NSEvent::mouseLocation()`,
/// the primary display height, and the initial mouse point.
pub(super) fn all_screens_for_overlay(
    mtm: MainThreadMarker,
) -> (Vec<ScreenSpec>, usize, f64, NSPoint) {
    let mouse = NSEvent::mouseLocation();
    let ns_screens = NSScreen::screens(mtm);
    let primary_h = ns_screens
        .firstObject()
        .or_else(|| NSScreen::mainScreen(mtm))
        .map(|s| s.frame().size.height)
        .filter(|h| h.is_finite() && *h > 0.0)
        // SAFETY: pure thread-safe Quartz query fallback.
        .unwrap_or_else(|| unsafe { CGDisplayBounds(CGMainDisplayID()).h.max(1.0) });

    let specs: Vec<ScreenSpec> = ns_screens
        .iter()
        .filter_map(|s| {
            let f = s.frame();
            let frame = Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height);
            let sc = s.backingScaleFactor();
            let scale = if sc.is_finite() && sc > 0.0 { sc } else { 1.0 };
            frame.is_valid().then_some(ScreenSpec { frame, scale })
        })
        .collect();

    if !specs.is_empty() {
        let active_idx = specs
            .iter()
            .position(|s| {
                (s.frame.x..=s.frame.right()).contains(&mouse.x)
                    && (s.frame.y..=s.frame.bottom()).contains(&mouse.y)
            })
            .unwrap_or(0);
        return (specs, active_idx, primary_h, mouse);
    }

    // SAFETY: pure thread-safe Quartz query fallback when no NSScreen is attached.
    let b = unsafe { CGDisplayBounds(CGMainDisplayID()) };
    let fallback = ScreenSpec {
        frame: Rect::new(0.0, 0.0, b.w.max(1024.0), b.h.max(640.0)),
        scale: 1.0,
    };
    (vec![fallback], 0, primary_h, mouse)
}

pub(super) fn ns_rect(r: Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.width, r.height))
}

pub(super) fn rgba(c: [f64; 4]) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(c[0], c[1], c[2], c[3])
}

pub(super) fn clamp_rect(r: Rect, b: Rect) -> Rect {
    let (x0, y0) = (r.x.max(b.x), r.y.max(b.y));
    Rect::new(
        x0,
        y0,
        (r.right().min(b.right()) - x0).max(0.0),
        (r.bottom().min(b.bottom()) - y0).max(0.0),
    )
}

pub(super) fn draw_pill_clamped(text: &str, size: f64, marquee: Option<Rect>, bounds: Rect) {
    let (ns_text, col) = (NSString::from_str(text), rgba([0.97, 0.98, 0.99, 1.0]));
    // SAFETY: Standard AppKit font + color attribute dictionary for measuring and drawing.
    unsafe {
        let font = NSFont::systemFontOfSize_weight(size, NSFontWeightSemibold);
        let keys = [NSFontAttributeName, NSForegroundColorAttributeName];
        let attrs =
            NSDictionary::<NSAttributedStringKey, AnyObject>::from_slices(&keys, &[&*font, &*col]);
        let sz = ns_text.sizeWithAttributes(Some(&attrs));
        let (pw, ph) = (sz.width + 24.0, sz.height + 12.0);
        let (x, y) = if let Some(m) = marquee {
            let x = (m.right() - pw).clamp(12.0, (bounds.width - pw - 12.0).max(12.0));
            let below = m.y - ph - 8.0;
            let y = if below >= 12.0 {
                below
            } else {
                (m.bottom() + 8.0).clamp(12.0, (bounds.height - ph - 12.0).max(12.0))
            };
            (x, y)
        } else {
            let x = ((bounds.width - pw) * 0.5).clamp(16.0, (bounds.width - pw - 16.0).max(16.0));
            (x, (bounds.height - ph - 56.0).max(16.0))
        };
        let r = ph * 0.5;
        let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
            ns_rect(Rect::new(x, y, pw, ph)),
            r,
            r,
        );
        rgba([0.078, 0.082, 0.102, 0.90]).setFill();
        path.fill();
        rgba([1.0, 1.0, 1.0, 0.18]).setStroke();
        path.setLineWidth(1.0);
        path.stroke();
        ns_text.drawAtPoint_withAttributes(NSPoint::new(x + 12.0, y + 6.0), Some(&attrs));
    }
}
