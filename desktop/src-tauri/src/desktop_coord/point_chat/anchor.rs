//! Quartz and AppKit share logical points, including on mixed-scale desktops.
//! Use AppKit's visible frames to exclude the Dock and menu bar.
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[cfg(any(target_os = "macos", test))]
impl Anchor {
    fn valid(self) -> bool {
        self.width > 0.
            && self.height > 0.
            && self.x.is_finite()
            && self.y.is_finite()
            && self.right().is_finite()
            && self.bottom().is_finite()
    }

    fn right(self) -> f64 {
        self.x + self.width
    }
    fn bottom(self) -> f64 {
        self.y + self.height
    }

    fn overlap(self, other: Self) -> f64 {
        (self.right().min(other.right()) - self.x.max(other.x)).max(0.)
            * (self.bottom().min(other.bottom()) - self.y.max(other.y)).max(0.)
    }

    fn beside(self, screens: impl Iterator<Item = Self>, height: f64) -> Option<Self> {
        if !self.valid() {
            return None;
        }
        let screen = screens
            .filter(|s| s.valid() && self.overlap(*s) > 0.)
            .max_by(|a, b| self.overlap(*a).total_cmp(&self.overlap(*b)))?;
        let gap = 12_f64.min((screen.width.min(screen.height) - 1.).max(0.) / 2.);
        let left = screen.x + gap;
        let right = screen.right() - gap;
        let top = screen.y + gap;
        let bottom = screen.bottom() - gap;
        let width = 540_f64.min(right - left);
        let height = height.min(bottom - top);
        let x = self.x.clamp(left, (right - width).max(left));
        let y = self.y.clamp(top, (bottom - height).max(top));
        let after = self.right() + gap;
        let before = self.x - gap;
        let (x, y, width) = if after + width <= right {
            (after, y, width)
        } else if before - width >= left {
            (before - width, y, width)
        } else if self.bottom() + gap + height <= bottom {
            (x, self.bottom() + gap, width)
        } else if self.y - gap - height >= top {
            (x, self.y - gap - height, width)
        } else if (right - after).max(before - left) >= 320. {
            // A compact side panel avoids covering a tall selection.
            if right - after >= before - left {
                (after, y, right - after)
            } else {
                (left, y, before - left)
            }
        } else {
            // A selection filling the display leaves no free side. Use the lower edge.
            (x, bottom - height, width)
        };
        Some(Self {
            x,
            y,
            width,
            height,
        })
    }
}

#[cfg(target_os = "macos")]
pub(super) fn place(
    panel: &tauri::WebviewWindow,
    anchor: Anchor,
    height: u32,
) -> Result<Option<Anchor>, &'static str> {
    use crate::quick_launcher::window_placement::{AppKitRect, appkit_rect_to_logical_bounds};
    use objc2_app_kit::NSScreen;
    use objc2_foundation::MainThreadMarker;
    use tauri::{LogicalPosition, LogicalSize};

    let Some(main) = MainThreadMarker::new() else {
        return Ok(None);
    };
    let screens = NSScreen::screens(main);
    let Some(primary) = screens.firstObject() else {
        return Ok(None);
    };
    let primary_height = primary.frame().size.height;
    let visible = screens.iter().map(|screen| {
        let r = screen.visibleFrame();
        let b = appkit_rect_to_logical_bounds(
            AppKitRect {
                x: r.origin.x,
                y: r.origin.y,
                width: r.size.width,
                height: r.size.height,
            },
            primary_height,
        );
        Anchor {
            x: b.x,
            y: b.y,
            width: b.width,
            height: b.height,
        }
    });
    let Some(rect) = anchor.beside(visible, f64::from(height.clamp(64, 680))) else {
        return Ok(None);
    };
    panel
        .set_size(LogicalSize::new(rect.width, rect.height))
        .map_err(|_| super::UNAVAILABLE)?;
    panel
        .set_position(LogicalPosition::new(rect.x, rect.y))
        .map_err(|_| super::UNAVAILABLE)?;
    Ok(Some(rect))
}

#[cfg(target_os = "macos")]
pub(super) fn unmoved(panel: &tauri::WebviewWindow, last: Anchor) -> bool {
    let (Ok(position), Ok(scale)) = (panel.outer_position(), panel.scale_factor()) else {
        return false;
    };
    let point = position.to_logical::<f64>(scale);
    (point.x - last.x).abs() <= 1. && (point.y - last.y).abs() <= 1.
}

#[cfg(test)]
mod tests {
    use super::super::Operation;
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Anchor {
        Anchor {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn show_accepts_old_and_anchored_payloads_only() {
        assert!(matches!(
            serde_json::from_str::<Operation>(r#"{"kind":"show"}"#),
            Ok(Operation::Show { anchor: None })
        ));
        let input = r#"{"kind":"show","anchor":{"x":-400,"y":15,"width":90,"height":20}}"#;
        assert!(matches!(
            serde_json::from_str::<Operation>(input),
            Ok(Operation::Show { anchor: Some(_) })
        ));
        assert!(serde_json::from_str::<Operation>(&input.replace("width", "unknown")).is_err());
    }

    #[test]
    fn chooses_largest_overlap_and_flips_on_negative_displays() {
        let screens = [
            rect(-1440., -100., 1440., 960.),
            rect(0., 24., 1920., 1000.),
        ];
        let place = |r: Anchor| r.beside(screens.into_iter(), 228.).unwrap();
        assert_eq!(
            place(rect(-1420., -90., 80., 20.)),
            rect(-1328., -88., 540., 228.)
        );
        assert_eq!(
            place(rect(-190., 800., 200., 30.)),
            rect(-742., 620., 540., 228.)
        );
        assert_eq!(
            place(rect(300., 24., 1400., 500.)),
            rect(300., 536., 540., 228.)
        );
        assert_eq!(
            place(rect(300., 400., 1400., 600.)),
            rect(300., 160., 540., 228.)
        );
    }

    #[test]
    fn compacts_and_clamps_or_requests_cursor_fallback() {
        let screen = rect(0., 0., 1000., 740.);
        let place = |r: Anchor| r.beside([screen].into_iter(), 228.);
        assert_eq!(
            place(rect(10., 0., 600., 740.)),
            Some(rect(622., 12., 366., 228.))
        );
        assert_eq!(place(rect(1200., 0., 20., 20.)), None);
        assert_eq!(place(rect(0., 0., 0., 10.)), None);
        assert_eq!(place(rect(f64::NAN, 0., 10., 10.)), None);
        let small = rect(0., 0., 320., 200.);
        assert_eq!(
            small.beside([small].into_iter(), 228.),
            Some(rect(12., 12., 296., 176.))
        );
    }
}
