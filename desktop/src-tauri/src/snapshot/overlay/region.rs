//! Pin in Quartz z-order. Never omit an unverified foreground surface.
use super::{
    MIN_MARQUEE_DRAG_PT, MIN_WINDOW_ALPHA, Point, Rect, WindowCandidate, normalize_marquee,
};

/// Once the pointer leaves click tolerance, shrinking or flattening the
/// rectangle must never select an entire window on release.
#[derive(Clone, Copy)]
pub(super) struct Drag {
    start: Point,
    current: Point,
    click: bool,
}

impl Drag {
    pub(super) fn new(start: Point) -> Self {
        Self {
            start,
            current: start,
            click: start.is_finite(),
        }
    }

    pub(super) fn moved(self, current: Point) -> Self {
        Self {
            current,
            click: self.click
                && (current.x - self.start.x).abs() < MIN_MARQUEE_DRAG_PT
                && (current.y - self.start.y).abs() < MIN_MARQUEE_DRAG_PT,
            ..self
        }
    }

    pub(super) fn is_click(self) -> bool {
        self.click
    }

    pub(super) fn marquee(self) -> Option<Rect> {
        normalize_marquee(self.start, self.current)
    }
}

pub(crate) fn covers(window: &WindowCandidate, region: Rect) -> bool {
    let b = window.bounds;
    window.alpha == 1.
        && b.x <= region.x
        && b.y <= region.y
        && b.right() >= region.right()
        && b.bottom() >= region.bottom()
}

#[derive(Debug, PartialEq)]
pub(crate) enum PinFailure {
    UnverifiedRegion,
    Excluded { app_name: String },
}

impl From<PinFailure> for super::SelectionOutcome {
    fn from(failure: PinFailure) -> Self {
        match failure {
            PinFailure::UnverifiedRegion => Self::UnverifiedRegion,
            PinFailure::Excluded { app_name } => Self::Excluded { app_name },
        }
    }
}

pub(crate) fn pin(
    region: Rect,
    windows: &[WindowCandidate],
    own: i32,
    excluded: &dyn Fn(&str, &str) -> bool,
) -> Result<Vec<WindowCandidate>, PinFailure> {
    let mut pinned = Vec::new();
    let mut isolated_only = false;
    for w in windows {
        if w.alpha == 0. || w.bounds.width == 0. || w.bounds.height == 0. {
            continue;
        }
        if !w.bounds.is_valid() {
            return Err(PinFailure::UnverifiedRegion);
        }
        if w.bounds.intersection_area(region) <= 0. {
            continue;
        }
        if w.owner_pid == own {
            return Err(PinFailure::UnverifiedRegion);
        }
        if excluded(&w.app_id, &w.app_name) {
            return Err(PinFailure::Excluded {
                app_name: w.app_name.clone(),
            });
        }
        // This surface may only be crossed to crop a single isolated window.
        // Never put it or a partially obscured desktop into a display filter.
        if w.dock_surface && pinned.is_empty() && !isolated_only {
            isolated_only = true;
            continue;
        }
        if (isolated_only && !covers(w, region))
            || w.window_id == 0
            || w.owner_pid <= 0
            || w.app_id.trim().is_empty()
            || !matches!(w.layer, 0 | 3)
            || !(MIN_WINDOW_ALPHA..=1.).contains(&w.alpha)
        {
            return Err(PinFailure::UnverifiedRegion);
        }
        pinned.push(WindowCandidate {
            title: String::new(),
            app_name: String::new(),
            ..w.clone()
        });
        // A single-window filter cannot expose anything behind this surface.
        if pinned.len() == 1 && covers(w, region) {
            break;
        }
    }
    if pinned.is_empty() {
        return Err(PinFailure::UnverifiedRegion);
    }
    Ok(pinned)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thin_or_retracted_drags_never_become_window_clicks() {
        let start = Point::new(10., 20.);
        let drag = Drag::new(start);
        assert!(drag.moved(Point::new(11., 21.)).is_click());
        for end in [
            Point::new(310., 24.),
            Point::new(11., 320.),
            Point::new(18., 20.),
            Point::new(f64::NAN, 20.),
        ] {
            let thin = drag.moved(end);
            assert_eq!(thin.marquee(), None);
            assert!(!thin.is_click());
            assert!(!thin.moved(start).is_click());
        }
        let area = drag.moved(Point::new(18., 28.));
        assert_eq!(area.marquee(), Some(Rect::new(10., 20., 8., 8.)));
        assert!(!area.moved(start).is_click());
    }

    const AREA: Rect = Rect::new(-50., 20., 100., 60.);

    fn window(id: u32, x: f64) -> WindowCandidate {
        WindowCandidate {
            window_id: id,
            owner_pid: id as i32,
            layer: 0,
            app_id: format!("test.{id}"),
            app_name: String::new(),
            title: String::new(),
            bounds: Rect::new(x, 0., 200., 100.),
            alpha: 1.,
            dock_surface: false,
        }
    }

    fn freeze(windows: &[WindowCandidate]) -> Result<Vec<WindowCandidate>, PinFailure> {
        pin(AREA, windows, 99, &|id, _| id == "test.55")
    }

    #[test]
    fn only_a_fully_covering_foreground_can_isolate_the_crop_from_orbyn() {
        let own = window(99, -60.);
        let front = WindowCandidate {
            layer: 3,
            ..window(1, -60.)
        };
        assert_eq!(
            freeze(&[front.clone(), own.clone()]).unwrap().as_slice(),
            std::slice::from_ref(&front)
        );
        for list in [
            [own.clone(), front.clone()],
            [window(1, -49.), own.clone()],
            [
                WindowCandidate {
                    alpha: 0.8,
                    ..front
                },
                own,
            ],
        ] {
            assert_eq!(freeze(&list), Err(PinFailure::UnverifiedRegion));
        }
    }

    #[test]
    fn changed_identity_order_frame_or_new_overlap_invalidates_the_release() {
        let left = window(1, -210.);
        let right = window(2, -20.);
        let pinned = freeze(&[left.clone(), right.clone()]).unwrap();
        for now in [
            vec![right.clone(), left.clone()],
            vec![window(3, 20.), left.clone(), right.clone()],
            vec![left.clone()],
            vec![window(1, -211.), right.clone()],
            vec![window(4, -210.), right.clone()],
            vec![
                WindowCandidate {
                    owner_pid: 10,
                    ..left.clone()
                },
                right.clone(),
            ],
            vec![
                WindowCandidate {
                    app_id: "changed".into(),
                    ..left.clone()
                },
                right.clone(),
            ],
        ] {
            assert_ne!(freeze(&now).unwrap(), pinned);
        }
        assert_eq!(freeze(&[window(4, 50.), left, right]).unwrap(), pinned);
    }

    #[test]
    fn unverified_and_protected_surfaces_block_even_a_one_point_overlap() {
        let back = window(2, -60.);
        let front = window(1, 49.);
        for invalid in [
            WindowCandidate {
                window_id: 0,
                ..front.clone()
            },
            WindowCandidate {
                app_id: String::new(),
                ..front.clone()
            },
            WindowCandidate {
                layer: 20,
                ..front.clone()
            },
            WindowCandidate {
                alpha: f64::NAN,
                ..front
            },
        ] {
            assert_eq!(
                freeze(&[invalid, back.clone()]),
                Err(PinFailure::UnverifiedRegion)
            );
        }
        assert!(matches!(
            freeze(&[window(55, 49.), back]),
            Err(PinFailure::Excluded { .. })
        ));
        assert!(freeze(&[]).is_err());
    }
}
