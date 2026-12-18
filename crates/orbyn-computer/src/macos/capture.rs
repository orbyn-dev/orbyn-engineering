//! Single-window PNG screenshot capture on macOS via ScreenCaptureKit.
//! Strictly scoped to a single requested window ID; never captures unrelated desktop windows.

use objc2::AnyThread;
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSBitmapImageRepPropertyKey, NSDeviceRGBColorSpace,
};
use objc2_foundation::NSDictionary;
use screencapturekit::prelude::*;
use screencapturekit::screenshot_manager::{CGImage, CGImageExt, SCScreenshotManager};
use screencapturekit::shareable_content::SCShareableContentInfo;

use super::cf::screen_recording_granted;
use crate::types::{ComputerError, WindowScreenshot};

/// Captures a single window by `window_id` into an in-memory PNG screenshot.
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

    let (cap_w, cap_h) = if pixel_w > 0 && pixel_h > 0 {
        (pixel_w, pixel_h)
    } else {
        (
            frame.size.width.min(f64::from(u32::MAX)) as u32,
            frame.size.height.min(f64::from(u32::MAX)) as u32,
        )
    };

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

    let png_bytes = cg_image_to_png(&cg_image)?;
    Ok(WindowScreenshot {
        png_bytes,
        width,
        height,
        scale_factor,
    })
}

fn cg_image_to_png(image: &CGImage) -> Result<Vec<u8>, ComputerError> {
    autoreleasepool(|_| {
        let mut rgba = image
            .rgba_data()
            .map_err(|err| ComputerError::ImageError(format!("rgba_data failed: {err:?}")))?;
        let width = isize::try_from(image.width())
            .map_err(|_| ComputerError::ImageError("image width overflow".to_string()))?;
        let height = isize::try_from(image.height())
            .map_err(|_| ComputerError::ImageError("image height overflow".to_string()))?;
        let bytes_per_row = width
            .checked_mul(4)
            .ok_or_else(|| ComputerError::ImageError("row byte size overflow".to_string()))?;
        let height_usize = usize::try_from(height)
            .map_err(|_| ComputerError::ImageError("negative image height".to_string()))?;
        let expected = usize::try_from(bytes_per_row)
            .ok()
            .and_then(|row| row.checked_mul(height_usize))
            .ok_or_else(|| ComputerError::ImageError("buffer size overflow".to_string()))?;
        if rgba.len() < expected {
            return Err(ComputerError::ImageError(format!(
                "RGBA buffer too small: got {}, expected at least {expected}",
                rgba.len()
            )));
        }

        let mut planes = [rgba.as_mut_ptr()];
        // SAFETY: `planes[0]` points to `rgba` which stays alive for the duration of PNG encoding;
        // dimensions and `bytes_per_row` were verified against `rgba.len()`.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                planes.as_mut_ptr(),
                width,
                height,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                bytes_per_row,
                32,
            )
        }
        .ok_or_else(|| {
            ComputerError::ImageError("failed to initialize NSBitmapImageRep".to_string())
        })?;

        let properties = NSDictionary::<NSBitmapImageRepPropertyKey, AnyObject>::new();
        // SAFETY: an empty properties dictionary is valid for PNG encoding on `NSBitmapImageRep`.
        let data = unsafe {
            bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
        }
        .ok_or_else(|| {
            ComputerError::ImageError("failed to encode NSBitmapImageRep as PNG".to_string())
        })?;

        Ok(data.to_vec())
    })
}
