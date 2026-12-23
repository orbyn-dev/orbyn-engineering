use std::f32::consts::TAU;

use crate::error::VoiceResult;
use crate::types::{AudioFrame, TARGET_SAMPLE_RATE_HZ};

/// Streaming PCM audio source consumed by [`crate::session::VoiceSession`] and live talker capture.
pub trait AudioSource: Send {
    /// Sample rate of frames returned by [`Self::read_chunk`].
    fn sample_rate_hz(&self) -> u32;

    /// Reads up to `max_samples` mono PCM samples (`-1.0..=1.0`).
    ///
    /// Returns `Ok(None)` when the stream has ended or been stopped.
    fn read_chunk(&mut self, max_samples: usize) -> VoiceResult<Option<AudioFrame>>;

    /// Returns `true` when the underlying capture pipeline provides hardware acoustic echo
    /// cancellation (e.g. macOS `AVAudioEngine` `VoiceProcessingIO`).
    fn has_hardware_aec(&self) -> bool {
        false
    }

    /// Stops capture and releases any underlying audio device resources.
    fn stop(&mut self);
}

/// Canonical alias emphasizing input capture semantics alongside [`crate::playback::AudioOutputSink`].
pub use AudioSource as AudioInputSource;

/// Downmixes interleaved multi-channel PCM and linearly resamples it to 16 kHz mono.
pub fn resample_to_16k_mono(interleaved: &[f32], channels: usize, from_rate_hz: u32) -> Vec<f32> {
    if interleaved.is_empty() || channels == 0 || from_rate_hz == 0 {
        return Vec::new();
    }

    let frame_count = interleaved.len() / channels;
    if frame_count == 0 {
        return Vec::new();
    }

    let mut mono = Vec::with_capacity(frame_count);
    let inv_channels = 1.0 / (channels as f32);
    for frame in interleaved.chunks_exact(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push((sum * inv_channels).clamp(-1.0, 1.0));
    }

    if from_rate_hz == TARGET_SAMPLE_RATE_HZ {
        return mono;
    }

    let out_len = ((mono.len() as u128 * TARGET_SAMPLE_RATE_HZ as u128) / from_rate_hz as u128)
        .max(1) as usize;
    let ratio = (from_rate_hz as f64) / (TARGET_SAMPLE_RATE_HZ as f64);
    let last_idx = mono.len().saturating_sub(1);

    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = (i as f64) * ratio;
        let idx0 = (src_pos.floor() as usize).min(last_idx);
        let idx1 = (idx0 + 1).min(last_idx);
        let frac = (src_pos - idx0 as f64) as f32;
        let sample = mono[idx0] + (mono[idx1] - mono[idx0]) * frac;
        out.push(sample.clamp(-1.0, 1.0));
    }
    out
}

/// Deterministic in-memory audio source for unit and CI tests.
#[derive(Debug, Clone)]
pub struct FakeAudioSource {
    samples: Vec<f32>,
    sample_rate_hz: u32,
    cursor: usize,
    stopped: bool,
}

impl FakeAudioSource {
    /// Creates a fake audio source from mono samples at `sample_rate_hz`.
    pub fn new(samples: Vec<f32>, sample_rate_hz: u32) -> Self {
        Self {
            samples,
            sample_rate_hz: sample_rate_hz.max(1),
            cursor: 0,
            stopped: false,
        }
    }

    /// Creates a fake audio source already at 16 kHz mono.
    pub fn from_16k_samples(samples: Vec<f32>) -> Self {
        Self::new(samples, TARGET_SAMPLE_RATE_HZ)
    }

    /// Generates `duration_ms` of 16 kHz mono silence.
    pub fn silence_ms(duration_ms: u32) -> Vec<f32> {
        let count = ((TARGET_SAMPLE_RATE_HZ as usize) * (duration_ms as usize)) / 1_000;
        vec![0.0; count]
    }

    /// Generates `duration_ms` of a 16 kHz mono sine wave at `freq_hz` and `amplitude`.
    pub fn sine_wave_ms(freq_hz: f32, amplitude: f32, duration_ms: u32) -> Vec<f32> {
        let count = ((TARGET_SAMPLE_RATE_HZ as usize) * (duration_ms as usize)) / 1_000;
        let sr = TARGET_SAMPLE_RATE_HZ as f32;
        (0..count)
            .map(|i| amplitude * (TAU * freq_hz * (i as f32) / sr).sin())
            .collect()
    }

    /// Builds a deterministic utterance: leading silence + speech sine burst + trailing silence.
    pub fn speech_with_silence(
        leading_silence_ms: u32,
        speech_ms: u32,
        trailing_silence_ms: u32,
    ) -> Self {
        let mut samples = Self::silence_ms(leading_silence_ms);
        samples.extend(Self::sine_wave_ms(440.0, 0.25, speech_ms));
        samples.extend(Self::silence_ms(trailing_silence_ms));
        Self::from_16k_samples(samples)
    }

    /// Returns whether `stop()` has been called.
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }
}

impl AudioSource for FakeAudioSource {
    fn sample_rate_hz(&self) -> u32 {
        self.sample_rate_hz
    }

    fn read_chunk(&mut self, max_samples: usize) -> VoiceResult<Option<AudioFrame>> {
        if self.stopped || self.cursor >= self.samples.len() {
            return Ok(None);
        }
        let take = max_samples.max(1).min(self.samples.len() - self.cursor);
        let timestamp_ms = ((self.cursor as u64) * 1_000) / (self.sample_rate_hz.max(1) as u64);
        let slice = &self.samples[self.cursor..self.cursor + take];
        self.cursor += take;

        let resampled = if self.sample_rate_hz == TARGET_SAMPLE_RATE_HZ {
            slice.to_vec()
        } else {
            resample_to_16k_mono(slice, 1, self.sample_rate_hz)
        };

        Ok(Some(AudioFrame {
            samples: resampled,
            sample_rate_hz: TARGET_SAMPLE_RATE_HZ,
            timestamp_ms,
        }))
    }

    fn stop(&mut self) {
        self.stopped = true;
    }
}

#[cfg(feature = "live-audio")]
mod live {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{SampleFormat, Stream};

    use super::{AudioSource, resample_to_16k_mono};
    use crate::error::{VoiceError, VoiceResult};
    use crate::types::{AudioFrame, TARGET_SAMPLE_RATE_HZ};

    /// Maximum buffered 16 kHz samples (~10 seconds) to bound memory if consumers stall.
    const MAX_RING_SAMPLES: usize = (TARGET_SAMPLE_RATE_HZ as usize) * 10;

    /// Live microphone capture backed by `cpal` (CoreAudio / WASAPI / ALSA).
    pub struct CpalAudioSource {
        stream: Option<Stream>,
        ring: Arc<Mutex<VecDeque<f32>>>,
        started_at: Instant,
        emitted_samples: u64,
        stopped: bool,
    }

    // SAFETY: `cpal::Stream` is only dropped on `stop()` / `Drop` and never shared across threads
    // simultaneously (`CpalAudioSource` owns it exclusively via `&mut self`).
    unsafe impl Send for CpalAudioSource {}

    impl CpalAudioSource {
        /// Opens the system default microphone and starts streaming 16 kHz mono PCM.
        pub fn start_default() -> VoiceResult<Self> {
            let host = cpal::default_host();
            let device = host.default_input_device().ok_or_else(|| {
                VoiceError::Audio("no default audio input device available".to_string())
            })?;

            let supported = device.default_input_config().map_err(|err| {
                VoiceError::Audio(format!("failed to query default input config: {err}"))
            })?;

            let channels = supported.channels() as usize;
            let sample_rate = supported.sample_rate().0;
            let sample_format = supported.sample_format();
            let config: cpal::StreamConfig = supported.into();

            let ring = Arc::new(Mutex::new(VecDeque::with_capacity(
                (TARGET_SAMPLE_RATE_HZ as usize) * 2,
            )));
            let ring_cb = Arc::clone(&ring);

            let err_fn = |err| {
                tracing::warn!(error = %err, "cpal input stream error");
            };

            let push_interleaved = move |interleaved: &[f32]| {
                let pcm_16k = resample_to_16k_mono(interleaved, channels, sample_rate);
                if pcm_16k.is_empty() {
                    return;
                }
                if let Ok(mut buf) = ring_cb.lock() {
                    for s in pcm_16k {
                        if buf.len() >= MAX_RING_SAMPLES {
                            buf.pop_front();
                        }
                        buf.push_back(s);
                    }
                }
            };

            let stream = match sample_format {
                SampleFormat::F32 => {
                    let push = push_interleaved;
                    device.build_input_stream(
                        &config,
                        move |data: &[f32], _| push(data),
                        err_fn,
                        None,
                    )
                }
                SampleFormat::I16 => {
                    let push = push_interleaved;
                    device.build_input_stream(
                        &config,
                        move |data: &[i16], _| {
                            let converted: Vec<f32> = data
                                .iter()
                                .map(|&s| (s as f32) / (i16::MAX as f32))
                                .collect();
                            push(&converted);
                        },
                        err_fn,
                        None,
                    )
                }
                SampleFormat::U16 => {
                    let push = push_interleaved;
                    device.build_input_stream(
                        &config,
                        move |data: &[u16], _| {
                            let converted: Vec<f32> = data
                                .iter()
                                .map(|&s| ((s as f32) / (u16::MAX as f32)) * 2.0 - 1.0)
                                .collect();
                            push(&converted);
                        },
                        err_fn,
                        None,
                    )
                }
                other => {
                    return Err(VoiceError::Audio(format!(
                        "unsupported input sample format: {other:?}"
                    )));
                }
            }
            .map_err(|err| VoiceError::Audio(format!("failed to build input stream: {err}")))?;

            stream
                .play()
                .map_err(|err| VoiceError::Audio(format!("failed to start input stream: {err}")))?;

            Ok(Self {
                stream: Some(stream),
                ring,
                started_at: Instant::now(),
                emitted_samples: 0,
                stopped: false,
            })
        }
    }

    impl AudioSource for CpalAudioSource {
        fn sample_rate_hz(&self) -> u32 {
            TARGET_SAMPLE_RATE_HZ
        }

        fn read_chunk(&mut self, max_samples: usize) -> VoiceResult<Option<AudioFrame>> {
            if self.stopped {
                return Ok(None);
            }

            let target = max_samples.max(1);
            let frame_ms = ((target as u64) * 1_000) / (TARGET_SAMPLE_RATE_HZ as u64);
            let wait_ms = (frame_ms.saturating_add(30)).clamp(45, 250);
            let deadline = Instant::now() + Duration::from_millis(wait_ms);
            let mut out = Vec::with_capacity(target);

            while out.len() < target && !self.stopped {
                if let Ok(mut buf) = self.ring.lock() {
                    while out.len() < target {
                        match buf.pop_front() {
                            Some(s) => out.push(s),
                            None => break,
                        }
                    }
                }
                if out.len() >= target || Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }

            if out.is_empty() && self.stopped {
                return Ok(None);
            }

            let timestamp_ms = self.started_at.elapsed().as_millis().min(u64::MAX as u128) as u64;
            self.emitted_samples = self.emitted_samples.saturating_add(out.len() as u64);

            Ok(Some(AudioFrame {
                samples: out,
                sample_rate_hz: TARGET_SAMPLE_RATE_HZ,
                timestamp_ms,
            }))
        }

        fn stop(&mut self) {
            self.stopped = true;
            // Dropping the cpal::Stream stops and releases the OS audio device cleanly.
            self.stream = None;
        }
    }

    impl Drop for CpalAudioSource {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(feature = "live-audio")]
pub use live::CpalAudioSource;

#[cfg(target_os = "macos")]
#[path = "audio_aec.rs"]
mod macos_aec;

#[cfg(target_os = "macos")]
pub use macos_aec::MacosVoiceProcessingAudioSource;

/// Opens the best available live microphone source for full-duplex streaming:
/// - macOS: tries `AVAudioEngine` `VoiceProcessingIO` hardware AEC first, falling back to `cpal`.
/// - Windows/Linux: uses `CpalAudioSource::start_default()`.
pub fn open_default_live_input() -> VoiceResult<Box<dyn AudioSource>> {
    #[cfg(target_os = "macos")]
    {
        match MacosVoiceProcessingAudioSource::start_default() {
            Ok(src) => return Ok(Box::new(src)),
            Err(err) => {
                tracing::debug!(
                    %err,
                    "macOS VoiceProcessingIO AEC unavailable; falling back to cpal input"
                );
            }
        }
    }

    #[cfg(feature = "live-audio")]
    {
        CpalAudioSource::start_default().map(|src| Box::new(src) as Box<dyn AudioSource>)
    }

    #[cfg(not(feature = "live-audio"))]
    {
        Err(crate::error::VoiceError::Audio(
            "live-audio feature is disabled".to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::CHUNK_SAMPLES;

    #[test]
    fn resample_48k_stereo_to_16k_mono_preserves_duration_and_amplitude() {
        // 48 kHz stereo for 100 ms => 4800 stereo frames => 9600 interleaved samples.
        let mut interleaved = Vec::with_capacity(4_800 * 2);
        for _ in 0..4_800 {
            interleaved.push(0.4);
            interleaved.push(0.8);
        }

        let mono_16k = resample_to_16k_mono(&interleaved, 2, 48_000);
        assert_eq!(mono_16k.len(), 1_600);
        for sample in mono_16k {
            assert!((sample - 0.6).abs() < 1e-4, "expected ~0.6, got {sample}");
        }
    }

    #[test]
    fn resample_handles_empty_or_zero_params() {
        assert!(resample_to_16k_mono(&[], 1, 16_000).is_empty());
        assert!(resample_to_16k_mono(&[0.5, 0.5], 0, 16_000).is_empty());
        assert!(resample_to_16k_mono(&[0.5, 0.5], 1, 0).is_empty());
    }

    #[test]
    fn fake_audio_source_emits_160ms_chunks_and_stops_cleanly() {
        let mut src = FakeAudioSource::speech_with_silence(160, 320, 160);
        assert_eq!(src.sample_rate_hz(), TARGET_SAMPLE_RATE_HZ);

        let mut chunks = Vec::new();
        while let Some(frame) = src.read_chunk(CHUNK_SAMPLES).expect("read chunk") {
            chunks.push(frame);
        }

        assert_eq!(chunks.len(), 4);
        assert_eq!(chunks[0].timestamp_ms, 0);
        assert_eq!(chunks[1].timestamp_ms, 160);
        assert_eq!(chunks[2].timestamp_ms, 320);
        assert_eq!(chunks[3].timestamp_ms, 480);

        src.stop();
        assert!(src.is_stopped());
        assert!(src.read_chunk(CHUNK_SAMPLES).expect("stopped").is_none());
    }
}
