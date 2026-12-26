//! Freeze the prospective target during a click. A failed element hit never becomes Window.
use super::*;
use crate::snapshot::ax::geometry::hit_test;
use objc2_app_kit::NSEventModifierFlags;

pub(super) fn option_down() -> bool {
    NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Option)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Preview {
    Window,
    Element(Option<Rect>),
}

impl Preview {
    pub(super) fn bounds(self, window: Rect) -> Option<Rect> {
        match self {
            Self::Window => Some(window),
            Self::Element(rect) => rect,
        }
    }

    pub(super) fn hint(self, app: Option<&str>) -> String {
        match self {
            Self::Window => format_hover_pill(app),
            Self::Element(Some(_)) => {
                "Element · Pixels only · ⌘ click to toggle · Drag for area · Esc to cancel".into()
            }
            Self::Element(None) => "No safe element · Drag for area · Release ⌥ for Window".into(),
        }
    }

    fn checked(self, option: bool, current: Option<Rect>) -> bool {
        match self {
            Self::Window => !option,
            Self::Element(Some(rect)) => option && current == Some(rect),
            Self::Element(None) => false,
        }
    }
}

impl OrbynSelectionView {
    pub(super) fn refresh_modifiers(&self) {
        if self.ivars().drag.get().is_some() {
            return;
        }
        let p = NSEvent::mouseLocation();
        let frame = self.ivars().screen_frame;
        self.update_hover(Point::new(p.x - frame.x, p.y - frame.y));
    }

    pub(super) fn preview(&self, point: Point, next: Option<&WindowCandidate>) -> Preview {
        // The launch shortcut itself uses Option. Require a separate press to opt into AX.
        let pending = &self.ivars().shared.await_option_release;
        if !option_down() {
            pending.set(false);
            return Preview::Window;
        }
        if pending.get() {
            return Preview::Window;
        }
        Preview::Element(next.and_then(|window| hit_test(point, window)))
    }

    pub(super) fn commit_click(&self, end: Point, event: &NSEvent) {
        let shared = &self.ivars().shared;
        let frame = self.ivars().screen_frame;
        let cursor = appkit_point_to_cg(
            Point::new(frame.x + end.x, frame.y + end.y),
            shared.primary_height,
        );
        let live = inventory(shared);
        let chosen = shared.hovered.borrow().clone();
        let Some(window) = chosen.filter(|w| {
            pick_hovered_window(cursor, &live, shared.self_pid, &shared.excluded_apps).is_some_and(
                |now| {
                    now.layer == w.layer
                        && w.matches_live(now.window_id, now.owner_pid, &now.app_id, now.bounds)
                },
            )
        }) else {
            shared.preview.set(Preview::Element(None));
            self.setNeedsDisplay(true);
            return;
        };
        let preview = shared.preview.get();
        let option = event.modifierFlags().contains(NSEventModifierFlags::Option);
        let current = match preview {
            Preview::Element(Some(_)) if option => hit_test(cursor, &window),
            _ => None,
        };
        if !preview.checked(option, current) {
            shared.preview.set(Preview::Element(None));
            self.setNeedsDisplay(true);
            return;
        }
        let toggle = event
            .modifierFlags()
            .contains(NSEventModifierFlags::Command);
        let outcome = match preview {
            Preview::Window => SelectionOutcome::Window(window, toggle),
            Preview::Element(Some(rect)) => {
                if let Some(blocked) = super::super::protected_overlap(
                    rect,
                    &live,
                    shared.self_pid,
                    &shared.excluded_apps,
                ) {
                    finish_session(shared, blocked);
                    return;
                }
                SelectionOutcome::Element {
                    window,
                    toggle,
                    point: cursor,
                    rect,
                }
            }
            Preview::Element(None) => return,
        };
        finish_session(shared, outcome);
    }
}

pub(super) fn inventory(shared: &SessionShared) -> Vec<WindowCandidate> {
    let mut live = snapshot_window_candidates();
    // Ignore just this session's full-screen panels. Other windows owned by
    // this process, including the main window, still block the click.
    LIVE_OVERLAYS.with(|sessions| {
        if let Some(entry) = sessions.borrow().get(&shared.session_id) {
            live.retain(|w| {
                w.owner_pid != shared.self_pid
                    || !entry.panels.iter().any(|(panel, _)| {
                        u32::try_from(panel.windowNumber()).ok() == Some(w.window_id)
                            && w.window_id != 0
                    })
            });
        }
    });
    live
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_miss_changed_bounds_or_released_option_never_widens_the_pick() {
        let window = Rect::new(0., 0., 720., 450.);
        let button = Rect::new(10., 10., 60., 20.);
        let preview = Preview::Element(Some(button));
        assert_eq!(preview.bounds(window), Some(button));
        assert!(preview.checked(true, Some(button)));
        assert!(!preview.checked(true, None));
        assert!(!preview.checked(true, Some(window)));
        assert!(!preview.checked(false, Some(button)));
        assert!(!Preview::Element(None).checked(false, None));
        assert_eq!(Preview::Element(None).bounds(window), None);
        assert!(!Preview::Window.checked(true, None));
        assert!(Preview::Window.checked(false, None));
    }
}
