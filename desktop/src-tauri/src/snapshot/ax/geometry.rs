//! Opt-in hit testing for a previously vetted foreground window. No text or tree traversal.
use super::{
    AXIsProcessTrusted, AXUIElementCopyAttributeValue, AXUIElementCreateApplication,
    AXUIElementSetMessagingTimeout, Boolean, CFGetTypeID, CFTypeID, CFTypeRef, Cf, attribute,
    cf_string, named_string, string_of, window_number,
};
use crate::snapshot::overlay::{Point, Rect, WindowCandidate};
use std::ffi::c_void;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCopyElementAtPosition(app: CFTypeRef, x: f32, y: f32, out: *mut CFTypeRef)
    -> i32;
    fn AXUIElementGetPid(element: CFTypeRef, pid: *mut i32) -> i32;
    fn AXUIElementGetTypeID() -> CFTypeID;
    fn AXValueGetTypeID() -> CFTypeID;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> Boolean;
}

// Set a short client timeout on each object, including the window returned by AXWindow.
// A stalled app should miss the highlight, never hold up the next pointer event for seconds.
fn check_owner(element: &Cf, pid: i32) -> Option<()> {
    let mut actual = 0;
    // SAFETY: the live CF reference is type checked before all AX calls. The PID output is local.
    let ok = unsafe {
        CFGetTypeID(element.0) == AXUIElementGetTypeID()
            && AXUIElementSetMessagingTimeout(element.0, 0.025) == 0
            && AXUIElementGetPid(element.0, &mut actual) == 0
    };
    (ok && actual == pid).then_some(())
}

fn subrole(element: &Cf) -> Option<String> {
    let name = cf_string("AXSubrole")?;
    let mut raw = std::ptr::null();
    // SAFETY: both CF objects are live and the out pointer receives an owned copy on success.
    let result = unsafe { AXUIElementCopyAttributeValue(element.0, name.0, &mut raw) };
    let value = Cf::owned(raw);
    match result {
        0 => string_of(&value?),
        // kAXErrorAttributeUnsupported or kAXErrorNoValue: ordinary buttons often have no subrole.
        -25205 | -25212 => Some(String::new()),
        _ => None,
    }
}

fn pair(element: &Cf, name: &str, kind: u32) -> Option<[f64; 2]> {
    let value = attribute(element, &cf_string(name)?)?;
    let mut pair = [0.; 2];
    // SAFETY: only CGPoint (1) and CGSize (2) are accepted. Both are two contiguous
    // CGFloats (f64 on supported macOS targets). AXValueGetValue checks the requested type.
    let ok = unsafe {
        matches!(kind, 1 | 2)
            && CFGetTypeID(value.0) == AXValueGetTypeID()
            && AXValueGetValue(value.0, kind, pair.as_mut_ptr().cast()) != 0
    };
    ok.then_some(pair)
}

fn supported(role: &str, subrole: &str) -> bool {
    matches!(
        role,
        "AXButton" | "AXCheckBox" | "AXRadioButton" | "AXLink" | "AXImage" | "AXStaticText"
    ) && matches!(
        subrole,
        "" | "AXCloseButton" | "AXMinimizeButton" | "AXZoomButton"
    )
}

fn bounded(point: Point, window: Rect, rect: Rect) -> bool {
    // Reject panels posing as controls, even on a very large display.
    window.is_valid()
        && rect.contains(point)
        && rect.width >= 1.
        && rect.height >= 1.
        && rect.width <= 640.
        && rect.height <= 320.
        && rect.width * rect.height <= window.width * window.height / 4.
        && rect.x >= window.x
        && rect.y >= window.y
        && rect.right() <= window.right()
        && rect.bottom() <= window.bottom()
}

/// Global Quartz points in and out. A miss always requires manual selection.
pub(in crate::snapshot) fn hit_test(point: Point, window: &WindowCandidate) -> Option<Rect> {
    let pid = window.owner_pid;
    if pid <= 0
        || window.window_id == 0
        || window.app_id.is_empty()
        || !window.bounds.contains(point)
    {
        return None;
    }
    // SAFETY: this trust query has no arguments and never asks the OS to prompt.
    if unsafe { AXIsProcessTrusted() } == 0 {
        return None;
    }
    // SAFETY: positive PID, returned create reference is owned by Cf.
    let app = Cf::owned(unsafe { AXUIElementCreateApplication(pid) })?;
    check_owner(&app, pid)?;
    let mut raw = std::ptr::null();
    // SAFETY: live application element and local output, with ownership transferred to Cf.
    let status = unsafe {
        AXUIElementCopyElementAtPosition(app.0, point.x as f32, point.y as f32, &mut raw)
    };
    let element = Cf::owned(raw)?;
    if status != 0 {
        return None;
    }
    check_owner(&element, pid)?;
    if !supported(&named_string(&element, "AXRole"), &subrole(&element)?) {
        return None;
    }
    let parent = attribute(&element, &cf_string("AXWindow")?)?;
    check_owner(&parent, pid)?;
    if window_number(&parent)? != i64::from(window.window_id) {
        return None;
    }
    let [x, y] = pair(&element, "AXPosition", 1)?;
    let [width, height] = pair(&element, "AXSize", 2)?;
    let rect = Rect::new(x, y, width, height);
    bounded(point, window.bounds, rect).then_some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_editable_secure_container_and_unknown_roles() {
        assert!(supported("AXButton", ""));
        assert!(supported("AXStaticText", ""));
        for role in ["AXTextField", "AXTextArea", "AXGroup", "AXWindow", ""] {
            assert!(!supported(role, ""));
        }
        assert!(!supported("AXButton", "AXSecureTextField"));
        assert!(!supported("AXImage", "unknown"));
    }

    #[test]
    fn requires_a_small_control_under_the_pointer_inside_the_pinned_window() {
        let window = Rect::new(-800., 10., 800., 600.);
        let point = Point::new(-780., 32.);
        let button = Rect::new(-790., 20., 72., 24.);
        assert!(bounded(point, window, button));
        for bad in [
            window,
            Rect { x: -801., ..button },
            Rect { x: -770., ..button },
            Rect {
                width: 641.,
                ..button
            },
            Rect {
                height: 321.,
                ..button
            },
            Rect {
                width: 600.,
                height: 300.,
                ..button
            },
            Rect {
                width: f64::NAN,
                ..button
            },
            Rect {
                height: 0.,
                ..button
            },
        ] {
            assert!(!bounded(point, window, bad));
        }
    }
}
