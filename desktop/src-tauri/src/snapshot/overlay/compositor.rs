//! Only the system Dock's display-sized level-20 surface qualifies. Never select it.
use super::{Rect, WindowCandidate};

const DOCK: &[u8] = b"/System/Library/CoreServices/Dock.app/Contents/MacOS/Dock";

pub(super) fn candidate(w: &WindowCandidate) -> bool {
    w.layer == 20
        && w.app_id == "com.apple.dock"
        && w.alpha == 1.
        && w.window_id != 0
        && w.owner_pid > 0
        && w.bounds.is_valid()
}

pub(super) fn matches_surface(w: &WindowCandidate, path: &[u8], screen: Rect) -> bool {
    candidate(w)
        && path == DOCK
        && screen.is_valid()
        && w.bounds.x == screen.x
        && w.bounds.y == screen.y
        && w.bounds.width == screen.width
        && (w.bounds.height == screen.height || w.bounds.height == screen.height - 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0., 0., 1800., 1170.);

    fn dock() -> WindowCandidate {
        let mut dock = WindowCandidate {
            window_id: 7,
            owner_pid: 20,
            layer: 20,
            app_id: "com.apple.dock".into(),
            app_name: "Dock".into(),
            title: String::new(),
            bounds: Rect::new(0., 0., 1800., 1169.),
            alpha: 1.,
            dock_surface: false,
        };
        dock.dock_surface = matches_surface(&dock, DOCK, SCREEN);
        dock
    }

    #[test]
    fn requires_system_executable_exact_level_and_screen_alignment() {
        let d = dock();
        assert!(d.dock_surface);
        assert!(matches_surface(&d, DOCK, d.bounds));
        assert!(!matches_surface(
            &d,
            b"/tmp/Dock.app/Contents/MacOS/Dock",
            SCREEN
        ));
        for other in [
            WindowCandidate {
                layer: 19,
                ..d.clone()
            },
            WindowCandidate {
                owner_pid: 0,
                ..d.clone()
            },
            WindowCandidate {
                window_id: 0,
                ..d.clone()
            },
            WindowCandidate {
                app_id: "test.dock".into(),
                ..d.clone()
            },
            WindowCandidate {
                alpha: 0.9,
                ..d.clone()
            },
            WindowCandidate {
                bounds: Rect { y: 1., ..d.bounds },
                ..d.clone()
            },
            WindowCandidate {
                bounds: Rect {
                    width: 1799.,
                    ..d.bounds
                },
                ..d.clone()
            },
            WindowCandidate {
                bounds: Rect {
                    height: 1168.,
                    ..d.bounds
                },
                ..d.clone()
            },
        ] {
            assert!(!matches_surface(&other, DOCK, SCREEN));
        }
    }
}
