use std::io::Cursor;

use image::ImageFormat;
use image::imageops::FilterType;

use crate::types::{ComputerError, NormalizedRect, Rect};

pub const DEFAULT_MAX_ELEMENTS: usize = 2000;
pub const DEFAULT_MAX_DEPTH: usize = 25;
pub const MAX_ICON_DIMENSION: u32 = 64;
pub const DEFAULT_PASTE_READ_TIMEOUT_MS: u64 = 1000;
pub const NORMALIZED_SCALE: f64 = 1000.0;

/// Normalize an element rect in screen coordinates to a window-relative `0..=1000` rect.
pub fn normalize_rect(element: Rect, window: Rect) -> NormalizedRect {
    if !rect_is_finite(element)
        || !rect_is_finite(window)
        || window.width <= 0.0
        || window.height <= 0.0
    {
        return NormalizedRect::ZERO;
    }

    let elem_right = element.x + element.width.max(0.0);
    let elem_bottom = element.y + element.height.max(0.0);

    let x1 =
        ((element.x - window.x) / window.width * NORMALIZED_SCALE).clamp(0.0, NORMALIZED_SCALE);
    let y1 =
        ((element.y - window.y) / window.height * NORMALIZED_SCALE).clamp(0.0, NORMALIZED_SCALE);
    let x2 =
        ((elem_right - window.x) / window.width * NORMALIZED_SCALE).clamp(0.0, NORMALIZED_SCALE);
    let y2 =
        ((elem_bottom - window.y) / window.height * NORMALIZED_SCALE).clamp(0.0, NORMALIZED_SCALE);

    NormalizedRect {
        x: x1,
        y: y1,
        width: (x2 - x1).max(0.0),
        height: (y2 - y1).max(0.0),
    }
}

/// Convert a normalized `0..=1000` window-relative point back to screen coordinates.
/// Rejects NaN, infinite, out-of-range coordinates, or degenerate window bounds.
pub fn denormalize_point(
    norm_x: f64,
    norm_y: f64,
    window: Rect,
) -> Result<(f64, f64), ComputerError> {
    if !norm_x.is_finite() || !norm_y.is_finite() {
        return Err(ComputerError::InvalidCoordinates(format!(
            "normalized coordinates must be finite: ({norm_x}, {norm_y})"
        )));
    }
    if !(0.0..=NORMALIZED_SCALE).contains(&norm_x) || !(0.0..=NORMALIZED_SCALE).contains(&norm_y) {
        return Err(ComputerError::InvalidCoordinates(format!(
            "normalized coordinates out of 0..=1000 range: ({norm_x}, {norm_y})"
        )));
    }
    if !rect_is_finite(window) || window.width <= 0.0 || window.height <= 0.0 {
        return Err(ComputerError::InvalidCoordinates(format!(
            "window bounds must be finite with positive dimensions: {window:?}"
        )));
    }

    let screen_x = window.x + (norm_x / NORMALIZED_SCALE) * window.width;
    let screen_y = window.y + (norm_y / NORMALIZED_SCALE) * window.height;
    Ok((screen_x, screen_y))
}

/// Convert an Apple Vision bounding box (bottom-left origin in `0..=1`) into a
/// top-left `0..=1000` [`NormalizedRect`].
pub fn vision_box_to_normalized(x: f64, y: f64, width: f64, height: f64) -> NormalizedRect {
    if !x.is_finite() || !y.is_finite() || !width.is_finite() || !height.is_finite() {
        return NormalizedRect::ZERO;
    }

    let left = x.clamp(0.0, 1.0);
    let bottom = y.clamp(0.0, 1.0);
    let right = (x + width.max(0.0)).clamp(0.0, 1.0);
    let top_from_bottom = (y + height.max(0.0)).clamp(0.0, 1.0);

    let nx = (left * NORMALIZED_SCALE).clamp(0.0, NORMALIZED_SCALE);
    let ny = ((1.0 - top_from_bottom) * NORMALIZED_SCALE).clamp(0.0, NORMALIZED_SCALE);
    let nw = ((right - left).max(0.0) * NORMALIZED_SCALE).clamp(0.0, NORMALIZED_SCALE - nx);
    let nh =
        ((top_from_bottom - bottom).max(0.0) * NORMALIZED_SCALE).clamp(0.0, NORMALIZED_SCALE - ny);

    NormalizedRect {
        x: nx,
        y: ny,
        width: nw,
        height: nh,
    }
}

/// Returns `true` when an accessibility role name represents a password or secure input field.
pub fn is_secure_role(role: &str) -> bool {
    let lower = role.to_ascii_lowercase();
    lower.contains("secure") || lower.contains("password")
}

/// Redacts element values for secure/password fields by returning `None`.
pub fn redact_element_value(
    role: &str,
    secure_flag: bool,
    value: Option<String>,
) -> Option<String> {
    if secure_flag || is_secure_role(role) {
        None
    } else {
        value
    }
}

/// Decode an icon image and resize it so neither dimension exceeds [`MAX_ICON_DIMENSION`] (64px),
/// preserving aspect ratio, and re-encode as PNG.
pub fn bound_icon_png(raw_png: &[u8]) -> Result<Vec<u8>, ComputerError> {
    let img = image::load_from_memory(raw_png)
        .map_err(|err| ComputerError::ImageError(err.to_string()))?;

    let bounded = if img.width() > MAX_ICON_DIMENSION || img.height() > MAX_ICON_DIMENSION {
        img.resize(MAX_ICON_DIMENSION, MAX_ICON_DIMENSION, FilterType::Lanczos3)
    } else {
        img
    };

    let mut out = Cursor::new(Vec::new());
    bounded
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|err| ComputerError::ImageError(err.to_string()))?;
    Ok(out.into_inner())
}

/// Generate a unique ULID snapshot identifier.
pub fn make_snapshot_id() -> String {
    ulid::Ulid::generate().to_string()
}

/// Construct a deterministic element identifier scoped to a snapshot.
pub fn make_element_id(snapshot_id: &str, index: usize) -> String {
    format!("{snapshot_id}:{index}")
}

fn rect_is_finite(rect: Rect) -> bool {
    rect.x.is_finite() && rect.y.is_finite() && rect.width.is_finite() && rect.height.is_finite()
}

/// Validates that every normalized coordinate in a [`PointerAction`] maps cleanly inside `bounds`.
pub fn validate_pointer_action(
    action: &crate::types::PointerAction,
    bounds: Rect,
) -> Result<(), ComputerError> {
    use crate::types::PointerAction;
    match action {
        PointerAction::Move { x, y }
        | PointerAction::Click { x, y, .. }
        | PointerAction::Down { x, y, .. }
        | PointerAction::Up { x, y, .. }
        | PointerAction::Scroll { x, y, .. } => {
            denormalize_point(*x, *y, bounds)?;
        }
        PointerAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
            ..
        } => {
            denormalize_point(*from_x, *from_y, bounds)?;
            denormalize_point(*to_x, *to_y, bounds)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    fn make_png(width: u32, height: u32) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(width, height, Rgba([10, 120, 240, 255]));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png)
            .expect("encode test png");
        buf.into_inner()
    }

    #[test]
    fn normalize_rect_maps_and_clamps_to_1000_space() {
        let window = Rect::new(100.0, 200.0, 800.0, 400.0);
        let elem = Rect::new(300.0, 300.0, 400.0, 200.0);
        let norm = normalize_rect(elem, window);
        assert!((norm.x - 250.0).abs() < 1e-6);
        assert!((norm.y - 250.0).abs() < 1e-6);
        assert!((norm.width - 500.0).abs() < 1e-6);
        assert!((norm.height - 500.0).abs() < 1e-6);

        // Partially outside window gets clamped into 0..=1000.
        let overflow = Rect::new(0.0, 100.0, 1200.0, 600.0);
        let clamped = normalize_rect(overflow, window);
        assert_eq!(clamped, NormalizedRect::new(0.0, 0.0, 1000.0, 1000.0));
    }

    #[test]
    fn normalize_rect_handles_degenerate_and_non_finite_inputs() {
        let zero_window = Rect::new(0.0, 0.0, 0.0, 500.0);
        assert_eq!(
            normalize_rect(Rect::new(10.0, 10.0, 50.0, 50.0), zero_window),
            NormalizedRect::ZERO
        );
        assert_eq!(
            normalize_rect(
                Rect::new(f64::NAN, 0.0, 10.0, 10.0),
                Rect::new(0.0, 0.0, 100.0, 100.0)
            ),
            NormalizedRect::ZERO
        );
    }

    #[test]
    fn denormalize_point_converts_and_rejects_invalid_values() {
        let window = Rect::new(100.0, 50.0, 1000.0, 500.0);
        let (x, y) = denormalize_point(250.0, 500.0, window).expect("valid point");
        assert!((x - 350.0).abs() < 1e-6);
        assert!((y - 300.0).abs() < 1e-6);

        assert!(denormalize_point(-0.1, 500.0, window).is_err());
        assert!(denormalize_point(1000.1, 500.0, window).is_err());
        assert!(denormalize_point(f64::NAN, 500.0, window).is_err());
        assert!(denormalize_point(500.0, f64::INFINITY, window).is_err());
        assert!(denormalize_point(500.0, 500.0, Rect::new(0.0, 0.0, 0.0, 100.0)).is_err());
    }

    #[test]
    fn vision_box_flips_y_from_bottom_left_to_top_left() {
        // Bottom-left quadrant: x=0.1, y=0.2 (from bottom), width=0.3, height=0.25
        // Top edge from bottom is 0.45 -> from top is 0.55 -> ny = 550.0.
        let rect = vision_box_to_normalized(0.1, 0.2, 0.3, 0.25);
        assert!((rect.x - 100.0).abs() < 1e-6);
        assert!((rect.y - 550.0).abs() < 1e-6);
        assert!((rect.width - 300.0).abs() < 1e-6);
        assert!((rect.height - 250.0).abs() < 1e-6);

        // Top-left corner in Vision is y = 0.8, height = 0.2 -> ny = 0.0, nh = 200.0.
        let top_left = vision_box_to_normalized(0.0, 0.8, 0.5, 0.2);
        assert!((top_left.x - 0.0).abs() < 1e-6);
        assert!((top_left.y - 0.0).abs() < 1e-6);
        assert!((top_left.width - 500.0).abs() < 1e-6);
        assert!((top_left.height - 200.0).abs() < 1e-6);

        assert_eq!(
            vision_box_to_normalized(f64::NAN, 0.0, 0.1, 0.1),
            NormalizedRect::ZERO
        );
    }

    #[test]
    fn secure_role_detection_and_redaction() {
        assert!(is_secure_role("AXSecureTextField"));
        assert!(is_secure_role("PasswordBox"));
        assert!(is_secure_role("password"));
        assert!(is_secure_role("secure_input"));
        assert!(!is_secure_role("AXTextField"));
        assert!(!is_secure_role("Button"));

        assert_eq!(
            redact_element_value("AXSecureTextField", false, Some("s3cr3t".into())),
            None
        );
        assert_eq!(
            redact_element_value("AXTextField", true, Some("s3cr3t".into())),
            None
        );
        assert_eq!(
            redact_element_value("AXTextField", false, Some("hello".into())),
            Some("hello".into())
        );
    }

    #[test]
    fn bound_icon_png_resizes_oversized_icons_preserving_aspect_ratio() {
        let large_png = make_png(256, 128);
        let bounded = bound_icon_png(&large_png).expect("resize oversized icon");
        let decoded = image::load_from_memory(&bounded).expect("decode resized png");
        assert_eq!(decoded.width(), 64);
        assert_eq!(decoded.height(), 32);

        let small_png = make_png(32, 48);
        let kept = bound_icon_png(&small_png).expect("keep small icon");
        let decoded_small = image::load_from_memory(&kept).expect("decode small png");
        assert_eq!(decoded_small.width(), 32);
        assert_eq!(decoded_small.height(), 48);

        assert!(bound_icon_png(b"not a png").is_err());
    }

    #[test]
    fn snapshot_and_element_ids_are_well_formed() {
        let s1 = make_snapshot_id();
        let s2 = make_snapshot_id();
        assert_ne!(s1, s2);
        assert!(s1.parse::<ulid::Ulid>().is_ok());
        assert_eq!(make_element_id(&s1, 42), format!("{s1}:42"));
    }
}
