//! macOS window and region capture through ScreenCaptureKit with interactive Point & Chat selection.

#![cfg(target_os = "macos")]

mod region;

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

use super::flow::{Captured, Capturer, Failure, RegionFailure};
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
        let selection = super::selection::Selection::from_outcome(&outcome);
        let mut capture = match outcome {
            SelectionOutcome::Excluded { app_name } => Err(Failure::Excluded { app_name }),
            SelectionOutcome::UnverifiedRegion => Err(Failure::Region(RegionFailure::Unverified)),
            SelectionOutcome::Cancelled => Err(Failure::Cancelled),
            SelectionOutcome::Window(window, _) => {
                self.capture_selected_window(window, None, own_pid, is_excluded)
            }
            SelectionOutcome::Element {
                window,
                point,
                rect,
                ..
            } => self.capture_selected_window(window, Some((point, rect)), own_pid, is_excluded),
            SelectionOutcome::Region {
                pinned,
                display_x,
                display_y,
                width,
                height,
                monitor_scale,
            } => self.capture_selected_region(
                Rect::new(display_x, display_y, width, height),
                monitor_scale,
                &pinned,
                own_pid,
                is_excluded,
            ),
        }?;
        capture.selection = selection;
        Ok(capture)
    }

    fn capture_selected_window(
        &self,
        selected: overlay::WindowCandidate,
        element: Option<(overlay::Point, Rect)>,
        own_pid: i32,
        is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure> {
        let window_id = selected.window_id;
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

        let application = live.owning_application().ok_or(Failure::NoWindow)?;
        let app_id = application.bundle_identifier();
        let frame = live.frame();
        let bounds = Rect::new(
            frame.origin.x,
            frame.origin.y,
            frame.size.width,
            frame.size.height,
        );
        if !live.is_on_screen()
            || live.window_layer() != selected.layer
            || !selected.matches_live(window_id, application.process_id(), &app_id, bounds)
        {
            return Err(Failure::NoWindow);
        }
        if let Some((point, rect)) = element
            && super::ax::geometry::hit_test(point, &selected) != Some(rect)
        {
            return Err(Failure::NoWindow);
        }
        let mut app_name = application.application_name();
        if app_name.is_empty() {
            app_name = selected.app_name.clone();
        }

        if application.process_id() == own_pid || is_excluded(&app_id, &app_name) {
            return Err(Failure::Excluded { app_name });
        }

        let filter = SCContentFilter::create()
            .with_window(&live)
            .build()
            .map_err(|e| fail_sc("SCContentFilter::with_window", &e.to_string()))?;
        let (width, height) = resolve_filter_backing_size(&filter, bounds.width, bounds.height, 1.0).ok_or_else(|| {
            tracing::warn!(target: "snapshot::macos", window_id, "Selected window has empty bounds");
            Failure::NoWindow
        })?;

        let config = SCStreamConfiguration::new()
            .with_width(width)
            .with_height(height)
            .with_shows_cursor(false);
        let config = if element.is_some() {
            config
                .with_ignores_shadows_single_window(true)
                .map_err(|_| Failure::NoWindow)?
        } else {
            config
        };
        let image = SCScreenshotManager::capture_image(&filter, &config)
            .map_err(|e| fail_sc("SCScreenshotManager::capture_image", &e.to_string()))?;
        if let Some((point, rect)) = element {
            // Crop the isolated window, never the desktop behind the highlighted control.
            if super::ax::geometry::hit_test(point, &selected) != Some(rect) {
                return Err(Failure::NoWindow);
            }
            let (w, h) = cg_size(&image)?;
            let crop = region_to_backing_pixel_rect(rect, bounds, w, h).ok_or(Failure::NoWindow)?;
            let rgba = image.rgba_data().map_err(|_| Failure::NoWindow)?;
            let mut pixels = crop_rgba(&rgba, w, h, crop).ok_or(Failure::NoWindow)?;
            return Ok(Captured {
                selection: None,
                png: encode_rgba_to_png(&mut pixels, crop.width, crop.height)?,
                app_name,
                app_id,
                window_title: format!("{} × {}", crop.width, crop.height),
                width: Some(crop.width),
                height: Some(crop.height),
                accessible_text: None,
            });
        }
        let window_title = live.title().unwrap_or(selected.title);
        let (png, actual_w, actual_h) = encode_cgimage_png(&image)?;

        let accessible_text = if self.include_accessibility && !self.stop.load(Ordering::SeqCst) {
            let id = super::accessible::WindowIdentity {
                number: Some(i64::from(window_id)),
                title: window_title.clone(),
            };
            super::ax::read_window_text(application.process_id(), &id, &self.stop)
        } else {
            None
        };

        Ok(Captured {
            selection: None,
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
        pinned: &[overlay::WindowCandidate],
        own_pid: i32,
        is_excluded: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Captured, Failure> {
        // Match the picker's on-screen, non-desktop Quartz inventory. An unowned
        // wallpaper layer must not veto a crop of a known application window.
        let content = SCShareableContent::create()
            .with_exclude_desktop_windows(true)
            .with_on_screen_windows_only(true)
            .get()
            .map_err(|_| region::capture_failure())?;
        let displays = content.displays();
        let frames: Vec<Rect> = displays
            .iter()
            .map(|d| {
                let f = d.frame();
                Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height)
            })
            .collect();
        let idx = select_display_for_region(region_cg, &frames)
            .ok_or(Failure::Region(RegionFailure::Display))?;
        let (target_display, display_cg) = (&displays[idx], frames[idx]);

        let all_windows = content.windows();
        let excluded = |id: &str, name: &str| {
            id.eq_ignore_ascii_case(&self.own_bundle_id) || is_excluded(id, name)
        };
        let allowed = region::allowed_windows(&all_windows, pinned, &excluded)?;
        let isolated = pinned.len() == 1 && overlay::region::covers(&pinned[0], region_cg);
        let (filter, source) = if isolated {
            (
                SCContentFilter::create().with_window(allowed[0]).build(),
                pinned[0].bounds,
            )
        } else {
            (
                SCContentFilter::create()
                    .with_display(target_display)
                    .with_including_windows(&allowed)
                    .build(),
                display_cg,
            )
        };
        let filter = filter.map_err(|_| Failure::Region(RegionFailure::Display))?;
        let (cap_w, cap_h) = backing_pixel_dimensions(
            source.width,
            source.height,
            f64::from(filter.point_pixel_scale()),
            monitor_scale,
        )
        .ok_or(Failure::Region(RegionFailure::Display))?;

        let config = SCStreamConfiguration::new()
            .with_width(cap_w)
            .with_height(cap_h)
            .with_shows_cursor(false);
        let config = if isolated {
            config
                .with_ignores_shadows_single_window(true)
                .map_err(|_| region::capture_failure())?
        } else {
            config
        };
        region::verify(pinned, region_cg, own_pid, &excluded)?;
        let image = SCScreenshotManager::capture_image(&filter, &config)
            .map_err(|_| region::capture_failure())?;
        region::verify(pinned, region_cg, own_pid, &excluded)?;
        let (img_w, img_h) = cg_size(&image).map_err(|_| Failure::Region(RegionFailure::Crop))?;
        let rgba = image
            .rgba_data()
            .map_err(|_| Failure::Region(RegionFailure::Crop))?;
        let crop = region_to_backing_pixel_rect(region_cg, source, img_w, img_h)
            .ok_or(Failure::Region(RegionFailure::Crop))?;
        let mut cropped =
            crop_rgba(&rgba, img_w, img_h, crop).ok_or(Failure::Region(RegionFailure::Crop))?;
        let png = encode_rgba_to_png(&mut cropped, crop.width, crop.height)
            .map_err(|_| Failure::Region(RegionFailure::Crop))?;

        Ok(Captured {
            selection: None,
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
