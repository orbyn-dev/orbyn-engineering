//! Single-window screenshot capture on macOS via ScreenCaptureKit.
//! Strictly scoped to a single requested window ID; never captures unrelated desktop windows.

use screencapturekit::prelude::*;
use screencapturekit::screenshot_manager::{CGImage, CGImageExt, SCScreenshotManager};
use screencapturekit::shareable_content::SCShareableContentInfo;

use super::cf::screen_recording_granted;
use crate::screenshot::{
    DEFAULT_JPEG_QUALITY, MAX_CAPTURE_WIDTH, downscale_dimensions, encode_rgba_jpeg,
};
use crate::types::{ComputerError, WindowScreenshot};

/// Captures a single window by `window_id` into a compact, downscaled in-memory JPEG screenshot.
pub fn capture_window_png(window_id: u64) -> Result<WindowScreenshot, ComputerError> {
    if !screen_recording_granted() {
        return Err(ComputerError::PermissionDenied {
            permission: "screen_recording".to_string(),
            detail: "Screen Recording permission is not granted".to_string(),
        });
    }

    let content = SCShareableContent::get()
        .map_err(|err| ComputerError::PlatformError(format!("SCShareableContent::get: {err:?}")))?;

    let target = content
        .windows()
        .into_iter()
        .find(|w| u64::from(w.window_id()) == window_id)
        .ok_or(ComputerError::WindowNotFound(window_id))?;

    let frame = target.frame();
    if frame.size.width < 1.0 || frame.size.height < 1.0 {
        return Err(ComputerError::WindowNotFound(window_id));
    }

    let filter = SCContentFilter::create()
        .with_window(&target)
        .build()
        .map_err(|err| {
            ComputerError::PlatformError(format!("SCContentFilter::with_window: {err:?}"))
        })?;

    let (pixel_w, pixel_h) = SCShareableContentInfo::for_filter(&filter)
        .map(|info| info.pixel_size())
        .unwrap_or((0, 0));

    let (raw_w, raw_h) = if pixel_w > 0 && pixel_h > 0 {
        (pixel_w, pixel_h)
    } else {
        (
            frame.size.width.min(f64::from(u32::MAX)) as u32,
            frame.size.height.min(f64::from(u32::MAX)) as u32,
        )
    };
    let (cap_w, cap_h) = downscale_dimensions(raw_w, raw_h, MAX_CAPTURE_WIDTH);

    let config = SCStreamConfiguration::new()
        .with_width(cap_w)
        .with_height(cap_h);

    let cg_image = SCScreenshotManager::capture_image(&filter, &config).map_err(|err| {
        ComputerError::PlatformError(format!("SCScreenshotManager::capture_image: {err:?}"))
    })?;

    let width = u32::try_from(cg_image.width())
        .map_err(|_| ComputerError::ImageError("captured image width overflow".to_string()))?;
    let height = u32::try_from(cg_image.height())
        .map_err(|_| ComputerError::ImageError("captured image height overflow".to_string()))?;
    let scale_factor = if frame.size.width > 0.0 {
        f64::from(width) / frame.size.width
    } else {
        1.0
    };

    let image_bytes = cg_image_to_jpeg(&cg_image, width, height)?;
    Ok(WindowScreenshot {
        png_bytes: image_bytes,
        width,
        height,
        scale_factor,
    })
}

fn cg_image_to_jpeg(image: &CGImage, width: u32, height: u32) -> Result<Vec<u8>, ComputerError> {
    let rgba = image
        .rgba_data()
        .map_err(|err| ComputerError::ImageError(format!("rgba_data failed: {err:?}")))?;
    encode_rgba_jpeg(&rgba, width, height, DEFAULT_JPEG_QUALITY)
}
