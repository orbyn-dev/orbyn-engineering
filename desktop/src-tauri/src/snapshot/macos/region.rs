//! A display filter must never admit a window first seen after the picker closed.
use super::overlay::{self, WindowCandidate};
use super::{Failure, Rect, RegionFailure, SCWindow};

pub(super) fn capture_failure() -> Failure {
    if super::screen_recording_granted() {
        Failure::Region(RegionFailure::Capture)
    } else {
        Failure::permission(None)
    }
}

pub(super) fn verify(
    pinned: &[WindowCandidate],
    region: Rect,
    own: i32,
    excluded: &dyn Fn(&str, &str) -> bool,
) -> Result<(), Failure> {
    let live = overlay::macos_windows::snapshot_window_candidates();
    match overlay::region::pin(region, &live, own, excluded) {
        Ok(now) if now == pinned => Ok(()),
        Err(overlay::region::PinFailure::Excluded { app_name }) => {
            Err(Failure::Excluded { app_name })
        }
        _ => Err(Failure::Region(RegionFailure::Unverified)),
    }
}

pub(super) fn allowed_windows<'a>(
    windows: &'a [SCWindow],
    pinned: &[WindowCandidate],
    excluded: &dyn Fn(&str, &str) -> bool,
) -> Result<Vec<&'a SCWindow>, Failure> {
    if pinned.is_empty() {
        return Err(Failure::Region(RegionFailure::Empty));
    }
    let unverified = Failure::Region(RegionFailure::Unverified);
    pinned
        .iter()
        .map(|w| {
            let live = windows
                .iter()
                .find(|window| window.window_id() == w.window_id)
                .ok_or_else(|| unverified.clone())?;
            let app = live
                .owning_application()
                .ok_or_else(|| unverified.clone())?;
            let f = live.frame();
            let bounds = Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height);
            let (bundle, name) = (app.bundle_identifier(), app.application_name());
            if !live.is_on_screen()
                || live.window_layer() != w.layer
                || !w.matches_live(live.window_id(), app.process_id(), &bundle, bounds)
            {
                return Err(unverified.clone());
            }
            if excluded(&bundle, &name) {
                return Err(Failure::Excluded { app_name: name });
            }
            Ok(live)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_uses_display_points_and_actual_image_pixels() {
        use super::super::overlay::{
            PixelRect, backing_pixel_dimensions, region_to_backing_pixel_rect,
        };
        let display = Rect::new(0., 0., 1440., 900.);
        let drag = Rect::new(480., 267., 680., 110.);
        for scale in [2., 0.] {
            let (width, height) =
                backing_pixel_dimensions(display.width, display.height, scale, 2.).unwrap();
            assert_eq!(
                region_to_backing_pixel_rect(drag, display, width, height),
                Some(PixelRect::new(960, 534, 1360, 220))
            );
        }
        assert_eq!(
            region_to_backing_pixel_rect(drag, display, 1440, 900),
            Some(PixelRect::new(480, 267, 680, 110))
        );
    }
}
