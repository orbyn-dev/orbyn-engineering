//! macOS window and region capture through ScreenCaptureKit with interactive Point & Chat selection.

#![cfg(target_os = "macos")]

use std::ffi::{c_char, c_int, c_void};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use objc2::AnyThread;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSBitmapImageRepPropertyKey, NSDeviceRGBColorSpace,
};
use objc2_foundation::NSDictionary;
use screencapturekit::prelude::*;
use screencapturekit::screenshot_manager::{CGImage, CGImageExt, SCScreenshotManager};
use screencapturekit::shareable_content::SCShareableContentInfo;
use tauri::AppHandle;

use super::flow::{Captured, Capturer, Failure};
use super::overlay::{
    self, Rect, SelectionOutcome, backing_pixel_dimensions, crop_rgba, diagnose_capture_error,
    region_to_backing_pixel_rect, select_display_for_region,
};
use super::setup::SetupPlatform;
use super::state::{Permissions, PlatformFacts};

const NEEDS_MACOS_14: &str = "Snap Shot needs macOS 14 or newer.";
const SCREEN_RECORDING_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";
const INTERACTIVE_SELECTION_TIMEOUT: Duration = Duration::from_secs(120);

/// The C `Boolean` type is an `unsigned char`, not Rust's `bool`.
type Boolean = u8;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> Boolean;
    // SAFETY: takes no arguments, touches no memory, and only asks macOS to show the one
    // Screen Recording prompt for this process.
    fn CGRequestScreenCaptureAccess() -> Boolean;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> Boolean;
}

unsafe extern "C" {
    fn sysctlbyname(
        name: *const c_char,
        oldp: *mut c_void,
        oldlenp: *mut usize,
        newp: *mut c_void,
        newlen: usize,
    ) -> c_int;
}

pub fn supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        let mut size = 32_usize;
        let mut buffer = [0_u8; 32];
        // SAFETY: sysctlbyname writes at most `size` bytes into `buffer` and updates `size`.
        let result = unsafe {
            sysctlbyname(
                c"kern.osproductversion".as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if result != 0 {
            return false;
        }
        let length = size.min(buffer.len());
        let version = std::str::from_utf8(&buffer[..length]).unwrap_or("");
        version
            .trim_end_matches('\0')
            .split('.')
            .next()
            .and_then(|major| major.parse::<u32>().ok())
            .unwrap_or(0)
            >= 14
    })
}

fn screen_recording_granted() -> bool {
    // SAFETY: the function takes nothing and only reads the Screen Recording grant.
    unsafe { CGPreflightScreenCaptureAccess() != 0 }
}

fn accessibility_granted() -> bool {
    // SAFETY: the function takes nothing and only reads the Accessibility grant.
    unsafe { AXIsProcessTrusted() != 0 }
}

fn is_ad_hoc_signed() -> bool {
    crate::computer_safety::PermissionsGuide::default()
        .status()
        .ad_hoc_signed
        .unwrap_or(false)
}

pub fn setup_platform() -> impl SetupPlatform {
    MacSetup
}

struct MacSetup;

impl SetupPlatform for MacSetup {
    fn screen_recording_granted(&self) -> bool {
        screen_recording_granted()
    }

    fn request_screen_recording(&self) {
        // SAFETY: the function takes nothing and touches no memory; it only asks macOS to
        // show the Screen Recording prompt for this process.
        unsafe {
            CGRequestScreenCaptureAccess();
        }
    }

    fn open_screen_recording_settings(&self) {
        // Best effort: the state answer still reports the grant. The argument is fixed here,
        // never built from page input, and there is no shell.
        let mut command = Command::new("/usr/bin/open");
        crate::child_env::for_tool(&mut command);
        let _ = command
            .arg(SCREEN_RECORDING_SETTINGS)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

pub fn facts() -> PlatformFacts {
    let supported = supported();
    PlatformFacts {
        supported,
        platform: "macos",
        message: (!supported).then(|| NEEDS_MACOS_14.to_owned()),
        permissions: Permissions {
            screen_recording: screen_recording_granted(),
            accessibility: accessibility_granted(),
        },
    }
}

pub fn capturer(
    app: AppHandle,
    own_bundle_id: &str,
    include_accessibility: bool,
    excluded_apps: Vec<String>,
) -> Box<dyn Capturer> {
    Box::new(MacCapturer {
        app,
        own_bundle_id: own_bundle_id.to_owned(),
        include_accessibility,
        excluded_apps,
        stop: Arc::new(AtomicBool::new(false)),
        active_session: Mutex::new(None),
    })
}

struct MacCapturer {
    app: AppHandle,
    own_bundle_id: String,
    include_accessibility: bool,
    excluded_apps: Vec<String>,
    /// Set by the flow when the capture is discarded or times out, so overlay & AX reads stop.
    stop: Arc<AtomicBool>,
    active_session: Mutex<Option<u64>>,
}

impl MacCapturer {
    fn capture_interactive(
        &self,
        is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(Failure::Cancelled);
        }
        if !supported() {
            return Err(warn_err("macos_version", NEEDS_MACOS_14));
        }
        if !screen_recording_granted() {
            return Err(fail_sc(
                "CGPreflightScreenCaptureAccess",
                "Screen Recording TCC access not granted",
            ));
        }

        let own_pid = i32::try_from(std::process::id()).unwrap_or(i32::MAX);
        let outcome = overlay::macos::run_selection(
            &self.app,
            own_pid,
            &self.own_bundle_id,
            self.excluded_apps.clone(),
            Arc::clone(&self.stop),
            &self.active_session,
        )
        .map_err(|err| warn_err("overlay::run_selection", &err))?;

        if self.stop.load(Ordering::SeqCst) {
            return Err(Failure::Cancelled);
        }
        match outcome {
            SelectionOutcome::Cancelled => Err(Failure::Cancelled),
            SelectionOutcome::Window {
                window_id,
                app_id,
                app_name,
                title,
                rect,
            } => self.capture_selected_window(
                window_id,
                own_pid,
                app_id,
                app_name,
                title,
                rect,
                is_excluded,
            ),
            SelectionOutcome::Region {
                display_x,
                display_y,
                width,
                height,
                monitor_scale,
            } => self.capture_selected_region(
                Rect::new(display_x, display_y, width, height),
                monitor_scale,
                own_pid,
                is_excluded,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn capture_selected_window(
        &self,
        window_id: u32,
        own_pid: i32,
        fallback_app_id: String,
        fallback_app_name: String,
        fallback_title: String,
        selected_rect: Rect,
        is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure> {
        let content = SCShareableContent::get()
            .map_err(|e| fail_sc("SCShareableContent::get", &e.to_string()))?;
        let Some(live) = content
            .windows()
            .into_iter()
            .find(|w| w.window_id() == window_id)
        else {
            tracing::warn!(target: "snapshot::macos", window_id, "Selected window disappeared");
            return Err(Failure::NoWindow);
        };

        let application = live.owning_application();
        let app_id = application
            .as_ref()
            .map(|a| a.bundle_identifier())
            .filter(|id| !id.is_empty())
            .unwrap_or(fallback_app_id);
        let app_name = application
            .as_ref()
            .map(|a| a.application_name())
            .filter(|n| !n.is_empty())
            .or_else(|| (!fallback_app_name.is_empty()).then_some(fallback_app_name))
            .unwrap_or_else(|| "Window".to_owned());
        let window_title = live.title().unwrap_or(fallback_title);
        if application
            .as_ref()
            .is_some_and(|a| a.process_id() == own_pid)
            || is_excluded(&app_id, &app_name)
        {
            return Err(Failure::Excluded { app_name });
        }

        let filter = SCContentFilter::create()
            .with_window(&live)
            .build()
            .map_err(|e| fail_sc("SCContentFilter::with_window", &e.to_string()))?;
        let frame = live.frame();
        let fw = if frame.size.width >= 1.0 {
            frame.size.width
        } else {
            selected_rect.width
        };
        let fh = if frame.size.height >= 1.0 {
            frame.size.height
        } else {
            selected_rect.height
        };
        let (width, height) = resolve_filter_backing_size(&filter, fw, fh, 1.0).ok_or_else(|| {
            tracing::warn!(target: "snapshot::macos", window_id, "Selected window has empty bounds");
            Failure::NoWindow
        })?;

        let config = SCStreamConfiguration::new()
            .with_width(width)
            .with_height(height)
            .with_shows_cursor(false);
        let image = SCScreenshotManager::capture_image(&filter, &config)
            .map_err(|e| fail_sc("SCScreenshotManager::capture_image", &e.to_string()))?;
        let (png, actual_w, actual_h) = encode_cgimage_png(&image)?;

        let accessible_text = if self.include_accessibility && !self.stop.load(Ordering::SeqCst) {
            application.as_ref().and_then(|app| {
                let id = super::accessible::WindowIdentity {
                    number: Some(i64::from(window_id)),
                    title: window_title.clone(),
                };
                super::ax::read_window_text(app.process_id(), &id, &self.stop)
            })
        } else {
            None
        };

        Ok(Captured {
            png,
            app_name,
            window_title,
            app_id,
            width: Some(actual_w),
            height: Some(actual_h),
            accessible_text,
        })
    }

    fn capture_selected_region(
        &self,
        region_cg: Rect,
        monitor_scale: f64,
        own_pid: i32,
        is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure> {
        let content = SCShareableContent::get()
            .map_err(|e| fail_sc("SCShareableContent::get", &e.to_string()))?;
        let displays = content.displays();
        let frames: Vec<Rect> = displays
            .iter()
            .map(|d| {
                let f = d.frame();
                Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height)
            })
            .collect();
        let Some(idx) = select_display_for_region(region_cg, &frames) else {
            return Err(warn_err(
                "select_display_for_region",
                "No shareable macOS display matched the selected region.",
            ));
        };
        let (target_display, display_cg) = (&displays[idx], frames[idx]);
        let display_id = target_display.display_id();

        let all_windows = content.windows();
        let excluded: Vec<&SCWindow> = all_windows
            .iter()
            .filter(|w| {
                let Some(app) = w.owning_application() else {
                    return false;
                };
                let (bundle, name) = (app.bundle_identifier(), app.application_name());
                app.process_id() == own_pid
                    || (!self.own_bundle_id.is_empty()
                        && bundle.eq_ignore_ascii_case(&self.own_bundle_id))
                    || is_excluded(&bundle, &name)
            })
            .collect();

        let filter = SCContentFilter::create()
            .with_display(target_display)
            .with_excluding_windows(&excluded)
            .build()
            .map_err(|e| fail_sc("SCContentFilter::with_display", &e.to_string()))?;
        let (cap_w, cap_h) = resolve_filter_backing_size(
            &filter,
            display_cg.width,
            display_cg.height,
            monitor_scale,
        )
        .ok_or_else(|| {
            warn_err(
                "resolve_filter_backing_size",
                &format!("Display {display_id} reported invalid backing dimensions."),
            )
        })?;

        let config = SCStreamConfiguration::new()
            .with_width(cap_w)
            .with_height(cap_h)
            .with_shows_cursor(false);
        let image = SCScreenshotManager::capture_image(&filter, &config)
            .map_err(|e| fail_sc("SCScreenshotManager::capture_image", &e.to_string()))?;
        let (img_w, img_h) = cg_size(&image)?;
        let rgba = image
            .rgba_data()
            .map_err(|e| fail_sc("CGImage::rgba_data", &e.to_string()))?;

        let crop = region_to_backing_pixel_rect(region_cg, display_cg, img_w, img_h, monitor_scale)
            .ok_or_else(|| {
                warn_err(
                    "region_to_backing_pixel_rect",
                    "Selected region fell outside the captured display bounds.",
                )
            })?;
        let mut cropped = crop_rgba(&rgba, img_w, img_h, crop)
            .ok_or_else(|| warn_err("crop_rgba", "Failed to crop captured display pixels."))?;
        let png = encode_rgba_to_png(&mut cropped, crop.width, crop.height)?;

        Ok(Captured {
            png,
            app_name: "Screen Region".to_owned(),
            window_title: format!("{} × {}", crop.width, crop.height),
            app_id: String::new(),
            width: Some(crop.width),
            height: Some(crop.height),
            accessible_text: None,
        })
    }
}

impl Capturer for MacCapturer {
    fn capture_frontmost(
        &self,
        is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure> {
        self.capture_interactive(is_excluded)
    }

    fn timeout_override(&self) -> Option<Duration> {
        Some(INTERACTIVE_SELECTION_TIMEOUT)
    }

    fn cancel(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.active_session.lock()
            && let Some(session_id) = guard.take()
        {
            overlay::macos::dismiss_session(&self.app, session_id);
        }
    }
}

fn resolve_filter_backing_size(
    filter: &SCContentFilter,
    fallback_w: f64,
    fallback_h: f64,
    monitor_scale: f64,
) -> Option<(u32, u32)> {
    if let Some(info) = SCShareableContentInfo::for_filter(filter) {
        let r = info.content_rect();
        if let Some(dims) = backing_pixel_dimensions(
            r.size.width,
            r.size.height,
            f64::from(info.point_pixel_scale()),
            monitor_scale,
        ) {
            return Some(dims);
        }
    }
    backing_pixel_dimensions(
        fallback_w,
        fallback_h,
        f64::from(filter.point_pixel_scale()),
        monitor_scale,
    )
}

fn warn_err(stage: &str, detail: &str) -> Failure {
    tracing::warn!(target: "snapshot::macos", stage, detail);
    Failure::capture_error(detail)
}

fn fail_sc(stage: &str, err: &str) -> Failure {
    let (granted, ad_hoc) = (screen_recording_granted(), is_ad_hoc_signed());
    let (is_perm, detail) = diagnose_capture_error(stage, err, granted, ad_hoc);
    tracing::warn!(
        target: "snapshot::macos",
        stage,
        screen_recording = granted,
        ad_hoc_signed = ad_hoc,
        error = err,
        "{detail}"
    );
    if is_perm {
        Failure::permission(Some(detail))
    } else {
        Failure::capture_error(detail)
    }
}

fn cg_size(image: &CGImage) -> Result<(u32, u32), Failure> {
    let w = u32::try_from(image.width())
        .map_err(|_| warn_err("CGImage::width", "Captured image width overflow."))?;
    let h = u32::try_from(image.height())
        .map_err(|_| warn_err("CGImage::height", "Captured image height overflow."))?;
    Ok((w, h))
}

fn encode_cgimage_png(image: &CGImage) -> Result<(Vec<u8>, u32, u32), Failure> {
    let mut rgba = image
        .rgba_data()
        .map_err(|e| fail_sc("CGImage::rgba_data", &e.to_string()))?;
    let (width, height) = cg_size(image)?;
    Ok((encode_rgba_to_png(&mut rgba, width, height)?, width, height))
}

fn encode_rgba_to_png(rgba: &mut [u8], width_px: u32, height_px: u32) -> Result<Vec<u8>, Failure> {
    let width = isize::try_from(width_px)
        .map_err(|_| warn_err("encode_png", "PNG width exceeded platform limits."))?;
    let height = isize::try_from(height_px)
        .map_err(|_| warn_err("encode_png", "PNG height exceeded platform limits."))?;
    let bytes_per_row = width
        .checked_mul(4)
        .ok_or_else(|| warn_err("encode_png", "PNG row stride overflow."))?;
    let height_usize =
        usize::try_from(height).map_err(|_| warn_err("encode_png", "Invalid PNG height."))?;
    let expected = usize::try_from(bytes_per_row)
        .ok()
        .and_then(|row| row.checked_mul(height_usize))
        .ok_or_else(|| warn_err("encode_png", "PNG buffer size overflow."))?;
    if rgba.len() < expected {
        return Err(warn_err(
            "encode_png",
            "Captured RGBA pixel buffer was shorter than expected.",
        ));
    }
    let plane = rgba.as_mut_ptr();
    let mut planes = [plane];
    // SAFETY: `planes` points at `rgba`, which stays alive until the PNG is encoded; the
    // dimensions and row size match the buffer.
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
    .ok_or_else(|| warn_err("encode_png", "AppKit NSBitmapImageRep init failed."))?;
    let properties = NSDictionary::<NSBitmapImageRepPropertyKey, AnyObject>::new();
    // SAFETY: an empty properties dictionary is valid for every image file type.
    let data = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
    }
    .ok_or_else(|| warn_err("encode_png", "AppKit PNG encoding returned nil."))?;
    Ok(data.to_vec())
}
