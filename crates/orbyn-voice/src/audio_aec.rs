//! macOS `AVAudioEngine` `VoiceProcessingIO` hardware AEC capture wrapper.
//! Real-time tap pushes raw mono samples via `try_lock()` into a pre-allocated ring buffer
//! with zero heap allocation; resampling to 16 kHz runs on the consumer thread in `read_chunk`.

use std::collections::VecDeque;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{AudioSource, resample_to_16k_mono};
use crate::error::{VoiceError, VoiceResult};
use crate::types::{AudioFrame, TARGET_SAMPLE_RATE_HZ};

const MAX_RAW_RING_SAMPLES: usize = 48_000 * 4;

type OrbynMacosAecCallback =
    extern "C" fn(samples: *const f32, count: usize, sample_rate_hz: u32, ctx: *mut c_void);

unsafe extern "C" {
    fn orbyn_macos_aec_start(
        cb: OrbynMacosAecCallback,
        ctx: *mut c_void,
        err_buf: *mut c_char,
        err_len: usize,
    ) -> *mut c_void;
    fn orbyn_macos_aec_stop(handle: *mut c_void);
    fn orbyn_macos_aec_destroy(handle: *mut c_void);
}

struct RawAudioRing {
    sample_rate_hz: u32,
    samples: VecDeque<f32>,
}

struct CallbackContext {
    ring: Arc<Mutex<RawAudioRing>>,
}

extern "C" fn aec_audio_callback(
    samples: *const f32,
    count: usize,
    sample_rate_hz: u32,
    ctx: *mut c_void,
) {
    if samples.is_null() || count == 0 || sample_rate_hz == 0 || ctx.is_null() {
        return;
    }
    // SAFETY: `ctx` lives until `orbyn_macos_aec_stop`/`destroy` detaches under `self.lock`.
    let context = unsafe { &*(ctx as *const CallbackContext) };
    let slice = unsafe { std::slice::from_raw_parts(samples, count) };
    let Ok(mut raw) = context.ring.try_lock() else {
        return;
    };
    raw.sample_rate_hz = sample_rate_hz;
    for &s in slice {
        if raw.samples.len() >= MAX_RAW_RING_SAMPLES {
            raw.samples.pop_front();
        }
        raw.samples.push_back(s);
    }
}

/// macOS microphone capture using `AVAudioEngine` with `VoiceProcessingIO` hardware AEC.
pub struct MacosVoiceProcessingAudioSource {
    handle: *mut c_void,
    ctx: *mut CallbackContext,
    ring: Arc<Mutex<RawAudioRing>>,
    pending_16k: VecDeque<f32>,
    started_at: Instant,
    stopped: bool,
}

// SAFETY: Exclusively owns Objective-C handle + context, synchronizing detach before drop.
unsafe impl Send for MacosVoiceProcessingAudioSource {}

impl MacosVoiceProcessingAudioSource {
    pub fn start_default() -> VoiceResult<Self> {
        let ring = Arc::new(Mutex::new(RawAudioRing {
            sample_rate_hz: TARGET_SAMPLE_RATE_HZ,
            samples: VecDeque::with_capacity(MAX_RAW_RING_SAMPLES),
        }));
        let ctx = Box::into_raw(Box::new(CallbackContext {
            ring: Arc::clone(&ring),
        }));
        let mut err_buf = [0_i8; 512];
        let handle = unsafe {
            orbyn_macos_aec_start(
                aec_audio_callback,
                ctx as *mut c_void,
                err_buf.as_mut_ptr(),
                err_buf.len(),
            )
        };
        if handle.is_null() {
            unsafe { drop(Box::from_raw(ctx)) };
            let msg = unsafe { CStr::from_ptr(err_buf.as_ptr()) }
                .to_string_lossy()
                .trim()
                .to_owned();
            return Err(VoiceError::Audio(if msg.is_empty() {
                "failed to start macOS VoiceProcessingIO AEC capture".to_owned()
            } else {
                msg
            }));
        }
        Ok(Self {
            handle,
            ctx,
            ring,
            pending_16k: VecDeque::with_capacity(TARGET_SAMPLE_RATE_HZ as usize),
            started_at: Instant::now(),
            stopped: false,
        })
    }

    fn drain_raw_into_16k(&mut self) {
        let (rate_hz, raw_batch) = {
            let Ok(mut raw) = self.ring.lock() else {
                return;
            };
            if raw.samples.is_empty() {
                return;
            }
            (
                raw.sample_rate_hz.max(1),
                raw.samples.drain(..).collect::<Vec<f32>>(),
            )
        };
        self.pending_16k
            .extend(resample_to_16k_mono(&raw_batch, 1, rate_hz));
    }
}

impl AudioSource for MacosVoiceProcessingAudioSource {
    fn sample_rate_hz(&self) -> u32 {
        TARGET_SAMPLE_RATE_HZ
    }
    fn has_hardware_aec(&self) -> bool {
        true
    }
    fn read_chunk(&mut self, max_samples: usize) -> VoiceResult<Option<AudioFrame>> {
        if self.stopped {
            return Ok(None);
        }
        let target = max_samples.max(1);
        let frame_ms = ((target as u64) * 1_000) / (TARGET_SAMPLE_RATE_HZ as u64);
        let deadline =
            Instant::now() + Duration::from_millis(frame_ms.saturating_add(30).clamp(45, 250));
        let mut out = Vec::with_capacity(target);
        while out.len() < target && !self.stopped {
            self.drain_raw_into_16k();
            while out.len() < target {
                match self.pending_16k.pop_front() {
                    Some(s) => out.push(s),
                    None => break,
                }
            }
            if out.len() >= target || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        if out.is_empty() && self.stopped {
            return Ok(None);
        }
        Ok(Some(AudioFrame {
            samples: out,
            sample_rate_hz: TARGET_SAMPLE_RATE_HZ,
            timestamp_ms: self.started_at.elapsed().as_millis().min(u64::MAX as u128) as u64,
        }))
    }
    fn stop(&mut self) {
        self.stopped = true;
        if !self.handle.is_null() {
            unsafe { orbyn_macos_aec_stop(self.handle) };
        }
    }
}

impl Drop for MacosVoiceProcessingAudioSource {
    fn drop(&mut self) {
        self.stopped = true;
        if !self.handle.is_null() {
            unsafe { orbyn_macos_aec_destroy(self.handle) };
            self.handle = std::ptr::null_mut();
        }
        if !self.ctx.is_null() {
            unsafe { drop(Box::from_raw(self.ctx)) };
            self.ctx = std::ptr::null_mut();
        }
    }
}
