//! Window and display screenshot capture and display enumeration on macOS via
//! ScreenCaptureKit and CoreGraphics.

use std::ffi::c_void;

use screencapturekit::prelude::*;
use screencapturekit::screenshot_manager::{CGImage, CGImageExt, SCScreenshotManager};
use screencapturekit::shareable_content::SCShareableContentInfo;

use super::cf::{CGRect as CfCGRect, screen_recording_granted};
use crate::screenshot::{
    DEFAULT_JPEG_QUALITY, MAX_CAPTURE_WIDTH, downscale_dimensions, encode_rgba_jpeg,
};
use crate::stream::{is_excluded_overlay_window, is_excluded_stream_app};
use crate::types::{ComputerError, NativeDisplay, Rect, WindowScreenshot};

type CGDirectDisplayID = u32;
type CGError = i32;
type CGDisplayModeRef = *const c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetActiveDisplayList(
        max_displays: u32,
        active_displays: *mut CGDirectDisplayID,
        display_count: *mut u32,
    ) -> CGError;
    fn CGDisplayBounds(display: CGDirectDisplayID) -> CfCGRect;
    fn CGMainDisplayID() -> CGDirectDisplayID;
    fn CGDisplayCopyDisplayMode(display: CGDirectDisplayID) -> CGDisplayModeRef;
    fn CGDisplayModeGetPixelWidth(mode: CGDisplayModeRef) -> usize;
    fn CGDisplayModeGetWidth(mode: CGDisplayModeRef) -> usize;
    fn CGDisplayModeRelease(mode: CGDisplayModeRef);
}

/// Lists active macOS displays with logical bounds, main-display flag, and backing scale factor.
pub fn list_displays() -> Result<Vec<NativeDisplay>, ComputerError> {
    let mut count: u32 = 0;
    // SAFETY: passing null buffer with `max_displays = 0` queries the active display count.
    let err = unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut count) };
    if err != 0 {
        return Err(ComputerError::PlatformError(format!(
            "CGGetActiveDisplayList count failed with error {err}"
        )));
    }
    if count == 0 {
        return Ok(Vec::new());
    }

    let mut ids = vec![0_u32; count as usize];
    let mut actual: u32 = 0;
    // SAFETY: `ids` has capacity `count` and `actual` is a valid out-pointer.
    let err = unsafe { CGGetActiveDisplayList(count, ids.as_mut_ptr(), &mut actual) };
    if err != 0 {
        return Err(ComputerError::PlatformError(format!(
            "CGGetActiveDisplayList failed with error {err}"
        )));
    }
    ids.truncate(actual as usize);

    // SAFETY: `CGMainDisplayID` takes no arguments and returns the main display ID.
    let main_id = unsafe { CGMainDisplayID() };
    let mut displays = Vec::with_capacity(ids.len());

    for id in ids {
        // SAFETY: `id` is an active display ID from `CGGetActiveDisplayList`.
        let cg_rect = unsafe { CGDisplayBounds(id) };
        let bounds = Rect::new(
            cg_rect.origin.x,
            cg_rect.origin.y,
            cg_rect.size.width,
            cg_rect.size.height,
        );
        let scale_factor = display_backing_scale(id, cg_rect.size.width);

        displays.push(NativeDisplay {
            id,
            bounds,
            is_main: id == main_id,
            scale_factor,
        });
    }

    Ok(displays)
}

fn display_backing_scale(display_id: CGDirectDisplayID, logical_width: f64) -> f64 {
    // SAFETY: `CGDisplayCopyDisplayMode` returns an owned mode or null.
    let mode = unsafe { CGDisplayCopyDisplayMode(display_id) };
    if !mode.is_null() {
        // SAFETY: `mode` is non-null and released immediately after reading dimensions.
        let (pixel_w, point_w) = unsafe {
            (
                CGDisplayModeGetPixelWidth(mode),
                CGDisplayModeGetWidth(mode),
            )
        };
        unsafe { CGDisplayModeRelease(mode) };
        if point_w > 0 && pixel_w > 0 {
            return pixel_w as f64 / point_w as f64;
        }
        if logical_width > 0.0 && pixel_w > 0 {
            return pixel_w as f64 / logical_width;
        }
    }
    1.0
}

fn resolve_backing_scale(info_scale: Option<f32>, filter_scale: f32, fallback: Option<f64>) -> f64 {
    if let Some(s) = info_scale.filter(|s| s.is_finite() && *s > 0.0) {
        return f64::from(s);
    }
    if filter_scale.is_finite() && filter_scale > 0.0 {
        return f64::from(filter_scale);
    }
    fallback
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0)
}

fn window_owner(w: &SCWindow) -> (Option<String>, Option<String>) {
    w.owning_application().map_or((None, None), |app| {
        let (b, n) = (app.bundle_identifier(), app.application_name());
        (
            (!b.trim().is_empty()).then_some(b),
            (!n.trim().is_empty()).then_some(n),
        )
    })
}

fn should_exclude_from_display(
    title: Option<&str>,
    bundle: Option<&str>,
    name: Option<&str>,
) -> bool {
    is_excluded_overlay_window(title) || is_excluded_stream_app(bundle, name)
}

fn is_protected_window_app(bundle: Option<&str>, name: Option<&str>) -> bool {
    orbyn_contracts::is_protected_app(bundle.unwrap_or(""), name.unwrap_or(""), &[])
}

/// Captures a full display (or the main display when `display_id` is `None`) into a compact,
/// downscaled in-memory JPEG screenshot.
pub fn capture_display_png(display_id: Option<u32>) -> Result<WindowScreenshot, ComputerError> {
    if !screen_recording_granted() {
        return Err(ComputerError::PermissionDenied {
            permission: "screen_recording".to_string(),
            detail: "Screen Recording permission is not granted".to_string(),
        });
    }

    let content = SCShareableContent::get()
        .map_err(|err| ComputerError::PlatformError(format!("SCShareableContent::get: {err:?}")))?;

    let displays = content.displays();
    let target = if let Some(requested_id) = display_id {
        displays
            .into_iter()
            .find(|d| d.display_id() == requested_id)
            .ok_or_else(|| {
                ComputerError::PlatformError(format!("display not found: {requested_id}"))
            })?
    } else {
        // SAFETY: `CGMainDisplayID` takes no arguments and returns the main display ID.
        let main_id = unsafe { CGMainDisplayID() };
        displays
            .iter()
            .find(|d| d.display_id() == main_id)
            .cloned()
            .or_else(|| displays.into_iter().next())
            .ok_or_else(|| {
                ComputerError::PlatformError("no shareable displays found".to_string())
            })?
    };

    let frame = target.frame();
    let all_windows = content.windows();
    let excluded: Vec<&SCWindow> = all_windows
        .iter()
        .filter(|w| {
            let (b, n) = window_owner(w);
            should_exclude_from_display(w.title().as_deref(), b.as_deref(), n.as_deref())
        })
        .collect();
    let filter = SCContentFilter::create()
        .with_display(&target)
        .with_excluding_windows(&excluded)
        .build()
        .map_err(|err| {
            ComputerError::PlatformError(format!("SCContentFilter::with_display: {err:?}"))
        })?;

    let info = SCShareableContentInfo::for_filter(&filter);
    let (pixel_w, pixel_h) = info.as_ref().map(|i| i.pixel_size()).unwrap_or((0, 0));
    let scale_factor = resolve_backing_scale(
        info.as_ref().map(|i| i.point_pixel_scale()),
        filter.point_pixel_scale(),
        Some(display_backing_scale(target.display_id(), frame.size.width)),
    );

    let (raw_w, raw_h) = if pixel_w > 0 && pixel_h > 0 {
        (pixel_w, pixel_h)
    } else if target.width() > 0 && target.height() > 0 {
        (target.width(), target.height())
    } else {
        (
            frame.size.width.max(1.0).min(f64::from(u32::MAX)) as u32,
            frame.size.height.max(1.0).min(f64::from(u32::MAX)) as u32,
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

    let image_bytes = cg_image_to_jpeg(&cg_image, width, height)?;
    Ok(WindowScreenshot {
        png_bytes: image_bytes,
        width,
        height,
        scale_factor,
    })
}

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

    let (bundle, name) = window_owner(&target);
    if is_protected_window_app(bundle.as_deref(), name.as_deref()) {
        return Err(ComputerError::PermissionDenied {
            permission: "protected_app".to_string(),
            detail: format!("Refusing to capture protected application window ({window_id})"),
        });
    }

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

    let info = SCShareableContentInfo::for_filter(&filter);
    let (pixel_w, pixel_h) = info.as_ref().map(|i| i.pixel_size()).unwrap_or((0, 0));
    let scale_factor = resolve_backing_scale(
        info.as_ref().map(|i| i.point_pixel_scale()),
        filter.point_pixel_scale(),
        None,
    );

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screenshot::detect_mime_type;

    #[test]
    fn excludes_protected_apps_overlays_and_preserves_true_scale_and_mime() {
        assert!(should_exclude_from_display(
            Some("Orbyn Computer Overlay"),
            None,
            None
        ));
        assert!(should_exclude_from_display(
            None,
            Some("com.1password.1password"),
            Some("1Password")
        ));
        assert!(should_exclude_from_display(
            None,
            Some("com.ledger.live"),
            Some("Ledger Live")
        ));
        assert!(!should_exclude_from_display(
            Some("Docs"),
            Some("com.apple.Safari"),
            Some("Safari")
        ));

        assert!(is_protected_window_app(
            Some("com.apple.keychainaccess"),
            Some("Keychain Access")
        ));
        assert!(is_protected_window_app(
            Some("com.chase.banking"),
            Some("Chase")
        ));
        assert!(!is_protected_window_app(
            Some("com.apple.Safari"),
            Some("Safari")
        ));

        assert_eq!(resolve_backing_scale(Some(2.0), 1.0, Some(1.0)), 2.0);
        assert_eq!(resolve_backing_scale(None, 2.0, Some(1.0)), 2.0);
        assert_eq!(resolve_backing_scale(Some(0.0), f32::NAN, Some(2.0)), 2.0);
        assert_eq!(resolve_backing_scale(None, 0.0, Some(-1.0)), 1.0);

        let jpeg = encode_rgba_jpeg(&[128u8; 4 * 4 * 4], 4, 4, DEFAULT_JPEG_QUALITY).unwrap();
        assert_eq!(detect_mime_type(&jpeg), "image/jpeg");
        assert_eq!(detect_mime_type(&[0x89, 0x50, 0x4E, 0x47]), "image/png");
    }
}
