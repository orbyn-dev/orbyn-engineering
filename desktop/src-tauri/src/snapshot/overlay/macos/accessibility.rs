//! Native accessibility for the borderless picker. Announcements use only generic instructions
//! and ordinals; candidate titles, app names and captured content remain private.
use super::super::keyboard;
use super::*;
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityAnnouncementKey,
    NSAccessibilityAnnouncementRequestedNotification, NSAccessibilityGroupRole,
    NSAccessibilityPostNotificationWithUserInfo, NSAccessibilityPriorityKey,
    NSAccessibilityPriorityLevel, NSEventModifierFlags,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};

const INSTRUCTIONS: &str = "Point and Chat. Tab or Shift Tab to choose a window. Return to capture the selected window. Escape to cancel.";
const TAB: u16 = 48;
const RETURN: u16 = 36;
const KEYPAD_ENTER: u16 = 76;

pub(super) fn configure(panel: &NSPanel, view: &NSView) {
    let title = NSString::from_str("Point and Chat");
    panel.setTitle(&title);
    view.setAccessibilityElement(true);
    // SAFETY: AppKit exports this constant for the lifetime of the application.
    view.setAccessibilityRole(Some(unsafe { NSAccessibilityGroupRole }));
    view.setAccessibilityLabel(Some(&title));
    view.setAccessibilityHelp(Some(&NSString::from_str(INSTRUCTIONS)));
}

pub(super) fn announce_start(focused: Option<Retained<OrbynSelectionView>>) {
    if let Some(view) = focused {
        announce(&view, INSTRUCTIONS);
    }
}

fn announce(view: &NSView, text: &str) {
    let message = NSString::from_str(text);
    let priority = NSNumber::new_isize(NSAccessibilityPriorityLevel::Medium.0);
    // SAFETY: The live main-thread accessibility view posts the documented string and number
    // values under the corresponding AppKit notification keys.
    unsafe {
        let info = NSDictionary::<NSString, AnyObject>::from_slices(
            &[NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey],
            &[&*message, &*priority],
        );
        NSAccessibilityPostNotificationWithUserInfo(
            view,
            NSAccessibilityAnnouncementRequestedNotification,
            Some(&info),
        );
    }
}

fn handle_key(shared: &Rc<SessionShared>, event: &NSEvent) -> bool {
    let key = event.keyCode();
    if key == ESC_KEY_CODE {
        finish_session(shared, SelectionOutcome::Cancelled);
        return true;
    }
    let flags = event.modifierFlags();
    if !matches!(key, TAB | RETURN | KEYPAD_ENTER)
        || flags.intersects(
            NSEventModifierFlags::Command
                | NSEventModifierFlags::Control
                | NSEventModifierFlags::Option,
        )
    {
        return false;
    }
    // End the map borrow before changing focus or calling commit_at, which can tear down the session.
    let Some(panels) = LIVE_OVERLAYS.with(|map| {
        map.borrow()
            .get(&shared.session_id)
            .map(|live| live.panels.clone())
    }) else {
        return false;
    };
    let Some((_, active)) = panels.iter().find(|(panel, _)| panel.isKeyWindow()) else {
        return false;
    };
    if panels
        .iter()
        .any(|(_, view)| view.ivars().drag.get().is_some())
        || shared.preview.get() != Preview::Window
    {
        return true;
    }
    if key != TAB {
        if let Some(point) = shared.keyboard_point.take() {
            active.commit_at(point, event);
            if shared.sender.borrow().is_some() {
                // A stale window must be explicitly selected again. This branch is only
                // reachable for a keyboard window pick, never an element or drag.
                shared.hovered.borrow_mut().take();
                shared.preview.set(Preview::Window);
                repaint_session(shared.session_id);
                announce(
                    active,
                    "Window unavailable. Tab to choose again. Escape to cancel.",
                );
            }
        } else {
            announce(active, INSTRUCTIONS);
        }
        return true;
    }
    let screens: Vec<_> = panels
        .iter()
        .map(|(_, view)| {
            let frame = view.ivars().screen_frame;
            view_local_rect_to_cg(
                Rect::new(0., 0., frame.width, frame.height),
                frame,
                shared.primary_height,
            )
        })
        .collect();
    let live = precision::inventory(shared);
    let choices = keyboard::targets(&live, &screens, shared.self_pid, &shared.excluded_apps);
    let current = shared
        .keyboard_point
        .get()
        .and_then(|_| shared.hovered.borrow().as_ref().map(|w| w.window_id));
    let Some(i) = keyboard::step(
        &choices,
        current,
        flags.contains(NSEventModifierFlags::Shift),
    ) else {
        shared.keyboard_point.set(None);
        shared.hovered.borrow_mut().take();
        repaint_session(shared.session_id);
        announce(active, "No available windows. Escape to cancel.");
        return true;
    };
    let target = &choices[i];
    let (panel, view) = &panels[target.screen];
    shared.active_screen.set(target.screen);
    shared.keyboard_point.set(Some(target.point));
    shared.hovered.replace(Some(target.window.clone()));
    panel.makeKeyWindow();
    let _ = panel.makeFirstResponder(Some(view));
    repaint_session(shared.session_id);
    announce(
        view,
        &format!(
            "Window {} of {}, display {}. Return to capture. Escape to cancel.",
            i + 1,
            choices.len(),
            target.screen + 1
        ),
    );
    true
}

pub(super) fn monitor(shared: &Rc<SessionShared>) -> Option<Retained<AnyObject>> {
    let shared_for_key = Rc::clone(shared);
    let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit passes a valid `NSEvent` reference to local monitors on main thread.
        if handle_key(&shared_for_key, unsafe { event.as_ref() }) {
            return std::ptr::null_mut();
        }
        event.as_ptr()
    });
    // SAFETY: Called on the macOS main thread while `NSApplication` is running.
    unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block) }
}
