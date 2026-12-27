//! Privacy-safe refcounted `1 fps` aspect-preserving JPEG thumbnail emitter for `Bot's computer`.

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

pub const EVENT_PREVIEW_THUMBNAIL: &str = "computer:preview_thumbnail";
pub const PREVIEW_WIDTH: u32 = 192;
pub const PREVIEW_HEIGHT: u32 = 120;
pub const PREVIEW_INTERVAL: Duration = Duration::from_secs(1);
pub const HELPER_SR_CACHE_TTL: Duration = Duration::from_secs(5);
pub const PREVIEW_MAIN_APP_SR_REASON: &str =
    "Grant Screen Recording to Orbyn Engineering to enable live preview.";
const MASKED_REASON: &str = "Protected app active — preview masked";

pub fn is_protected_preview_app(bundle_id: Option<&str>, app_name: Option<&str>) -> bool {
    orbyn_contracts::is_protected_app(bundle_id.unwrap_or(""), app_name.unwrap_or(""), &[])
}

/// Excludes own PID, protected apps, Orbyn bundles/app names, and exact overlay titles
/// without excluding unrelated third-party windows (e.g. VS Code / Terminal / Safari).
pub fn is_excluded_preview_window(
    title: Option<&str>,
    bundle_id: Option<&str>,
    app_name: Option<&str>,
    self_pid: Option<i32>,
    window_pid: Option<i32>,
) -> bool {
    self_pid
        .zip(window_pid)
        .is_some_and(|(a, b)| a > 0 && a == b)
        || is_protected_preview_app(bundle_id, app_name)
        || bundle_id.is_some_and(|b| {
            let l = b.trim().to_ascii_lowercase();
            l == "com.orbyn" || l.starts_with("com.orbyn.") || l.starts_with("com.kinqsradio.orbyn")
        })
        || app_name.is_some_and(|n| {
            let l = n.trim().to_ascii_lowercase();
            matches!(l.as_str(), "orbyn engineering" | "orbyn computer use")
                || l.starts_with("orbyn engineering ")
                || l.starts_with("orbyn computer use ")
        })
        || title.is_some_and(|t| {
            matches!(
                t.trim().to_ascii_lowercase().as_str(),
                "orbyn computer overlay"
                    | "orbyn live pill"
                    | "orbyn point & chat"
                    | "orbyn tcc companion"
            )
        })
}

pub fn fit_preview_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let (mw, mh) = (max_w.max(1), max_h.max(1));
    if src_w == 0 || src_h == 0 {
        return (mw, mh);
    }
    let s = (f64::from(mw) / f64::from(src_w)).min(f64::from(mh) / f64::from(src_h));
    (
        (f64::from(src_w) * s).round().clamp(1.0, f64::from(mw)) as u32,
        (f64::from(src_h) * s).round().clamp(1.0, f64::from(mh)) as u32,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewCaptureAccess {
    Ready,
    Unavailable(Option<String>),
}

/// Helper-authoritative Screen Recording gate (never prompts main-app TCC); returns an actionable
/// reason when only the helper holds Screen Recording instead of silently emitting zero frames.
pub fn resolve_preview_capture_access(helper_sr: bool, main_app_sr: bool) -> PreviewCaptureAccess {
    match (helper_sr, main_app_sr) {
        (true, true) => PreviewCaptureAccess::Ready,
        (true, false) => PreviewCaptureAccess::Unavailable(Some(PREVIEW_MAIN_APP_SR_REASON.into())),
        (false, _) => PreviewCaptureAccess::Unavailable(None),
    }
}

#[derive(Default)]
pub struct SrProbeCache(Mutex<Option<(Instant, bool)>>);
impl SrProbeCache {
    pub fn get_or_probe<F: FnOnce() -> bool>(&self, ttl: Duration, now: Instant, f: F) -> bool {
        if let Some((at, v)) = *lock_unpoison(&self.0)
            && now.saturating_duration_since(at) < ttl
        {
            return v;
        }
        let v = f();
        *lock_unpoison(&self.0) = Some((now, v));
        v
    }
    pub fn invalidate(&self) {
        *lock_unpoison(&self.0) = None;
    }
}

static HELPER_SR_CACHE: OnceLock<SrProbeCache> = OnceLock::new();
pub(crate) fn helper_sr_cache() -> &'static SrProbeCache {
    HELPER_SR_CACHE.get_or_init(SrProbeCache::default)
}
pub fn invalidate_permission_cache() {
    helper_sr_cache().invalidate();
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontmostApp {
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrontmostAppState {
    #[cfg(any(test, not(target_os = "macos")))]
    Unsupported,
    Unknown,
    Identified(FrontmostApp),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedPreviewFrame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewThumbnailPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_url: Option<String>,
    pub width: u32,
    pub height: u32,
    pub awake: bool,
    pub masked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masked_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    pub captured_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewEmitterStatus {
    pub awake: bool,
    pub ref_count: usize,
    pub fps: u8,
    pub width: u32,
    pub height: u32,
}

pub trait PreviewFrameCapturer: Send + Sync {
    fn capture_access(&self) -> PreviewCaptureAccess;
    fn frontmost_app(&self) -> FrontmostAppState;
    fn capture_jpeg_frame(&self) -> Result<Option<CapturedPreviewFrame>, String>;
}

pub struct PlatformPreviewCapturer(AppHandle);
impl PlatformPreviewCapturer {
    pub fn new(app: AppHandle) -> Self {
        Self(app)
    }
}
impl PreviewFrameCapturer for PlatformPreviewCapturer {
    fn capture_access(&self) -> PreviewCaptureAccess {
        platform::capture_access(&self.0)
    }
    fn frontmost_app(&self) -> FrontmostAppState {
        platform::frontmost_app()
    }
    fn capture_jpeg_frame(&self) -> Result<Option<CapturedPreviewFrame>, String> {
        platform::capture_jpeg_frame()
    }
}

fn payload(
    awake: bool,
    masked: bool,
    data_url: Option<String>,
    reason: Option<&str>,
    app: Option<&str>,
) -> PreviewThumbnailPayload {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    PreviewThumbnailPayload {
        data_url,
        width: PREVIEW_WIDTH,
        height: PREVIEW_HEIGHT,
        awake,
        masked,
        masked_reason: reason.map(str::to_owned),
        unavailable_reason: None,
        app_name: app.map(str::to_owned),
        captured_at_ms: ts,
    }
}

/// Captures one Awake preview frame: probes capture access ONCE per tick, fails closed BEFORE
/// pixel capture when protected or unknown, emits `unavailable_reason` when only the helper holds
/// Screen Recording, and returns `None` (no false masking) on unsupported platforms.
pub fn capture_single_preview_frame(
    capturer: &dyn PreviewFrameCapturer,
) -> Option<PreviewThumbnailPayload> {
    match capturer.capture_access() {
        PreviewCaptureAccess::Ready => {}
        PreviewCaptureAccess::Unavailable(Some(reason)) => {
            let mut out = payload(true, false, None, None, None);
            out.unavailable_reason = Some(reason);
            return Some(out);
        }
        PreviewCaptureAccess::Unavailable(None) => return None,
    }
    let front = match capturer.frontmost_app() {
        #[cfg(any(test, not(target_os = "macos")))]
        FrontmostAppState::Unsupported => return None,
        FrontmostAppState::Unknown => {
            return Some(payload(true, true, None, Some(MASKED_REASON), None));
        }
        FrontmostAppState::Identified(app) => app,
    };
    fn non_empty(o: Option<&String>) -> Option<&str> {
        o.map(String::as_str).filter(|s| !s.trim().is_empty())
    }
    let (bundle, name) = (
        non_empty(front.bundle_id.as_ref()),
        non_empty(front.app_name.as_ref()),
    );
    if (bundle.is_none() && name.is_none()) || is_protected_preview_app(bundle, name) {
        return Some(payload(true, true, None, Some(MASKED_REASON), None));
    }
    let frame = match capturer.capture_jpeg_frame() {
        Ok(Some(frame)) if !frame.jpeg.is_empty() => frame,
        Ok(_) => return None,
        Err(err) => {
            tracing::warn!(
                target: "computer_safety::preview",
                %err,
                "Failed to capture computer preview frame"
            );
            return None;
        }
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(&frame.jpeg);
    let mut out = payload(
        true,
        false,
        Some(format!("data:image/jpeg;base64,{b64}")),
        None,
        name,
    );
    out.width = frame.width.max(1);
    out.height = frame.height.max(1);
    Some(out)
}

fn status_for(ref_count: usize) -> PreviewEmitterStatus {
    PreviewEmitterStatus {
        awake: ref_count > 0,
        ref_count,
        fps: 1,
        width: PREVIEW_WIDTH,
        height: PREVIEW_HEIGHT,
    }
}

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

type Signal = Arc<(Mutex<bool>, Condvar)>;

#[derive(Default)]
pub struct PreviewEmitter {
    inner: Mutex<(usize, Option<Signal>)>,
}

impl Drop for PreviewEmitter {
    fn drop(&mut self) {
        let _ = self.set_count(None, |_| 0);
    }
}

impl PreviewEmitter {
    pub fn status(&self) -> PreviewEmitterStatus {
        status_for(self.inner.lock().map(|g| g.0).unwrap_or(0))
    }

    pub fn acquire(&self, app: AppHandle) -> PreviewEmitterStatus {
        invalidate_permission_cache();
        let capturer = Arc::new(PlatformPreviewCapturer::new(app.clone()));
        self.acquire_with(PREVIEW_INTERVAL, capturer, move |p| {
            let _ = app.emit_to("main", EVENT_PREVIEW_THUMBNAIL, &p);
        })
    }

    pub fn acquire_with<F>(
        &self,
        interval: Duration,
        capturer: Arc<dyn PreviewFrameCapturer>,
        on_frame: F,
    ) -> PreviewEmitterStatus
    where
        F: Fn(PreviewThumbnailPayload) + Send + 'static,
    {
        let mut g = lock_unpoison(&self.inner);
        g.0 = g.0.saturating_add(1);
        let n = g.0;
        if n == 1 && g.1.is_none() {
            let sig = Arc::new((Mutex::new(false), Condvar::new()));
            g.1 = Some(sig.clone());
            drop(g);
            std::thread::spawn(move || {
                while !*lock_unpoison(&sig.0) {
                    let frame = capture_single_preview_frame(capturer.as_ref());
                    let stop = lock_unpoison(&sig.0);
                    if *stop {
                        break;
                    }
                    if let Some(frame) = frame {
                        on_frame(frame);
                    }
                    let (stop, _) = sig
                        .1
                        .wait_timeout_while(stop, interval, |c| !*c)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if *stop {
                        break;
                    }
                }
            });
        }
        status_for(n)
    }

    pub fn release(&self, app: Option<&AppHandle>) -> PreviewEmitterStatus {
        self.set_count(app, |n| n.saturating_sub(1))
    }
    pub fn force_sleep(&self, app: Option<&AppHandle>) -> PreviewEmitterStatus {
        self.set_count(app, |_| 0)
    }

    fn set_count(&self, app: Option<&AppHandle>, next: fn(usize) -> usize) -> PreviewEmitterStatus {
        invalidate_permission_cache();
        let (n, sig) = {
            let mut g = lock_unpoison(&self.inner);
            g.0 = next(g.0);
            (g.0, (g.0 == 0).then(|| g.1.take()).flatten())
        };
        if let Some(s) = sig {
            let mut stop = lock_unpoison(&s.0);
            *stop = true;
            s.1.notify_all();
            if let Some(a) = app {
                let p = payload(false, false, None, None, None);
                let _ = a.emit_to("main", EVENT_PREVIEW_THUMBNAIL, &p);
            }
        }
        status_for(n)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use crate::computer_safety::ComputerSafety;
    use crate::computer_safety::commands::probe_daemon_helper_permissions;
    use crate::computer_safety::drag_companion::{
        is_helper_bundle_str, resolve_helper_bundle_path,
    };
    use objc2::{AnyThread, rc::autoreleasepool, runtime::AnyObject};
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSBitmapImageRepPropertyKey,
        NSDeviceRGBColorSpace, NSImageCompressionFactor, NSWorkspace,
    };
    use objc2_foundation::{NSDictionary, NSNumber};
    use screencapturekit::prelude::*;
    use screencapturekit::screenshot_manager::{CGImageExt, SCScreenshotManager};
    use tauri::{AppHandle, Manager};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGPreflightScreenCaptureAccess() -> u8;
    }

    fn main_app_sr() -> bool {
        // SAFETY: Pure preflight query; never prompts when ungranted.
        unsafe { CGPreflightScreenCaptureAccess() != 0 }
    }

    pub fn capture_access(app: &AppHandle) -> PreviewCaptureAccess {
        let main_sr = main_app_sr();
        let auth = helper_sr_cache().get_or_probe(HELPER_SR_CACHE_TTL, Instant::now(), || {
            if let Some(s) = app.try_state::<ComputerSafety>() {
                return s.drag_companion().status_for_app(app).screen_recording;
            }
            let has_helper = resolve_helper_bundle_path(None)
                .as_deref()
                .is_some_and(is_helper_bundle_str);
            if has_helper {
                probe_daemon_helper_permissions(app).is_some_and(|(_, sr)| sr)
            } else {
                main_sr
            }
        });
        resolve_preview_capture_access(auth, main_sr)
    }

    pub fn frontmost_app() -> FrontmostAppState {
        autoreleasepool(|_| {
            let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
                return FrontmostAppState::Unknown;
            };
            FrontmostAppState::Identified(FrontmostApp {
                bundle_id: app.bundleIdentifier().map(|s| s.to_string()),
                app_name: app.localizedName().map(|s| s.to_string()),
            })
        })
    }

    pub fn capture_jpeg_frame() -> Result<Option<CapturedPreviewFrame>, String> {
        autoreleasepool(|_| capture_jpeg_inner())
    }

    fn should_exclude(w: &SCWindow, self_pid: Option<i32>) -> bool {
        let (title, owner) = (w.title(), w.owning_application());
        let b = owner
            .as_ref()
            .map(|a| a.bundle_identifier())
            .filter(|s| !s.trim().is_empty());
        let n = owner
            .as_ref()
            .map(|a| a.application_name())
            .filter(|s| !s.trim().is_empty());
        let pid = owner.as_ref().map(|a| a.process_id());
        is_excluded_preview_window(title.as_deref(), b.as_deref(), n.as_deref(), self_pid, pid)
    }

    fn capture_jpeg_inner() -> Result<Option<CapturedPreviewFrame>, String> {
        let e = |v: &dyn std::fmt::Debug| format!("{v:?}");
        if !main_app_sr() {
            return Ok(None);
        }
        let content = SCShareableContent::get().map_err(|v| e(&v))?;
        // SAFETY: `CGMainDisplayID` returns the active main display ID.
        let main_id = unsafe { CGMainDisplayID() };
        let displays = content.displays();
        let Some(display) = displays
            .iter()
            .find(|d| d.display_id() == main_id)
            .cloned()
            .or_else(|| displays.into_iter().next())
        else {
            return Ok(None);
        };
        let self_pid = i32::try_from(std::process::id()).ok();
        let wins = content.windows();
        let excluded: Vec<&SCWindow> = wins
            .iter()
            .filter(|w| should_exclude(w, self_pid))
            .collect();
        let filter = SCContentFilter::create()
            .with_display(&display)
            .with_excluding_windows(&excluded)
            .build()
            .map_err(|v| e(&v))?;
        let sz = display.frame().size;
        let (sw, sh) = if display.width() > 0 && display.height() > 0 {
            (display.width(), display.height())
        } else {
            (sz.width.max(1.0) as u32, sz.height.max(1.0) as u32)
        };
        let (cw, ch) = fit_preview_dimensions(sw, sh, PREVIEW_WIDTH, PREVIEW_HEIGHT);
        let img = SCScreenshotManager::capture_image(
            &filter,
            &SCStreamConfiguration::new().with_width(cw).with_height(ch),
        )
        .map_err(|v| e(&v))?;
        let mut rgba = img.rgba_data().map_err(|v| e(&v))?;
        let (w, h) = isize::try_from(img.width())
            .ok()
            .zip(isize::try_from(img.height()).ok())
            .ok_or("dims")?;
        let row = w.checked_mul(4).ok_or("stride")?;
        let need = usize::try_from(row)
            .ok()
            .zip(usize::try_from(h).ok())
            .map(|(r, h)| r.saturating_mul(h));
        if need.is_none_or(|n| rgba.len() < n) {
            return Err("short rgba".into());
        }
        let mut planes = [rgba.as_mut_ptr()];
        // SAFETY: `planes` points into `rgba` which outlives JPEG encoding.
        let bmp = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(), planes.as_mut_ptr(), w, h, 8, 4, true, false, NSDeviceRGBColorSpace, row, 32,
            )
        }.ok_or("bitmap")?;
        let q = NSNumber::new_f64(0.72);
        // SAFETY: `NSImageCompressionFactor` expects an `NSNumber` in `[0.0, 1.0]`.
        let data = unsafe {
            let p = NSDictionary::<NSBitmapImageRepPropertyKey, AnyObject>::from_slices(
                &[NSImageCompressionFactor],
                &[&*q],
            );
            bmp.representationUsingType_properties(NSBitmapImageFileType::JPEG, &p)
        }
        .ok_or("jpeg")?;
        Ok(Some(CapturedPreviewFrame {
            jpeg: data.to_vec(),
            width: u32::try_from(img.width()).unwrap_or(cw),
            height: u32::try_from(img.height()).unwrap_or(ch),
        }))
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::{CapturedPreviewFrame, FrontmostAppState, PreviewCaptureAccess};
    use tauri::AppHandle;
    pub fn capture_access(_app: &AppHandle) -> PreviewCaptureAccess {
        PreviewCaptureAccess::Unavailable(None)
    }
    pub fn frontmost_app() -> FrontmostAppState {
        FrontmostAppState::Unsupported
    }
    pub fn capture_jpeg_frame() -> Result<Option<CapturedPreviewFrame>, String> {
        Ok(None)
    }
}

#[cfg(test)]
#[path = "preview_emitter_tests.rs"]
mod tests;
