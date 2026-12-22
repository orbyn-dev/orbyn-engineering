//! Cross-platform bounded change-gated frame ring and privacy exclusion rules
//! for continuous desktop capture streams.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::screenshot::{DEFAULT_JPEG_QUALITY, MAX_CAPTURE_WIDTH};
use crate::types::ComputerError;

/// Default maximum frame rate for continuous screen capture.
pub const DEFAULT_STREAM_MAX_FPS: f32 = 1.5;

/// Default mean-absolute-difference threshold (`0.0..=1.0`) below which static frames are dropped.
pub const DEFAULT_CHANGE_THRESHOLD: f32 = 0.015;

/// Default bounded capacity of the in-memory frame ring buffer.
pub const DEFAULT_RING_CAPACITY: usize = 4;

/// Width of the downsampled luma thumbnail used for fast change detection.
pub const THUMB_WIDTH: usize = 32;

/// Height of the downsampled luma thumbnail used for fast change detection.
pub const THUMB_HEIGHT: usize = 18;

const ORBYN_APP_MARKERS: &[&str] = &[
    "com.orbyn.",
    "com.kinqsradio.orbyn",
    "orbyn.engineering",
    "orbyn engineering",
    "orbyn-engineering",
    "orbyn computer overlay",
];

const PROTECTED_APP_MARKERS: &[&str] = &[
    "com.apple.keychainaccess",
    "keychainaccess",
    "keychain access",
    "com.apple.passwords",
    "com.apple.securityagent",
    "securityagent",
    "com.apple.localauthentication",
    "localauthentication",
    "com.apple.coreservicesuiagent",
    "coreservicesuiagent",
    "consent.exe",
    "credentialuibroker.exe",
    "com.agilebits.onepassword",
    "com.1password",
    "1password",
    "com.bitwarden",
    "bitwarden",
    "org.keepassxc.keepassxc",
    "keepassxc",
    "com.dashlane",
    "dashlane",
    "com.lastpass",
    "lastpass",
];

const EXCLUDED_OVERLAY_TITLES: &[&str] = &["orbyn computer overlay", "computer-overlay"];

/// Configuration for a bounded change-gated continuous screen capture stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamConfig {
    pub max_fps: f32,
    pub max_width: u32,
    pub jpeg_quality: u8,
    pub change_threshold: f32,
    pub ring_capacity: usize,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            max_fps: DEFAULT_STREAM_MAX_FPS,
            max_width: MAX_CAPTURE_WIDTH,
            jpeg_quality: DEFAULT_JPEG_QUALITY,
            change_threshold: DEFAULT_CHANGE_THRESHOLD,
            ring_capacity: DEFAULT_RING_CAPACITY,
        }
    }
}

impl StreamConfig {
    /// Returns a sanitized copy with valid bounds for capture rate, dimensions, and ring size.
    pub fn sanitized(&self) -> Self {
        let max_fps = if self.max_fps.is_finite() && self.max_fps > 0.0 {
            self.max_fps.clamp(0.1, 30.0)
        } else {
            DEFAULT_STREAM_MAX_FPS
        };
        let max_width = if self.max_width == 0 {
            MAX_CAPTURE_WIDTH
        } else {
            self.max_width.clamp(64, 3840)
        };
        let jpeg_quality = self.jpeg_quality.clamp(20, 100);
        let change_threshold = if self.change_threshold.is_finite() {
            self.change_threshold.clamp(0.0, 1.0)
        } else {
            DEFAULT_CHANGE_THRESHOLD
        };
        let ring_capacity = self.ring_capacity.clamp(1, 32);
        Self {
            max_fps,
            max_width,
            jpeg_quality,
            change_threshold,
            ring_capacity,
        }
    }

    /// Minimum interval in milliseconds between accepted frames at `max_fps`.
    pub fn min_interval_ms(&self) -> u64 {
        let fps = self.sanitized().max_fps;
        ((1000.0 / f64::from(fps)).round() as u64).max(1)
    }
}

/// One change-gated captured frame stored in a [`FrameRing`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapturedFrame {
    pub seq: u64,
    pub captured_at_ms: u64,
    pub display_id: u32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub jpeg_bytes: Vec<u8>,
    pub thumb_luma: Vec<u8>,
}

/// Runtime telemetry counters for a [`FrameRing`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamStats {
    pub frames_seen: u64,
    pub frames_accepted: u64,
    pub frames_dropped_static: u64,
    pub frames_evicted: u64,
    pub latest_seq: u64,
    pub buffered: usize,
}

/// Computes a compact `32x18` Rec.601 luma thumbnail from a strided RGBA8 buffer.
pub fn compute_luma_thumb_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    stride_bytes: usize,
) -> Vec<u8> {
    compute_luma_thumb_4ch(rgba, width, height, stride_bytes, false)
}

/// Computes a compact `32x18` Rec.601 luma thumbnail from a strided BGRA8 buffer.
pub fn compute_luma_thumb_bgra(
    bgra: &[u8],
    width: u32,
    height: u32,
    stride_bytes: usize,
) -> Vec<u8> {
    compute_luma_thumb_4ch(bgra, width, height, stride_bytes, true)
}

fn compute_luma_thumb_4ch(
    buf: &[u8],
    width: u32,
    height: u32,
    stride_bytes: usize,
    is_bgra: bool,
) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || stride_bytes < w.saturating_mul(4) {
        return Vec::new();
    }
    let Some(required) = h
        .checked_sub(1)
        .and_then(|rows| rows.checked_mul(stride_bytes))
        .and_then(|prefix| prefix.checked_add(w.saturating_mul(4)))
    else {
        return Vec::new();
    };
    if buf.len() < required {
        return Vec::new();
    }

    let mut thumb = Vec::with_capacity(THUMB_WIDTH * THUMB_HEIGHT);
    for ty in 0..THUMB_HEIGHT {
        let sy = ((ty * 2 + 1) * h) / (THUMB_HEIGHT * 2);
        let row_offset = sy.min(h - 1) * stride_bytes;
        for tx in 0..THUMB_WIDTH {
            let sx = ((tx * 2 + 1) * w) / (THUMB_WIDTH * 2);
            let idx = row_offset + sx.min(w - 1) * 4;
            let (r, g, b) = if is_bgra {
                (
                    u16::from(buf[idx + 2]),
                    u16::from(buf[idx + 1]),
                    u16::from(buf[idx]),
                )
            } else {
                (
                    u16::from(buf[idx]),
                    u16::from(buf[idx + 1]),
                    u16::from(buf[idx + 2]),
                )
            };
            let luma = ((77 * r + 150 * g + 29 * b) >> 8) as u8;
            thumb.push(luma);
        }
    }
    thumb
}

/// Returns the normalized mean absolute difference (`0.0..=1.0`) between two luma thumbnails.
pub fn mean_abs_diff(a: &[u8], b: &[u8]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 1.0;
    }
    let sum: u64 = a
        .iter()
        .zip(b.iter())
        .map(|(&lhs, &rhs)| u64::from(lhs.abs_diff(rhs)))
        .sum();
    (sum as f64 / (a.len() as f64 * 255.0)) as f32
}

/// Fast change-detection gate that suppresses static frames when `diff < change_threshold`.
#[derive(Debug, Clone)]
pub struct FrameGate {
    threshold: f32,
    last_thumb: Option<Vec<u8>>,
}

impl FrameGate {
    pub fn new(change_threshold: f32) -> Self {
        let threshold = if change_threshold.is_finite() {
            change_threshold.clamp(0.0, 1.0)
        } else {
            DEFAULT_CHANGE_THRESHOLD
        };
        Self {
            threshold,
            last_thumb: None,
        }
    }

    pub fn threshold(&self) -> f32 {
        self.threshold
    }

    /// Returns `(accepted, diff)`. The first frame is always accepted; subsequent frames
    /// are accepted only when `mean_abs_diff(prev, thumb) >= threshold`.
    pub fn should_accept(&mut self, thumb: &[u8]) -> (bool, f32) {
        let diff = match self.last_thumb.as_deref() {
            None => 1.0,
            Some(prev) => mean_abs_diff(prev, thumb),
        };
        if self.last_thumb.is_none() || diff >= self.threshold {
            self.last_thumb = Some(thumb.to_vec());
            (true, diff)
        } else {
            (false, diff)
        }
    }

    /// Resets gate memory so the next frame is treated as fresh.
    pub fn reset(&mut self) {
        self.last_thumb = None;
    }
}

#[derive(Debug)]
struct FrameRingInner {
    capacity: usize,
    frames: VecDeque<CapturedFrame>,
    gate: FrameGate,
    gate_epoch: u64,
    next_seq: u64,
    stats: StreamStats,
}

/// Thread-safe, bounded, change-gated in-memory ring of recent [`CapturedFrame`]s.
#[derive(Debug, Clone)]
pub struct FrameRing {
    inner: Arc<Mutex<FrameRingInner>>,
}

impl FrameRing {
    pub fn new(capacity: usize, change_threshold: f32) -> Self {
        Self {
            inner: Arc::new(Mutex::new(FrameRingInner {
                capacity: capacity.max(1),
                frames: VecDeque::with_capacity(capacity.max(1)),
                gate: FrameGate::new(change_threshold),
                gate_epoch: 0,
                next_seq: 1,
                stats: StreamStats::default(),
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, FrameRingInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Pushes `frame` if its `thumb_luma` passes [`FrameGate`].
    /// Static frames return `None` without entering the ring.
    pub fn push_if_changed(&self, mut frame: CapturedFrame) -> Option<CapturedFrame> {
        let mut inner = self.lock();
        inner.stats.frames_seen = inner.stats.frames_seen.saturating_add(1);
        let (accepted, _) = inner.gate.should_accept(&frame.thumb_luma);
        if !accepted {
            inner.stats.frames_dropped_static = inner.stats.frames_dropped_static.saturating_add(1);
            return None;
        }
        let seq = inner.next_seq;
        inner.next_seq = inner.next_seq.saturating_add(1);
        inner.gate_epoch = inner.gate_epoch.saturating_add(1);
        frame.seq = seq;
        if inner.frames.len() >= inner.capacity {
            inner.frames.pop_front();
            inner.stats.frames_evicted = inner.stats.frames_evicted.saturating_add(1);
        }
        inner.frames.push_back(frame.clone());
        inner.stats.frames_accepted = inner.stats.frames_accepted.saturating_add(1);
        inner.stats.latest_seq = seq;
        inner.stats.buffered = inner.frames.len();
        Some(frame)
    }

    /// Evaluates [`FrameGate`] on `thumb_luma` first and invokes `build` only when the
    /// screen changed, avoiding JPEG encoding work on static frames.
    pub fn push_if_changed_with<F>(
        &self,
        thumb_luma: Vec<u8>,
        build: F,
    ) -> Result<Option<CapturedFrame>, ComputerError>
    where
        F: FnOnce(u64, Vec<u8>) -> Result<CapturedFrame, ComputerError>,
    {
        let (assigned_seq, my_epoch, prev_thumb) = {
            let mut inner = self.lock();
            inner.stats.frames_seen = inner.stats.frames_seen.saturating_add(1);
            let prev_thumb = inner.gate.last_thumb.clone();
            let (accepted, _) = inner.gate.should_accept(&thumb_luma);
            if !accepted {
                inner.stats.frames_dropped_static =
                    inner.stats.frames_dropped_static.saturating_add(1);
                return Ok(None);
            }
            let seq = inner.next_seq;
            inner.next_seq = inner.next_seq.saturating_add(1);
            inner.gate_epoch = inner.gate_epoch.saturating_add(1);
            (seq, inner.gate_epoch, prev_thumb)
        };

        let built = match build(assigned_seq, thumb_luma) {
            Ok(mut frame) => {
                frame.seq = assigned_seq;
                frame
            }
            Err(err) => {
                let mut inner = self.lock();
                // Roll back `last_thumb` only if no newer frame or `clear()` advanced the gate.
                if inner.gate_epoch == my_epoch {
                    inner.gate.last_thumb = prev_thumb;
                }
                return Err(err);
            }
        };

        let mut inner = self.lock();
        if inner.frames.len() >= inner.capacity {
            inner.frames.pop_front();
            inner.stats.frames_evicted = inner.stats.frames_evicted.saturating_add(1);
        }
        inner.frames.push_back(built.clone());
        inner.stats.frames_accepted = inner.stats.frames_accepted.saturating_add(1);
        inner.stats.latest_seq = inner.stats.latest_seq.max(assigned_seq);
        inner.stats.buffered = inner.frames.len();
        Ok(Some(built))
    }

    /// Returns the most recently accepted frame, if any.
    pub fn latest(&self) -> Option<CapturedFrame> {
        self.lock().frames.back().cloned()
    }

    /// Returns the latest frame only if its `seq` is strictly newer than `seq`.
    pub fn latest_since(&self, seq: u64) -> Option<CapturedFrame> {
        self.lock()
            .frames
            .back()
            .filter(|frame| frame.seq > seq)
            .cloned()
    }

    /// Empties buffered frames and resets change-gate state.
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.frames.clear();
        inner.gate.reset();
        inner.gate_epoch = inner.gate_epoch.saturating_add(1);
        inner.stats.buffered = 0;
    }

    /// Returns current ring statistics.
    pub fn stats(&self) -> StreamStats {
        self.lock().stats
    }
}

fn matches_markers(value: &str, markers: &[&str], match_passwords_leaf: bool) -> bool {
    let lower = value
        .trim()
        .trim_end_matches(['/', '\\'])
        .trim()
        .to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    let trimmed_compact = compact.trim_end_matches(['/', '\\']);
    let leaf = trimmed_compact
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed_compact)
        .trim_end_matches(".app");
    (match_passwords_leaf && leaf == "passwords")
        || markers
            .iter()
            .any(|m| lower.contains(m) || trimmed_compact.contains(m) || leaf == *m)
}

/// Returns `true` when an app is a protected password manager, keychain, or OS auth dialog
/// whose frames must never be captured (used both for `SCContentFilter` exclusion and for
/// fail-closed frame drops when frontmost).
pub fn is_protected_stream_app(bundle_id: Option<&str>, app_name: Option<&str>) -> bool {
    bundle_id.is_some_and(|v| matches_markers(v, PROTECTED_APP_MARKERS, true))
        || app_name.is_some_and(|v| matches_markers(v, PROTECTED_APP_MARKERS, true))
}

/// Returns `true` when a running application must be excluded from continuous screen capture
/// (Orbyn Engineering overlays plus all protected password, keychain, and authentication apps).
pub fn is_excluded_stream_app(bundle_id: Option<&str>, app_name: Option<&str>) -> bool {
    is_protected_stream_app(bundle_id, app_name)
        || bundle_id.is_some_and(|v| matches_markers(v, ORBYN_APP_MARKERS, false))
        || app_name.is_some_and(|v| matches_markers(v, ORBYN_APP_MARKERS, false))
}

/// Returns `true` when a window title belongs to an Orbyn click-through overlay window.
pub fn is_excluded_overlay_window(window_title: Option<&str>) -> bool {
    let Some(title) = window_title else {
        return false;
    };
    let lower = title.trim().to_ascii_lowercase();
    !lower.is_empty() && EXCLUDED_OVERLAY_TITLES.iter().any(|m| lower.contains(m))
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;
