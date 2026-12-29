//! Local-only picker metadata for placement and toggling. Never part of AttachmentSource.
use super::overlay::{Rect, SelectionOutcome, WindowCandidate};
use std::hash::{BuildHasher, RandomState};
use std::sync::LazyLock;

#[derive(serde::Serialize)]
pub struct Selection {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    toggle: bool,
    key: String,
}

impl Selection {
    pub fn from_outcome(outcome: &SelectionOutcome) -> Option<Self> {
        match outcome {
            SelectionOutcome::Window(window, toggle) => {
                Some(Self::new(window.bounds, Some(window), *toggle))
            }
            SelectionOutcome::Element {
                window,
                rect,
                toggle,
                ..
            } => Some(Self::new(*rect, Some(window), *toggle)),
            SelectionOutcome::Region {
                display_x,
                display_y,
                width,
                height,
                ..
            } => Some(Self::new(
                Rect::new(*display_x, *display_y, *width, *height),
                None,
                false,
            )),
            _ => None,
        }
    }

    fn new(rect: Rect, window: Option<&WindowCandidate>, toggle: bool) -> Self {
        // Keep the window identity private and the same key for the life of this app process.
        static KEYS: LazyLock<RandomState> = LazyLock::new(RandomState::new);
        let owner = window.map(|w| (w.window_id, w.owner_pid, &w.app_id));
        let Rect {
            x,
            y,
            width,
            height,
        } = rect;
        let key = KEYS.hash_one((owner, [x, y, width, height].map(f64::to_bits)));
        Self {
            x,
            y,
            width,
            height,
            toggle,
            key: format!("{key:016x}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_preserves_identity_but_different_targets_do_not_collide() {
        let bounds = Rect::new(-700., 30., 512., 290.);
        let mut window = WindowCandidate {
            window_id: 4,
            owner_pid: 90,
            layer: 0,
            app_id: "editor".into(),
            app_name: "Editor".into(),
            title: String::new(),
            bounds,
            alpha: 1.,
            dock_surface: false,
        };
        let first = Selection::new(bounds, Some(&window), false);
        let toggle = Selection::new(bounds, Some(&window), true);
        assert_eq!(first.key, toggle.key);
        assert!(toggle.toggle);
        assert_ne!(
            first.key,
            Selection::new(Rect { x: -699., ..bounds }, Some(&window), false).key
        );
        window.window_id += 1;
        assert_ne!(first.key, Selection::new(bounds, Some(&window), false).key);
        assert!(Selection::from_outcome(&SelectionOutcome::Cancelled).is_none());
    }
}
