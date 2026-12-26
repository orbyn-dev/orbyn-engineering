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
    use crate::snapshot::overlay::{Point, SelectionOutcome, pick_hovered_window, region};

    const SCREEN: Rect = Rect::new(0., 0., 1800., 1170.);
    const AREA: Rect = Rect::new(155., 225., 563., 130.);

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

    #[test]
    fn only_the_next_opaque_app_can_be_isolated_and_exclusions_still_win() {
        let app = WindowCandidate {
            window_id: 8,
            owner_pid: 21,
            layer: 3,
            app_id: "test.invoice".into(),
            app_name: "Invoice".into(),
            bounds: Rect::new(80., 108., 760., 442.),
            dock_surface: false,
            ..dock()
        };
        let windows = [dock(), app.clone()];
        let pin = |list: &[WindowCandidate]| region::pin(AREA, list, 99, &|_, _| false);
        let pick = |list: &[WindowCandidate], blocked: &[String]| {
            pick_hovered_window(Point::new(155., 225.), list, 99, blocked).map(|w| w.window_id)
        };
        assert_eq!(
            pin(&windows).unwrap(),
            [WindowCandidate {
                app_name: String::new(),
                ..app.clone()
            }]
        );
        assert_eq!(pick(&windows, &[]), Some(8));
        for excluded in ["com.apple.dock", "test.invoice"] {
            assert!(matches!(
                region::pin(AREA, &windows, 99, &|id, _| id == excluded),
                Err(SelectionOutcome::Excluded { .. })
            ));
            assert_eq!(pick(&windows, &[excluded.into()]), None);
        }
        for blocker in [
            WindowCandidate {
                dock_surface: false,
                ..dock()
            },
            WindowCandidate {
                owner_pid: 99,
                ..app.clone()
            },
            WindowCandidate {
                app_id: String::new(),
                ..app.clone()
            },
            WindowCandidate {
                alpha: 0.8,
                ..app.clone()
            },
        ] {
            let list = [dock(), blocker, app.clone()];
            assert!(pin(&list).is_err());
            assert_eq!(pick(&list, &[]), None);
        }
        assert!(
            pin(&[
                dock(),
                WindowCandidate {
                    bounds: Rect {
                        width: 300.,
                        ..app.bounds
                    },
                    ..app.clone()
                },
                app
            ])
            .is_err()
        );
        assert!(pin(&[dock()]).is_err());
    }
}
