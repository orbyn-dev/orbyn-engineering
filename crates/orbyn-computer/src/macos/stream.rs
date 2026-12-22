//! Continuous change-gated macOS display capture via ScreenCaptureKit (`SCStream`).
//!
//! Excludes Orbyn's own overlay windows and all protected password/keychain/auth applications
//! at the `SCContentFilter` level, drops frames fail-closed whenever a protected app is
//! frontmost, dynamically refreshes the `SCContentFilter` every ~2 seconds or whenever the
//! frontmost application changes, caps frame delivery at `config.max_fps`, suppresses static
//! frames via [`FrameGate`] before JPEG encoding, and stops capture immediately on `stop()` or
//! `Drop`.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use objc2::msg_send;
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use screencapturekit::cm::{CMSampleBuffer, CMSampleBufferExt, CMSampleBufferSCExt, CMTime};
use screencapturekit::prelude::*;
use screencapturekit::shareable_content::SCShareableContentInfo;
use screencapturekit::stream::configuration::PixelFormat;
use screencapturekit::stream::output_type::SCStreamOutputType;

use super::cf::screen_recording_granted;
use crate::screenshot::{downscale_dimensions, encode_bgra_jpeg};
use crate::stream::{
    CapturedFrame, FrameRing, StreamConfig, StreamStats, compute_luma_thumb_bgra,
    is_excluded_overlay_window, is_excluded_stream_app, is_protected_stream_app,
};
use crate::types::ComputerError;

const FILTER_REFRESH_INTERVAL: Duration = Duration::from_secs(2);

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn should_exclude_window(window: &SCWindow) -> bool {
    if is_excluded_overlay_window(window.title().as_deref()) {
        return true;
    }
    if let Some(app) = window.owning_application() {
        let bundle = app.bundle_identifier();
        let name = app.application_name();
        let bundle_opt = (!bundle.trim().is_empty()).then_some(bundle.as_str());
        let name_opt = (!name.trim().is_empty()).then_some(name.as_str());
        if is_excluded_stream_app(bundle_opt, name_opt) {
            return true;
        }
    }
    false
}

/// Queries the currently frontmost macOS app's `(pid, is_protected)` without blocking.
fn frontmost_app_status() -> Option<(i32, bool)> {
    autoreleasepool(|_| {
        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        // SAFETY: `NSRunningApplication` responds to `-processIdentifier` returning `pid_t` (`i32`).
        let pid: i32 = unsafe { msg_send![&*app, processIdentifier] };
        let bundle = app.bundleIdentifier().map(|s| s.to_string());
        let name = app.localizedName().map(|s| s.to_string());
        let protected = is_protected_stream_app(bundle.as_deref(), name.as_deref());
        Some((pid, protected))
    })
}

fn build_display_filter(
    display_id: Option<u32>,
) -> Result<(SCDisplay, SCContentFilter), ComputerError> {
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
        // SAFETY: `CGMainDisplayID` takes no arguments and returns the active main display ID.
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

    let all_windows = content.windows();
    let excluded_windows: Vec<&SCWindow> = all_windows
        .iter()
        .filter(|w| should_exclude_window(w))
        .collect();

    let filter = SCContentFilter::create()
        .with_display(&target)
        .with_excluding_windows(&excluded_windows)
        .build()
        .map_err(|err| {
            ComputerError::PlatformError(format!("SCContentFilter::with_display: {err:?}"))
        })?;
    Ok((target, filter))
}

struct RefreshWake {
    mutex: Mutex<u64>,
    condvar: Condvar,
}

impl RefreshWake {
    fn new() -> Self {
        Self {
            mutex: Mutex::new(0),
            condvar: Condvar::new(),
        }
    }

    fn signal(&self) {
        let mut guard = self
            .mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = guard.wrapping_add(1);
        self.condvar.notify_all();
    }
}

/// Active ScreenCaptureKit continuous change-gated display capture session.
///
/// Stopping the stream or dropping this handle immediately halts `SCStream` capture.
pub struct MacOsFrameStream {
    stream: Arc<Mutex<Option<Arc<SCStream>>>>,
    ring: FrameRing,
    active: Arc<AtomicBool>,
    refresh_wake: Arc<RefreshWake>,
    display_id: u32,
    config: StreamConfig,
}

impl std::fmt::Debug for MacOsFrameStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MacOsFrameStream")
            .field("active", &self.is_active())
            .field("display_id", &self.display_id)
            .field("config", &self.config)
            .field("stats", &self.ring.stats())
            .finish()
    }
}

impl MacOsFrameStream {
    /// Starts a bounded, change-gated `SCStream` on `display_id` (or the main display when `None`).
    pub fn start(display_id: Option<u32>, config: StreamConfig) -> Result<Self, ComputerError> {
        if !screen_recording_granted() {
            return Err(ComputerError::PermissionDenied {
                permission: "screen_recording".to_string(),
                detail: "Screen Recording permission is not granted".to_string(),
            });
        }

        let config = config.sanitized();
        let (target, filter) = build_display_filter(display_id)?;
        let resolved_display_id = target.display_id();
        let frame = target.frame();

        let (pixel_w, pixel_h) = SCShareableContentInfo::for_filter(&filter)
            .map(|info| info.pixel_size())
            .unwrap_or((0, 0));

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
        let (cap_w, cap_h) = downscale_dimensions(raw_w, raw_h, config.max_width);
        let logical_width = frame.size.width;

        let fps_milli = ((f64::from(config.max_fps) * 1000.0).round() as i32).max(1);
        let min_interval = CMTime::new(1000, fps_milli);

        let sc_config = SCStreamConfiguration::new()
            .with_width(cap_w)
            .with_height(cap_h)
            .with_pixel_format(PixelFormat::BGRA)
            .with_shows_cursor(true)
            .with_queue_depth(2)
            .with_minimum_frame_interval(&min_interval);

        let mut stream = SCStream::new(&filter, &sc_config)
            .map_err(|err| ComputerError::PlatformError(format!("SCStream::new: {err:?}")))?;

        let ring = FrameRing::new(config.ring_capacity, config.change_threshold);
        let active = Arc::new(AtomicBool::new(true));
        let last_accepted_ms = Arc::new(AtomicU64::new(0));
        let last_frontmost_pid = Arc::new(AtomicI32::new(
            frontmost_app_status().map(|(pid, _)| pid).unwrap_or(-1),
        ));
        let refresh_wake = Arc::new(RefreshWake::new());
        let min_interval_ms = config.min_interval_ms();
        let jpeg_quality = config.jpeg_quality;

        let cb_ring = ring.clone();
        let cb_active = Arc::clone(&active);
        let cb_last_ms = Arc::clone(&last_accepted_ms);
        let cb_last_pid = Arc::clone(&last_frontmost_pid);
        let cb_wake = Arc::clone(&refresh_wake);

        stream
            .add_output_handler(
                move |sample: CMSampleBuffer, of_type: SCStreamOutputType| {
                    if of_type != SCStreamOutputType::Screen || !cb_active.load(Ordering::Acquire) {
                        return;
                    }
                    if let Some(status) = sample.frame_status()
                        && !status.has_content()
                    {
                        return;
                    }

                    // Fail closed: drop any frame while a protected password/keychain/auth app
                    // is frontmost, and wake the background filter refresher on app switch.
                    if let Some((pid, is_protected)) = frontmost_app_status() {
                        if cb_last_pid.swap(pid, Ordering::AcqRel) != pid {
                            cb_wake.signal();
                        }
                        if is_protected {
                            return;
                        }
                    }

                    let now_ms = epoch_ms();
                    let prev_ms = cb_last_ms.load(Ordering::Relaxed);
                    if prev_ms != 0 && now_ms.saturating_sub(prev_ms) < min_interval_ms {
                        return;
                    }

                    let Some(pixel_buf) = sample.pixel_buffer() else {
                        return;
                    };
                    let Ok(guard) = pixel_buf.lock_read_only() else {
                        return;
                    };
                    let width = guard.width();
                    let height = guard.height();
                    let stride = guard.bytes_per_row();
                    if width == 0 || height == 0 {
                        return;
                    }
                    let (Ok(w32), Ok(h32)) = (u32::try_from(width), u32::try_from(height)) else {
                        return;
                    };
                    // SAFETY: `guard` holds a read-only CoreVideo lock on `pixel_buf` for the
                    // duration of this callback; we only read bytes before dropping `guard`.
                    let Some(bytes) = (unsafe { guard.as_slice() }) else {
                        return;
                    };

                    let thumb = compute_luma_thumb_bgra(bytes, w32, h32, stride);
                    if thumb.is_empty() {
                        return;
                    }

                    let scale_factor = if logical_width > 0.0 {
                        f64::from(w32) / logical_width
                    } else {
                        1.0
                    };

                    if let Ok(Some(_)) = cb_ring.push_if_changed_with(thumb, |seq, thumb_luma| {
                        let jpeg_bytes = encode_bgra_jpeg(bytes, w32, h32, stride, jpeg_quality)?;
                        Ok(CapturedFrame {
                            seq,
                            captured_at_ms: now_ms,
                            display_id: resolved_display_id,
                            width: w32,
                            height: h32,
                            scale_factor,
                            jpeg_bytes,
                            thumb_luma,
                        })
                    }) {
                        cb_last_ms.store(now_ms, Ordering::Relaxed);
                    }
                },
                SCStreamOutputType::Screen,
            )
            .map_err(|err| {
                ComputerError::PlatformError(format!("SCStream::add_output_handler: {err:?}"))
            })?;

        stream.start_capture().map_err(|err| {
            active.store(false, Ordering::Release);
            ComputerError::PlatformError(format!("SCStream::start_capture: {err:?}"))
        })?;

        let stream_slot = Arc::new(Mutex::new(Some(Arc::new(stream))));
        Self::spawn_filter_refresher(
            Arc::clone(&stream_slot),
            Arc::clone(&active),
            Arc::clone(&refresh_wake),
            resolved_display_id,
        );

        Ok(Self {
            stream: stream_slot,
            ring,
            active,
            refresh_wake,
            display_id: resolved_display_id,
            config,
        })
    }

    /// Periodically refreshes `SCContentFilter` (every ~2s or immediately when the frontmost
    /// app changes) so newly launched protected apps and newly created overlay windows are
    /// excluded dynamically without restarting the stream.
    fn spawn_filter_refresher(
        stream_slot: Arc<Mutex<Option<Arc<SCStream>>>>,
        active: Arc<AtomicBool>,
        wake: Arc<RefreshWake>,
        display_id: u32,
    ) {
        let _ = std::thread::Builder::new()
            .name("orbyn-scstream-filter".to_string())
            .spawn(move || {
                let mut seen_tick = 0u64;
                while active.load(Ordering::Acquire) {
                    let guard = wake
                        .mutex
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    let (guard, _) = wake
                        .condvar
                        .wait_timeout_while(guard, FILTER_REFRESH_INTERVAL, |tick| {
                            active.load(Ordering::Acquire) && *tick == seen_tick
                        })
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    seen_tick = *guard;
                    drop(guard);

                    if !active.load(Ordering::Acquire) {
                        break;
                    }
                    let sc_stream = stream_slot
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .clone();
                    let Some(sc_stream) = sc_stream else {
                        break;
                    };
                    if let Ok((_, fresh_filter)) = build_display_filter(Some(display_id))
                        && active.load(Ordering::Acquire)
                    {
                        let _ = sc_stream.update_content_filter(&fresh_filter);
                    }
                }
            });
    }

    /// Stops `SCStream` capture immediately and releases the native stream handle outside locks.
    pub fn stop(&self) {
        self.active.store(false, Ordering::Release);
        self.refresh_wake.signal();
        let handle = self
            .stream
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(stream) = handle {
            let _ = stream.stop_capture();
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn display_id(&self) -> u32 {
        self.display_id
    }

    pub fn latest(&self) -> Option<CapturedFrame> {
        self.ring.latest()
    }

    pub fn latest_since(&self, seq: u64) -> Option<CapturedFrame> {
        self.ring.latest_since(seq)
    }

    pub fn stats(&self) -> StreamStats {
        self.ring.stats()
    }
}

impl Drop for MacOsFrameStream {
    fn drop(&mut self) {
        self.stop();
    }
}
