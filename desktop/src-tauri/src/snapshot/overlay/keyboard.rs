//! Verify an exposed point before offering a window. Never search through a blocked surface.
use super::{Point, Rect, WindowCandidate, pick_hovered_window};

pub(super) struct Target<'a> {
    pub window: &'a WindowCandidate,
    pub screen: usize,
    pub point: Point,
}

pub(super) fn targets<'a>(
    windows: &'a [WindowCandidate],
    screens: &[Rect],
    own: i32,
    excluded: &[String],
) -> Vec<Target<'a>> {
    windows
        .iter()
        .filter_map(|window| {
            screens.iter().enumerate().find_map(|(screen, frame)| {
                let bounds = window.bounds;
                if bounds.intersection_area(*frame) <= 0.0 {
                    return None;
                }
                let x = bounds.x.max(frame.x);
                let y = bounds.y.max(frame.y);
                let width = bounds.right().min(frame.right()) - x;
                let height = bounds.bottom().min(frame.bottom()) - y;
                // A partially exposed window can still be chosen at an inset corner.
                [(0.5, 0.5), (0.1, 0.1), (0.9, 0.1), (0.1, 0.9), (0.9, 0.9)]
                    .into_iter()
                    .find_map(|(u, v)| {
                        let point = Point::new(x + u * width, y + v * height);
                        let top = pick_hovered_window(point, windows, own, excluded)?;
                        std::ptr::eq(top, window).then_some(Target {
                            window,
                            screen,
                            point,
                        })
                    })
            })
        })
        .collect()
}

pub(super) fn step(choices: &[Target<'_>], current: Option<u32>, backwards: bool) -> Option<usize> {
    let last = choices.len().checked_sub(1)?;
    let index = choices
        .iter()
        .position(|t| Some(t.window.window_id) == current);
    Some(match (index, backwards) {
        (None | Some(0), true) => last,
        (Some(i), true) => i - 1,
        (Some(i), false) if i < last => i + 1,
        _ => 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u32, x: f64) -> WindowCandidate {
        WindowCandidate {
            window_id: id,
            owner_pid: 100 + id as i32,
            layer: 0,
            app_id: format!("example.app{id}"),
            app_name: String::new(),
            title: String::new(),
            bounds: Rect::new(x, 0., 200., 200.),
            alpha: 1.,
            dock_surface: false,
        }
    }

    #[test]
    fn no_target_behind_protected_or_own_windows_or_off_screen() {
        let windows = [
            window(1, 0.),
            window(2, 0.),
            window(3, 300.),
            window(4, 600.),
        ];
        let choices = targets(
            &windows,
            &[Rect::new(0., 0., 500., 300.)],
            103,
            &["example.app1".into()],
        );
        assert!(choices.is_empty());
        assert_eq!(step(&choices, None, true), None);
    }

    #[test]
    fn return_rejects_stale_or_obscured_selection_without_picking_a_replacement() {
        let initial = [window(1, 0.)];
        let choices = targets(&initial, &[Rect::new(0., 0., 500., 300.)], 99, &[]);
        let choice = &choices[0];
        let verified =
            |live: &[WindowCandidate]| choice.window.verified_at(choice.point, live, 99, &[]);
        assert!(verified(&initial));
        assert!(!verified(&[]));
        assert!(!verified(&[window(1, 1.)]));
        assert!(!verified(&[window(2, 0.), window(1, 0.)]));
        assert!(!verified(&[WindowCandidate {
            owner_pid: 13,
            ..window(1, 0.)
        }]));
        assert!(!verified(&[WindowCandidate {
            layer: 3,
            ..window(1, 0.)
        }]));
    }

    #[test]
    fn cycle_exposed_windows_on_both_displays_and_wrap() {
        let windows = [window(1, 0.), window(2, 70.), window(3, -200.)];
        let choices = targets(
            &windows,
            &[
                Rect::new(0., 0., 500., 300.),
                Rect::new(-300., 0., 300., 300.),
            ],
            99,
            &[],
        );
        assert_eq!(choices.len(), 3);
        assert!(choices[1].point.x > 200.);
        assert_eq!(choices[2].screen, 1);
        assert_eq!(step(&choices, None, false), Some(0));
        assert_eq!(step(&choices, None, true), Some(2));
        assert_eq!(step(&choices, Some(1), true), Some(2));
        assert_eq!(step(&choices, Some(3), false), Some(0));
        assert_eq!(step(&choices, Some(2), true), Some(0));
    }
}
