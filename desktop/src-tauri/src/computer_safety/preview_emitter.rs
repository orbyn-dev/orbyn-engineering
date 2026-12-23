//! Privacy-safe refcounted `1 fps` `192×120` JPEG thumbnail emitter for `Bot's computer`.

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

pub const EVENT_PREVIEW_THUMBNAIL: &str = "computer:preview_thumbnail";
pub const PREVIEW_WIDTH: u32 = 192;
pub const PREVIEW_HEIGHT: u32 = 120;
pub const PREVIEW_INTERVAL: Duration = Duration::from_secs(1);
const MASKED_REASON: &str = "Protected app active — preview masked";
const PROTECTED_MARKERS: &str = "com.apple.keychainaccess|keychainaccess|keychain access|com.apple.passwords|com.apple.securityagent|securityagent|com.apple.localauthentication|localauthentication|com.apple.coreservicesuiagent|coreservicesuiagent|consent.exe|credentialuibroker.exe|com.agilebits.onepassword|com.1password|1password|com.bitwarden|bitwarden|org.keepassxc.keepassxc|keepassxc|keepass|com.dashlane|dashlane|com.lastpass|lastpass|in.sinew.enpass|enpass|com.keepersecurity|keeper|ch.protonmail.pass|proton pass|roboform|com.chase|jpmorgan|wellsfargo|bankofamerica|citibank|capitalone|americanexpress|com.paypal|revolut|schwab|fidelity|vanguard|robinhood|coinbase";

pub fn is_protected_preview_app(bundle_id: Option<&str>, app_name: Option<&str>) -> bool {
    let check = |raw: &str| {
        let lower = raw.trim().to_ascii_lowercase();
        let leaf = lower.rsplit(['.', '/', '\\']).next().unwrap_or("");
        !lower.is_empty()
            && (leaf == "keychain"
                || leaf == "passwords"
                || lower.contains("bank")
                || PROTECTED_MARKERS.split('|').any(|m| lower.contains(m)))
    };
    bundle_id.is_some_and(check) || app_name.is_some_and(check)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontmostApp {
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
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
    fn frontmost_app(&self) -> Option<FrontmostApp>;
    fn capture_jpeg_192x120(&self) -> Result<Option<Vec<u8>>, String>;
}

pub struct PlatformPreviewCapturer;
impl PreviewFrameCapturer for PlatformPreviewCapturer {
    fn frontmost_app(&self) -> Option<FrontmostApp> {
        platform::frontmost_app()
    }
    fn capture_jpeg_192x120(&self) -> Result<Option<Vec<u8>>, String> {
        platform::capture_jpeg_192x120()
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
        app_name: app.map(str::to_owned),
        captured_at_ms: ts,
    }
}

/// Captures one Awake preview frame, failing closed BEFORE pixel capture when protected or unknown.
pub fn capture_single_preview_frame(
    capturer: &dyn PreviewFrameCapturer,
) -> Option<PreviewThumbnailPayload> {
    let front = capturer.frontmost_app();
    fn non_empty(o: Option<&String>) -> Option<&str> {
        o.map(String::as_str).filter(|s| !s.trim().is_empty())
    }
    let (bundle, name) = (
        non_empty(front.as_ref().and_then(|f| f.bundle_id.as_ref())),
        non_empty(front.as_ref().and_then(|f| f.app_name.as_ref())),
    );
    if (bundle.is_none() && name.is_none()) || is_protected_preview_app(bundle, name) {
        return Some(payload(true, true, None, Some(MASKED_REASON), None));
    }
    let jpeg = capturer
        .capture_jpeg_192x120()
        .ok()
        .flatten()
        .filter(|b| !b.is_empty())?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(jpeg);
    Some(payload(
        true,
        false,
        Some(format!("data:image/jpeg;base64,{b64}")),
        None,
        name,
    ))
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
        self.acquire_with(
            PREVIEW_INTERVAL,
            Arc::new(PlatformPreviewCapturer),
            move |p| {
                let _ = app.emit_to("main", EVENT_PREVIEW_THUMBNAIL, &p);
            },
        )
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
    use super::{FrontmostApp, PREVIEW_HEIGHT, PREVIEW_WIDTH, is_protected_preview_app};
    use objc2::AnyThread;
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSBitmapImageRepPropertyKey,
        NSDeviceRGBColorSpace, NSImageCompressionFactor, NSWorkspace,
    };
    use objc2_foundation::{NSDictionary, NSNumber};
    use screencapturekit::prelude::*;
    use screencapturekit::screenshot_manager::{CGImageExt, SCScreenshotManager};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGPreflightScreenCaptureAccess() -> u8;
    }

    pub fn frontmost_app() -> Option<FrontmostApp> {
        autoreleasepool(|_| {
            let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
            Some(FrontmostApp {
                bundle_id: app.bundleIdentifier().map(|s| s.to_string()),
                app_name: app.localizedName().map(|s| s.to_string()),
            })
        })
    }

    pub fn capture_jpeg_192x120() -> Result<Option<Vec<u8>>, String> {
        autoreleasepool(|_| capture_jpeg_inner())
    }

    fn is_protected_window(w: &SCWindow) -> bool {
        w.owning_application().is_some_and(|a| {
            let (b, n) = (a.bundle_identifier(), a.application_name());
            is_protected_preview_app(
                (!b.trim().is_empty()).then_some(b.as_str()),
                (!n.trim().is_empty()).then_some(n.as_str()),
            )
        })
    }

    fn capture_jpeg_inner() -> Result<Option<Vec<u8>>, String> {
        let e = |v: &dyn std::fmt::Debug| format!("{v:?}");
        // SAFETY: Pure preflight query; never prompts when ungranted.
        if unsafe { CGPreflightScreenCaptureAccess() == 0 } {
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
        let wins = content.windows();
        let excluded: Vec<&SCWindow> = wins.iter().filter(|w| is_protected_window(w)).collect();
        let filter = SCContentFilter::create()
            .with_display(&display)
            .with_excluding_windows(&excluded)
            .build()
            .map_err(|v| e(&v))?;
        let cfg = SCStreamConfiguration::new()
            .with_width(PREVIEW_WIDTH)
            .with_height(PREVIEW_HEIGHT);
        let img = SCScreenshotManager::capture_image(&filter, &cfg).map_err(|v| e(&v))?;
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
        Ok(Some(data.to_vec()))
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::FrontmostApp;
    pub fn frontmost_app() -> Option<FrontmostApp> {
        None
    }
    pub fn capture_jpeg_192x120() -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;

    struct MockCap(Option<&'static str>, Option<&'static str>, AtomicUsize);
    impl PreviewFrameCapturer for MockCap {
        fn frontmost_app(&self) -> Option<FrontmostApp> {
            Some(FrontmostApp {
                bundle_id: self.0.map(str::to_owned),
                app_name: self.1.map(str::to_owned),
            })
        }
        fn capture_jpeg_192x120(&self) -> Result<Option<Vec<u8>>, String> {
            self.2.fetch_add(1, Ordering::SeqCst);
            Ok(Some(vec![0xFF, 0xD8, 0xFF, 0xD9]))
        }
    }

    #[test]
    fn protected_app_blocklist_and_masking_gate_short_circuit_before_capture() {
        for (b, n) in [
            (Some("com.1password.1password"), Some("1Password")),
            (Some("com.apple.keychainaccess"), Some("Keychain Access")),
            (Some("com.bitwarden.desktop"), Some("Bitwarden")),
            (Some("com.chase.banking"), Some("Chase Banking")),
            (None, Some("Passwords")),
        ] {
            assert!(is_protected_preview_app(b, n));
        }
        assert!(!is_protected_preview_app(
            Some("com.apple.Safari"),
            Some("Safari")
        ));
        let prot = MockCap(
            Some("com.1password.1password"),
            Some("1Password"),
            AtomicUsize::new(0),
        );
        let masked = capture_single_preview_frame(&prot).unwrap();
        assert!(masked.awake && masked.masked && masked.data_url.is_none());
        assert_eq!(prot.2.load(Ordering::SeqCst), 0);
        let unknown = MockCap(None, None, AtomicUsize::new(0));
        let fail_closed = capture_single_preview_frame(&unknown).unwrap();
        assert!(fail_closed.awake && fail_closed.masked && fail_closed.data_url.is_none());
        assert_eq!(unknown.2.load(Ordering::SeqCst), 0);
        let safe = MockCap(
            Some("com.apple.Safari"),
            Some("Safari"),
            AtomicUsize::new(0),
        );
        let live = capture_single_preview_frame(&safe).unwrap();
        assert!(live.awake && !live.masked && (live.width, live.height) == (192, 120));
        assert_eq!(safe.2.load(Ordering::SeqCst), 1);
        assert!(
            live.data_url
                .as_deref()
                .unwrap()
                .starts_with("data:image/jpeg;base64,")
        );
    }

    #[test]
    fn refcounted_awake_asleep_lifecycle_and_force_sleep() {
        let emitter = PreviewEmitter::default();
        let cap = Arc::new(MockCap(
            Some("com.apple.Safari"),
            Some("Safari"),
            AtomicUsize::new(0),
        ));
        let (tx, rx) = channel();
        let d = Duration::from_millis(15);
        let s1 = emitter.acquire_with(d, cap.clone(), move |f| {
            let _ = tx.send(f);
        });
        let s2 = emitter.acquire_with(d, cap.clone(), |_| {});
        assert_eq!((s1.awake, s1.ref_count, s2.ref_count), (true, 1, 2));
        assert!(rx.recv_timeout(Duration::from_secs(1)).unwrap().awake);
        assert_eq!(emitter.release(None).ref_count, 1);
        assert!(!emitter.release(None).awake);
        let _ = emitter.acquire_with(d, cap.clone(), |_| {});
        let _ = emitter.acquire_with(d, cap, |_| {});
        assert!(!emitter.force_sleep(None).awake);
    }
}
