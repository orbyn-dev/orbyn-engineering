//! Real-time 24 kHz mono PCM ring-buffer audio playback sink with instant barge-in flush.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::error::VoiceResult;

/// Canonical assistant PCM16 output sample rate emitted by Gemini Live and OpenAI Realtime.
pub const PLAYBACK_SAMPLE_RATE_HZ: u32 = 24_000;
const MAX_PLAYBACK_BUFFER_SECS: usize = 15;

/// Streaming PCM16 mono audio output sink supporting instant barge-in flush and pause/resume.
pub trait AudioOutputSink: Send + Sync {
    fn enqueue_pcm16(&self, pcm16_le: &[u8], sample_rate_hz: u32) -> VoiceResult<()>;
    /// Convenience method for writing 24 kHz mono PCM16 frames directly into the playback sink.
    fn write_pcm16_24k(&self, pcm16_le: &[u8]) -> VoiceResult<()> {
        self.enqueue_pcm16(pcm16_le, PLAYBACK_SAMPLE_RATE_HZ)
    }
    fn clear(&self);
    fn interrupt(&self) {
        self.clear();
    }
    fn pause(&self) -> bool {
        false
    }
    fn resume(&self) -> bool {
        false
    }
    fn is_paused(&self) -> bool {
        false
    }
    /// True after the output callback has consumed audio, not just on enqueue.
    fn playback_started(&self) -> bool {
        false
    }
    fn is_playing(&self) -> bool;
    fn buffered_samples(&self) -> usize;
    fn stop(&self) {
        self.clear();
    }
    /// Registers a non-blocking callback invoked whenever buffered playback drains or is cleared.
    fn register_drain_waker(&self, _waker: Arc<dyn Fn() + Send + Sync>) {}
}

/// Converts little-endian signed 16-bit PCM bytes into mono `f32` samples (`-1.0..=1.0`).
pub fn pcm16_le_to_f32(pcm16_le: &[u8]) -> Vec<f32> {
    pcm16_le
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| (i16::from_le_bytes(pair) as f32 / 32_768.0).clamp(-1.0, 1.0))
        .collect()
}

/// Converts mono `f32` PCM samples (`-1.0..=1.0`) into little-endian signed 16-bit PCM bytes.
pub fn f32_to_pcm16_le(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        let clamped = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        out.extend_from_slice(&((clamped * 32_767.0).round() as i16).to_le_bytes());
    }
    out
}

/// Linearly resamples mono floating-point PCM from `from_rate_hz` to `to_rate_hz`.
pub fn resample_mono(samples: &[f32], from_rate_hz: u32, to_rate_hz: u32) -> Vec<f32> {
    if samples.is_empty() || from_rate_hz == 0 || to_rate_hz == 0 {
        return Vec::new();
    }
    if from_rate_hz == to_rate_hz {
        return samples.to_vec();
    }
    let out_len =
        ((samples.len() as u128 * to_rate_hz as u128) / from_rate_hz as u128).max(1) as usize;
    let ratio = (from_rate_hz as f64) / (to_rate_hz as f64);
    let last = samples.len().saturating_sub(1);
    (0..out_len)
        .map(|i| {
            let pos = (i as f64) * ratio;
            let i0 = (pos.floor() as usize).min(last);
            let i1 = (i0 + 1).min(last);
            let f = (pos - i0 as f64) as f32;
            (samples[i0] + (samples[i1] - samples[i0]) * f).clamp(-1.0, 1.0)
        })
        .collect()
}

#[derive(Debug, Default)]
struct MemorySinkState {
    ring: VecDeque<f32>,
    enqueued_chunks: Vec<(Vec<u8>, u32)>,
    total_bytes_enqueued: usize,
    clear_count: usize,
    paused: bool,
    stopped: bool,
}

#[derive(Default)]
struct DrainWakerSlot(Mutex<Option<Arc<dyn Fn() + Send + Sync>>>);
impl std::fmt::Debug for DrainWakerSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DrainWakerSlot")
    }
}
impl DrainWakerSlot {
    fn set(&self, waker: Arc<dyn Fn() + Send + Sync>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(waker);
    }
    fn fire(&self, try_only: bool) {
        let g = if try_only {
            self.0.try_lock().ok()
        } else {
            self.0.lock().ok()
        };
        if let Some(f) = g.and_then(|g| g.clone()) {
            f();
        }
    }
}

/// Deterministic in-memory [`AudioOutputSink`] for unit and integration tests.
#[derive(Debug, Default)]
pub struct MemoryAudioOutputSink {
    state: Mutex<MemorySinkState>,
    drain_waker: DrainWakerSlot,
}

impl MemoryAudioOutputSink {
    pub fn new() -> Self {
        Self::default()
    }
    fn lock_state(&self) -> MutexGuard<'_, MemorySinkState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    pub fn enqueued_chunks(&self) -> Vec<(Vec<u8>, u32)> {
        self.lock_state().enqueued_chunks.clone()
    }
    pub fn total_bytes_enqueued(&self) -> usize {
        self.lock_state().total_bytes_enqueued
    }
    pub fn clear_count(&self) -> usize {
        self.lock_state().clear_count
    }
    pub fn is_stopped(&self) -> bool {
        self.lock_state().stopped
    }
    pub fn drain_samples(&self, count: usize) -> Vec<f32> {
        let (drained, became_empty) = {
            let mut g = self.lock_state();
            let had = !g.ring.is_empty();
            let take = count.min(g.ring.len());
            let drained: Vec<f32> = g.ring.drain(..take).collect();
            let empty = g.ring.is_empty();
            if empty {
                g.paused = false;
            }
            (drained, had && empty)
        };
        if became_empty {
            self.drain_waker.fire(false);
        }
        drained
    }
}

impl AudioOutputSink for MemoryAudioOutputSink {
    fn enqueue_pcm16(&self, pcm16_le: &[u8], sample_rate_hz: u32) -> VoiceResult<()> {
        if pcm16_le.len() < 2 {
            return Ok(());
        }
        let rate = if sample_rate_hz == 0 {
            PLAYBACK_SAMPLE_RATE_HZ
        } else {
            sample_rate_hz
        };
        let samples = resample_mono(&pcm16_le_to_f32(pcm16_le), rate, PLAYBACK_SAMPLE_RATE_HZ);
        let max_samples = (PLAYBACK_SAMPLE_RATE_HZ as usize) * MAX_PLAYBACK_BUFFER_SECS;
        let mut g = self.lock_state();
        if g.ring.is_empty() {
            g.paused = false;
        }
        g.enqueued_chunks.push((pcm16_le.to_vec(), rate));
        g.total_bytes_enqueued = g.total_bytes_enqueued.saturating_add(pcm16_le.len());
        for s in samples {
            if g.ring.len() >= max_samples {
                g.ring.pop_front();
            }
            g.ring.push_back(s);
        }
        Ok(())
    }
    fn clear(&self) {
        {
            let mut g = self.lock_state();
            g.ring.clear();
            g.paused = false;
            g.clear_count += 1;
        }
        self.drain_waker.fire(false);
    }
    fn pause(&self) -> bool {
        let mut g = self.lock_state();
        (!g.ring.is_empty() && !g.paused)
            .then(|| g.paused = true)
            .is_some()
    }
    fn resume(&self) -> bool {
        let mut g = self.lock_state();
        if g.ring.is_empty() {
            g.paused = false;
            return false;
        }
        g.paused.then(|| g.paused = false).is_some()
    }
    fn is_paused(&self) -> bool {
        let g = self.lock_state();
        !g.ring.is_empty() && g.paused
    }
    fn is_playing(&self) -> bool {
        !self.lock_state().ring.is_empty()
    }
    fn buffered_samples(&self) -> usize {
        self.lock_state().ring.len()
    }
    fn stop(&self) {
        {
            let mut g = self.lock_state();
            g.ring.clear();
            g.paused = false;
            g.stopped = true;
        }
        self.drain_waker.fire(false);
    }
    fn register_drain_waker(&self, waker: Arc<dyn Fn() + Send + Sync>) {
        self.drain_waker.set(waker);
    }
}

/// No-op [`AudioOutputSink`] used as a graceful fallback on headless hosts without speakers.
#[derive(Debug, Default)]
pub struct NoopAudioOutputSink;

impl AudioOutputSink for NoopAudioOutputSink {
    fn enqueue_pcm16(&self, _pcm16_le: &[u8], _sample_rate_hz: u32) -> VoiceResult<()> {
        Ok(())
    }
    fn clear(&self) {}
    fn is_playing(&self) -> bool {
        false
    }
    fn buffered_samples(&self) -> usize {
        0
    }
}

#[cfg(feature = "live-audio")]
mod cpal_sink {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::error::VoiceError;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{SampleFormat, Stream};

    #[allow(dead_code)]
    struct SendStream(Stream);
    // SAFETY: Exclusively owned behind `Mutex<Option<SendStream>>`, dropped on `stop`/`Drop`.
    unsafe impl Send for SendStream {}

    #[derive(Default)]
    struct Playback {
        queued_or_playing: AtomicBool,
        rendered: AtomicBool,
    }

    /// Live 24 kHz mono PCM playback sink backed by `cpal` (CoreAudio / WASAPI / ALSA).
    pub struct CpalAudioOutputSink {
        stream: Mutex<Option<SendStream>>,
        ring: Arc<Mutex<VecDeque<f32>>>,
        playing: Arc<Playback>,
        paused: Arc<AtomicBool>,
        drain_waker: Arc<DrainWakerSlot>,
        device_rate_hz: u32,
        max_ring_samples: usize,
    }

    impl CpalAudioOutputSink {
        pub fn start_default() -> VoiceResult<Self> {
            let device = cpal::default_host()
                .default_output_device()
                .ok_or_else(|| VoiceError::Audio("no default audio output device".to_owned()))?;
            let supported = device
                .default_output_config()
                .map_err(|e| VoiceError::Audio(format!("default output config failed: {e}")))?;
            let channels = (supported.channels() as usize).max(1);
            let device_rate_hz = supported.sample_rate().0.max(8_000);
            let fmt = supported.sample_format();
            let cfg: cpal::StreamConfig = supported.into();
            let max_ring_samples = (device_rate_hz as usize) * MAX_PLAYBACK_BUFFER_SECS;
            let ring = Arc::new(Mutex::new(VecDeque::with_capacity(
                (device_rate_hz as usize) * 2,
            )));
            let playing = Arc::new(Playback::default());
            let paused = Arc::new(AtomicBool::new(false));
            let drain_waker = Arc::new(DrainWakerSlot::default());
            let (r, p, ps, dw) = (
                Arc::clone(&ring),
                Arc::clone(&playing),
                Arc::clone(&paused),
                Arc::clone(&drain_waker),
            );
            let err_fn = |err| tracing::warn!(error = %err, "cpal output stream error");

            let stream = match fmt {
                SampleFormat::F32 => device.build_output_stream(
                    &cfg,
                    move |d: &mut [f32], _| fill_output(&r, &p, &ps, &dw, channels, d, |s| s),
                    err_fn,
                    None,
                ),
                SampleFormat::I16 => device.build_output_stream(
                    &cfg,
                    move |d: &mut [i16], _| {
                        fill_output(&r, &p, &ps, &dw, channels, d, |s| {
                            (s.clamp(-1.0, 1.0) * 32_767.0) as i16
                        });
                    },
                    err_fn,
                    None,
                ),
                SampleFormat::U16 => device.build_output_stream(
                    &cfg,
                    move |d: &mut [u16], _| {
                        fill_output(&r, &p, &ps, &dw, channels, d, |s| {
                            (((s.clamp(-1.0, 1.0) + 1.0) * 0.5) * u16::MAX as f32) as u16
                        });
                    },
                    err_fn,
                    None,
                ),
                other => return Err(VoiceError::Audio(format!("unsupported format: {other:?}"))),
            }
            .map_err(|e| VoiceError::Audio(format!("build output stream failed: {e}")))?;
            stream
                .play()
                .map_err(|e| VoiceError::Audio(format!("start output stream failed: {e}")))?;
            Ok(Self {
                stream: Mutex::new(Some(SendStream(stream))),
                ring,
                playing,
                paused,
                drain_waker,
                device_rate_hz,
                max_ring_samples,
            })
        }
    }

    fn fill_output<T: Copy>(
        ring: &Arc<Mutex<VecDeque<f32>>>,
        playing: &Arc<Playback>,
        paused: &Arc<AtomicBool>,
        drain_waker: &Arc<DrainWakerSlot>,
        channels: usize,
        out: &mut [T],
        convert: impl Fn(f32) -> T,
    ) {
        let zero = convert(0.0);
        if paused.load(Ordering::Acquire) {
            out.fill(zero);
            return;
        }
        let drained = {
            let Ok(mut buf) = ring.try_lock() else {
                out.fill(zero);
                return;
            };
            let mut produced = false;
            for frame in out.chunks_mut(channels) {
                if let Some(s) = buf.pop_front() {
                    produced = true;
                    frame.fill(convert(s));
                } else {
                    frame.fill(zero);
                }
            }
            playing.rendered.store(produced, Ordering::Release);
            let active = produced || !buf.is_empty();
            playing.queued_or_playing.swap(active, Ordering::AcqRel) && !active
        };
        if drained {
            paused.store(false, Ordering::Release);
            drain_waker.fire(true);
        }
    }

    impl AudioOutputSink for CpalAudioOutputSink {
        fn enqueue_pcm16(&self, pcm16_le: &[u8], sample_rate_hz: u32) -> VoiceResult<()> {
            if pcm16_le.len() < 2 {
                return Ok(());
            }
            let rate = if sample_rate_hz == 0 {
                PLAYBACK_SAMPLE_RATE_HZ
            } else {
                sample_rate_hz
            };
            let samples = resample_mono(&pcm16_le_to_f32(pcm16_le), rate, self.device_rate_hz);
            if let Ok(mut buf) = self.ring.lock() {
                if buf.is_empty() {
                    self.paused.store(false, Ordering::Release);
                }
                for s in samples {
                    if buf.len() >= self.max_ring_samples {
                        buf.pop_front();
                    }
                    buf.push_back(s);
                }
                self.playing
                    .queued_or_playing
                    .store(!buf.is_empty(), Ordering::Release);
            }
            Ok(())
        }
        fn clear(&self) {
            if let Ok(mut buf) = self.ring.lock() {
                buf.clear();
                self.playing.rendered.store(false, Ordering::Release);
                self.playing
                    .queued_or_playing
                    .store(false, Ordering::Release);
            }
            self.paused.store(false, Ordering::Release);
            self.drain_waker.fire(false);
        }
        fn pause(&self) -> bool {
            if !self.playing.queued_or_playing.load(Ordering::Acquire)
                || self.paused.swap(true, Ordering::AcqRel)
            {
                return false;
            }
            if !self.playing.queued_or_playing.load(Ordering::Acquire) {
                self.paused.store(false, Ordering::Release);
                return false;
            }
            true
        }
        fn resume(&self) -> bool {
            if !self.playing.queued_or_playing.load(Ordering::Acquire) {
                self.paused.store(false, Ordering::Release);
                return false;
            }
            self.paused.swap(false, Ordering::AcqRel)
        }
        fn is_paused(&self) -> bool {
            self.playing.queued_or_playing.load(Ordering::Acquire)
                && self.paused.load(Ordering::Acquire)
        }
        fn playback_started(&self) -> bool {
            self.playing.rendered.load(Ordering::Acquire) && !self.is_paused()
        }
        fn is_playing(&self) -> bool {
            self.playing.queued_or_playing.load(Ordering::Acquire)
        }
        fn buffered_samples(&self) -> usize {
            self.ring.lock().map(|b| b.len()).unwrap_or(0)
        }
        fn stop(&self) {
            self.clear();
            if let Ok(mut g) = self.stream.lock() {
                *g = None;
            }
        }
        fn register_drain_waker(&self, waker: Arc<dyn Fn() + Send + Sync>) {
            self.drain_waker.set(waker);
        }
    }

    #[test]
    fn enqueued_samples_need_an_output_callback_before_playback_is_confirmed() {
        let ring = Arc::new(Mutex::new(VecDeque::from([0.25_f32])));
        let playing = Arc::new(Playback::default());
        let paused = Arc::new(AtomicBool::new(true));
        let waker = Arc::new(DrainWakerSlot::default());
        let render = || fill_output(&ring, &playing, &paused, &waker, 1, &mut [0.0], |s| s);
        playing.queued_or_playing.store(true, Ordering::Release);
        render();
        assert!(!playing.rendered.load(Ordering::Acquire));
        paused.store(false, Ordering::Release);
        render();
        assert!(playing.rendered.load(Ordering::Acquire));
        render();
        assert!(!playing.rendered.load(Ordering::Acquire));
    }

    impl Drop for CpalAudioOutputSink {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(feature = "live-audio")]
pub use cpal_sink::CpalAudioOutputSink;

/// Opens the system default 24 kHz PCM playback sink when `live-audio` is enabled.
pub fn open_default_output_sink() -> VoiceResult<Arc<dyn AudioOutputSink>> {
    #[cfg(feature = "live-audio")]
    {
        CpalAudioOutputSink::start_default().map(|s| Arc::new(s) as Arc<dyn AudioOutputSink>)
    }
    #[cfg(not(feature = "live-audio"))]
    {
        Ok(Arc::new(NoopAudioOutputSink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm16_resample_and_memory_sink_barge_in_flush() {
        let input = vec![-1.0_f32, -0.5, 0.0, 0.5, 1.0];
        let decoded = pcm16_le_to_f32(&f32_to_pcm16_le(&input));
        assert!(
            input
                .iter()
                .zip(&decoded)
                .all(|(a, b)| (a - b).abs() < 1e-3)
        );
        assert_eq!(
            resample_mono(&vec![0.5_f32; 240], 24_000, 48_000).len(),
            480
        );

        let sink = MemoryAudioOutputSink::new();
        let pcm = f32_to_pcm16_le(&vec![0.25_f32; 480]);
        sink.enqueue_pcm16(&pcm, PLAYBACK_SAMPLE_RATE_HZ).unwrap();
        assert!(sink.is_playing());
        assert_eq!(sink.buffered_samples(), 480);
        assert_eq!(sink.drain_samples(120).len(), 120);
        sink.interrupt();
        assert!(!sink.is_playing());
        assert_eq!(sink.buffered_samples(), 0);
        assert_eq!(sink.clear_count(), 1);
        sink.stop();
        assert!(sink.is_stopped());

        use std::sync::atomic::{AtomicUsize, Ordering};
        let noop = NoopAudioOutputSink;
        assert!(!noop.pause() && !noop.resume() && !noop.is_paused());
        let (s2, w) = (MemoryAudioOutputSink::new(), Arc::new(AtomicUsize::new(0)));
        let wc = w.clone();
        s2.register_drain_waker(Arc::new(move || _ = wc.fetch_add(1, Ordering::SeqCst)));
        assert!(!s2.pause() && !s2.resume() && !s2.is_paused());
        s2.write_pcm16_24k(&f32_to_pcm16_le(&[0.25_f32; 240]))
            .unwrap();
        assert!(s2.pause() && s2.is_paused() && s2.is_playing() && !s2.pause());
        assert!(s2.resume() && !s2.is_paused());
        assert_eq!(
            (s2.drain_samples(120).len(), w.load(Ordering::SeqCst)),
            (120, 0)
        );
        assert_eq!(
            (s2.drain_samples(120).len(), w.load(Ordering::SeqCst)),
            (120, 1)
        );
        assert!(!s2.is_playing() && !s2.is_paused());
    }
}
