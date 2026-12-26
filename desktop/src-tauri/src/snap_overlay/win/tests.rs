use super::*;
use std::sync::Mutex;
use std::sync::mpsc::channel;
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyWindow, HWND_MESSAGE};

/// A window of this module's own class, with the box that `install` gives it.
///
/// The parent is `HWND_MESSAGE`: the window takes the module's messages and draws nothing,
/// so this needs no desktop and no visible frame. `WM_CREATE` is the one the system sends,
/// and it stores the box on the window exactly as it does for the overlay.
fn message_only_window() -> HWND {
    register_class();
    let (states, scripts) = channel();
    // No script thread: nothing reports the pointer to a page here.
    drop(scripts);
    let context = Box::into_raw(Box::new(Context {
        states,
        pointer: Mutex::new(PointerState::default()),
        reported: Mutex::new(None),
    }));
    // SAFETY: the class is registered just above, its procedure reads `lpparam` as the box
    // this call passes, and the handle it answers is a message-only window with no owner.
    let overlay = unsafe {
        CreateWindowExW(
            0,
            CLASS_NAME,
            WINDOW_NAME,
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            instance(),
            context as *const std::ffi::c_void,
        )
    };
    if overlay.is_null() {
        // SAFETY: no window was made, so nothing but this call owns the box.
        unsafe { drop(Box::from_raw(context)) };
    }
    overlay
}

#[test]
fn the_teardown_forgets_the_box_before_anything_can_reach_it() {
    let overlay = message_only_window();
    assert!(!overlay.is_null(), "this module's class makes a window");
    // SAFETY: `overlay` is a window of this module, made just above and destroyed below.
    unsafe {
        assert!(
            !window_context(overlay).is_null(),
            "WM_CREATE keeps the box on the window"
        );
        // The message `DestroyWindow` sends last, sent while the window still exists so
        // that the user data can be read once the procedure has handled it. A message that
        // arrives during the teardown reaches `window_context` the same way.
        SendMessageW(overlay, WM_NCDESTROY, 0, 0);
        assert_eq!(
            GetWindowLongPtrW(overlay, GWLP_USERDATA),
            0,
            "the window keeps no pointer to the box it just freed"
        );
        DestroyWindow(overlay);
    }
}

#[test]
fn failed_subclass_leaves_no_overlay_or_script_sender() {
    let frame = message_only_window();
    assert!(!frame.is_null());
    let (states, scripts) = channel();
    let mut attempted = false;
    install_child(frame, states, || {
        attempted = overlay_of(frame).is_some();
        false
    });
    let remaining = overlay_of(frame);
    let result = scripts.try_recv();
    // SAFETY: the message-only frame belongs to this thread.
    unsafe { DestroyWindow(frame) };
    assert!(attempted, "a real child existed before subclassing");
    assert!(remaining.is_none(), "later reports must find no child");
    assert_eq!(result, Err(std::sync::mpsc::TryRecvError::Disconnected));
}

#[test]
fn successful_subclass_keeps_the_overlay_until_frame_teardown() {
    let frame = message_only_window();
    assert!(!frame.is_null());
    let (states, scripts) = channel();
    install_child(frame, states, || {
        // SAFETY: this test owns the live frame on this thread.
        unsafe { SetWindowSubclass(frame, Some(frame_proc), FRAME_SUBCLASS_ID, 0) != 0 }
    });
    let installed = overlay_of(frame);
    let before = scripts.try_recv();
    // SAFETY: the message-only frame and its child belong to this thread.
    unsafe { DestroyWindow(frame) };
    assert!(installed.is_some());
    assert_eq!(before, Err(std::sync::mpsc::TryRecvError::Empty));
    assert_eq!(
        scripts.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    );
}
