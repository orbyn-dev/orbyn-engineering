//! Selection checks shared by the picker and capture-time validation.
use super::{MIN_WINDOW_ALPHA, MIN_WINDOW_DIM_PT, Point, Rect, SelectionOutcome, WindowCandidate};

impl WindowCandidate {
    pub(super) fn verified_at(
        &self,
        point: Point,
        live: &[WindowCandidate],
        own: i32,
        excluded: &[String],
    ) -> bool {
        pick_hovered_window(point, live, own, excluded).is_some_and(|now| {
            now.layer == self.layer
                && self.matches_live(now.window_id, now.owner_pid, &now.app_id, now.bounds)
        })
    }

    pub fn matches_live(&self, id: u32, pid: i32, bundle: &str, bounds: Rect) -> bool {
        self.window_id == id
            && self.owner_pid == pid
            && !bundle.is_empty()
            && self.app_id == bundle
            && bounds.is_valid()
            && self.bounds == bounds
    }
}

pub fn protected_overlap(
    region: Rect,
    windows: &[WindowCandidate],
    own: i32,
    excluded: &[String],
) -> Option<SelectionOutcome> {
    windows
        .iter()
        .find(|w| {
            w.owner_pid != own
                && w.alpha != 0.
                && w.bounds.intersection_area(region) > 0.
                && orbyn_contracts::is_protected_app(&w.app_id, &w.app_name, excluded)
        })
        .map(|w| SelectionOutcome::Excluded {
            app_name: w.app_name.clone(),
        })
}

/// The first visible surface owns the hit, even when it cannot be captured.
/// A verified Dock surface may precede one opaque, isolated app window.
pub fn pick_hovered_window<'a>(
    cursor_cg: Point,
    candidates: &'a [WindowCandidate],
    self_pid: i32,
    excluded_apps: &[String],
) -> Option<&'a WindowCandidate> {
    let mut hits = candidates
        .iter()
        .filter(|w| w.alpha != 0. && w.bounds.contains(cursor_cg));
    let first = hits.next()?;
    let w = if first.dock_surface {
        if first.owner_pid == self_pid
            || orbyn_contracts::is_protected_app(&first.app_id, &first.app_name, excluded_apps)
        {
            return None;
        }
        hits.next().filter(|next| next.alpha == 1.)?
    } else {
        first
    };
    // NSNormalWindowLevel and NSFloatingWindowLevel. System chrome and other
    // unsupported levels block the hit rather than exposing a window underneath.
    (matches!(w.layer, 0 | 3)
        && w.owner_pid > 0
        && w.owner_pid != self_pid
        && w.window_id != 0
        && !w.app_id.trim().is_empty()
        && (MIN_WINDOW_ALPHA..=1.).contains(&w.alpha)
        && w.bounds.width >= MIN_WINDOW_DIM_PT
        && w.bounds.height >= MIN_WINDOW_DIM_PT
        && !orbyn_contracts::is_protected_app(&w.app_id, &w.app_name, excluded_apps))
    .then_some(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_window_owns_the_click_and_ineligible_surfaces_never_fall_through() {
        let point = Point::new(224., 263.);
        let front = WindowCandidate {
            window_id: 1,
            owner_pid: 101,
            layer: 3,
            app_id: "example.invoice".into(),
            app_name: "Invoice".into(),
            title: String::new(),
            bounds: Rect::new(200., 230., 400., 250.),
            alpha: 1.,
            dock_surface: false,
        };
        let back = WindowCandidate {
            window_id: 2,
            owner_pid: 102,
            layer: 0,
            app_id: "example.editor".into(),
            ..front.clone()
        };
        let pick = |w| {
            pick_hovered_window(point, &[w, back.clone()], 99, &["blocked".into()])
                .map(|w| w.window_id)
        };
        assert_eq!(pick(front.clone()), Some(1));
        assert_eq!(
            pick(WindowCandidate {
                alpha: 0.,
                ..front.clone()
            }),
            Some(2)
        );
        for ineligible in [
            WindowCandidate {
                layer: 25,
                ..front.clone()
            },
            WindowCandidate {
                layer: -1,
                ..front.clone()
            },
            WindowCandidate {
                owner_pid: 99,
                ..front.clone()
            },
            WindowCandidate {
                owner_pid: 0,
                ..front.clone()
            },
            WindowCandidate {
                window_id: 0,
                ..front.clone()
            },
            WindowCandidate {
                app_id: String::new(),
                ..front.clone()
            },
            WindowCandidate {
                app_id: "blocked".into(),
                ..front.clone()
            },
            WindowCandidate {
                alpha: f64::NAN,
                ..front.clone()
            },
            WindowCandidate {
                alpha: 0.01,
                ..front.clone()
            },
            WindowCandidate {
                bounds: Rect::new(220., 260., 10., 10.),
                ..front.clone()
            },
        ] {
            assert_eq!(pick(ineligible), None);
        }
    }
}
