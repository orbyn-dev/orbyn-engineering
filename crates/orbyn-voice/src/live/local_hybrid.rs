//! Default zero-billing `LocalHybridBackend`: local ASR transcripts + OS-native TTS playback
//! with immediate barge-in and hands-free stop-phrase cutoff.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::broadcast;

use crate::audio::resample_to_16k_mono;
use crate::error::{VoiceError, VoiceResult};
use crate::models::ModelDirResolver;
use crate::tts::{TtsEngine, clamp_tts_rate, normalize_locale_hint};
use crate::turn_detector::should_interrupt_on_partial;
use crate::types::{FinalTranscript, TARGET_SAMPLE_RATE_HZ};
use crate::vad::{AecMode, SileroVad, TURN_END_SILENCE_DEFAULT_MS, clamp_turn_end_silence_ms};

use super::{
    LIVE_EVENT_CHANNEL_CAPACITY, LiveTalkerBackend, LiveTalkerConfig, LiveTalkerEvent,
    LiveTalkerProvider, is_stop_phrase,
};

/// Safety ceiling for speaking state only when the TTS engine lacks exact OS completion callbacks.
const FALLBACK_SPEAKING_SAFETY_CEILING: Duration = Duration::from_secs(120);

struct LocalHybridState {
    connected: bool,
    config: LiveTalkerConfig,
    vad: SileroVad,
    aec_mode: AecMode,
    speaking_deadline: Option<Instant>,
}

/// Zero-billing local Live Talker backend powered by local ASR + [`TtsEngine`].
pub struct LocalHybridBackend {
    tts: Arc<dyn TtsEngine>,
    events_tx: broadcast::Sender<LiveTalkerEvent>,
    assistant_speaking: Arc<AtomicBool>,
    state: Mutex<LocalHybridState>,
}

impl LocalHybridBackend {
    /// Creates a new [`LocalHybridBackend`] backed by the provided [`TtsEngine`].
    pub fn new(tts: Arc<dyn TtsEngine>) -> Self {
        let (events_tx, _) = broadcast::channel(LIVE_EVENT_CHANNEL_CAPACITY);
        let resolver = ModelDirResolver::new(None);
        let vad = SileroVad::new(0.025, TURN_END_SILENCE_DEFAULT_MS, &resolver);
        Self {
            tts,
            events_tx,
            assistant_speaking: Arc::new(AtomicBool::new(false)),
            state: Mutex::new(LocalHybridState {
                connected: false,
                config: LiveTalkerConfig::default(),
                vad,
                aec_mode: AecMode::SoftwareAdaptive,
                speaking_deadline: None,
            }),
        }
    }

    /// Updates whether hardware AEC (e.g. macOS `VoiceProcessingIO`) is active on the mic input.
    pub fn set_hardware_aec(&self, enabled: bool) {
        if let Ok(mut guard) = self.state.lock() {
            guard.aec_mode = if enabled {
                AecMode::HardwareVoiceProcessing
            } else {
                AecMode::SoftwareAdaptive
            };
        }
    }

    /// Returns the active [`AecMode`] used for barge-in speech classification.
    pub fn aec_mode(&self) -> AecMode {
        self.state
            .lock()
            .map(|guard| guard.aec_mode)
            .unwrap_or_default()
    }

    /// Returns whether assistant TTS playback is currently active.
    ///
    /// When the underlying [`TtsEngine`] provides exact completion callbacks (e.g. macOS
    /// `AVSpeechSynthesizerDelegate` or `FakeTtsEngine`), this reflects real synthesizer state
    /// rather than a string-length duration guess.
    pub fn is_assistant_speaking(&self) -> bool {
        self.refresh_speaking_state(Instant::now())
    }

    /// Marks assistant TTS playback finished (for callers observing OS speech completion).
    pub fn mark_assistant_finished(&self) {
        self.assistant_speaking.store(false, Ordering::SeqCst);
        if let Ok(mut guard) = self.state.lock() {
            guard.speaking_deadline = None;
        }
    }

    /// Returns the current tracked adaptive noise floor RMS from the underlying VAD.
    pub fn noise_floor_rms(&self) -> f32 {
        self.state
            .lock()
            .map(|guard| guard.vad.noise_floor_rms())
            .unwrap_or(0.0)
    }

    fn refresh_speaking_state(&self, now: Instant) -> bool {
        if !self.assistant_speaking.load(Ordering::SeqCst) {
            return false;
        }
        if self.tts.supports_completion_callbacks() && !self.tts.is_speaking() {
            self.mark_assistant_finished();
            return false;
        }
        let expired = self.state.lock().ok().is_some_and(|guard| {
            guard
                .speaking_deadline
                .is_some_and(|deadline| now >= deadline)
        });
        if expired {
            self.mark_assistant_finished();
            false
        } else {
            true
        }
    }

    #[cfg(test)]
    pub(crate) fn expire_speaking_for_test(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.speaking_deadline = Some(Instant::now() - Duration::from_millis(1));
        }
    }

    /// Feeds a local ASR partial or final transcript into the Live Talker event stream.
    ///
    /// - Emits [`LiveTalkerEvent::UserTranscript`].
    /// - If the assistant is speaking and non-empty speech arrives, immediately interrupts playback.
    /// - If `is_final` and [`is_stop_phrase`] matches (`"stop"`, `"stop everything"`, `"cancel"`,
    ///   `"hold on"`), cuts playback and emits [`LiveTalkerEvent::StoppedByVoice`].
    pub fn ingest_asr_transcript(&self, text: &str, is_final: bool) -> VoiceResult<()> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }

        let stop_hit = is_stop_phrase(trimmed);
        let should_barge = is_final || should_interrupt_on_partial(trimmed, 2);
        let was_speaking = should_barge
            && self.refresh_speaking_state(Instant::now())
            && self.assistant_speaking.swap(false, Ordering::SeqCst);
        if was_speaking {
            self.mark_assistant_finished();
            let _ = self.tts.stop();
            let _ = self.events_tx.send(LiveTalkerEvent::BargedIn);
        }

        let _ = self.events_tx.send(LiveTalkerEvent::UserTranscript {
            text: trimmed.to_owned(),
            is_final,
        });

        if is_final && stop_hit {
            let _ = self.tts.stop();
            self.assistant_speaking.store(false, Ordering::SeqCst);
            let _ = self.events_tx.send(LiveTalkerEvent::StoppedByVoice);
        }

        Ok(())
    }

    /// Convenience wrapper accepting a [`FinalTranscript`] from local streaming ASR.
    pub fn ingest_final_transcript(&self, transcript: &FinalTranscript) -> VoiceResult<()> {
        self.ingest_asr_transcript(&transcript.text, true)
    }

    /// Emits assistant text and speaks it via the configured [`TtsEngine`].
    pub fn speak_assistant(&self, text: &str, is_final: bool) -> VoiceResult<()> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let (locale, tts_rate, voice_name) = {
            let guard = self
                .state
                .lock()
                .map_err(|_| VoiceError::Tts("local hybrid state lock poisoned".to_owned()))?;
            if !guard.connected {
                return Err(VoiceError::Tts(
                    "local hybrid live talker is not connected".to_owned(),
                ));
            }
            (
                guard.config.locale.clone(),
                guard.config.tts_rate.map(clamp_tts_rate),
                guard.config.voice_name.clone(),
            )
        };

        let _ = self.events_tx.send(LiveTalkerEvent::AssistantText {
            text: trimmed.to_owned(),
            is_final,
        });

        if self.tts.is_available() {
            if let Ok(mut guard) = self.state.lock() {
                guard.speaking_deadline = Some(Instant::now() + FALLBACK_SPEAKING_SAFETY_CEILING);
            }
            self.assistant_speaking.store(true, Ordering::SeqCst);
            let locale_hint = normalize_locale_hint(Some(&locale));
            if let Err(err) =
                self.tts
                    .speak_with_options(trimmed, locale_hint, tts_rate, voice_name.as_deref())
            {
                self.mark_assistant_finished();
                let _ = self.events_tx.send(LiveTalkerEvent::Error {
                    message: err.to_string(),
                });
                return Err(err);
            }
        }
        Ok(())
    }
}

#[async_trait]
impl LiveTalkerBackend for LocalHybridBackend {
    fn provider(&self) -> LiveTalkerProvider {
        LiveTalkerProvider::LocalHybrid
    }

    async fn connect(
        &mut self,
        config: LiveTalkerConfig,
    ) -> VoiceResult<broadcast::Receiver<LiveTalkerEvent>> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| VoiceError::Tts("local hybrid state lock poisoned".to_owned()))?;
        let hangover_ms = config
            .turn_end_silence_ms
            .map_or(TURN_END_SILENCE_DEFAULT_MS, clamp_turn_end_silence_ms);
        let resolver = ModelDirResolver::new(None);
        guard.vad = SileroVad::new(0.025, hangover_ms, &resolver);
        guard.aec_mode = if config.hardware_aec {
            AecMode::HardwareVoiceProcessing
        } else {
            AecMode::SoftwareAdaptive
        };
        guard.config = config;
        guard.connected = true;
        drop(guard);

        self.assistant_speaking.store(false, Ordering::SeqCst);
        let rx = self.events_tx.subscribe();
        let _ = self.events_tx.send(LiveTalkerEvent::Listening);
        Ok(rx)
    }

    async fn send_audio_pcm16(&self, pcm16_le: &[u8], sample_rate_hz: u32) -> VoiceResult<()> {
        let samples_f32 = pcm16_le_to_16k_f32(pcm16_le, sample_rate_hz);
        if samples_f32.is_empty() {
            return Ok(());
        }

        let speaking = self.refresh_speaking_state(Instant::now());
        let barged_in = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| VoiceError::Audio("local hybrid state lock poisoned".to_owned()))?;
            if !guard.connected {
                return Err(VoiceError::Audio(
                    "local hybrid live talker is not connected".to_owned(),
                ));
            }
            let aec_mode = guard.aec_mode;
            let detected = guard
                .vad
                .barge_in_detected_with_aec(&samples_f32, speaking, aec_mode);
            speaking && detected
        };

        if barged_in {
            self.interrupt_playback().await?;
        }
        Ok(())
    }

    async fn send_screen_frame_jpeg(&self, _jpeg_bytes: &[u8]) -> VoiceResult<()> {
        let enabled = {
            let guard = self
                .state
                .lock()
                .map_err(|_| VoiceError::Audio("local hybrid state lock poisoned".to_owned()))?;
            guard.connected && guard.config.enable_screen_frames
        };
        if !enabled {
            return Err(VoiceError::Audio(
                "screen frames are disabled unless Computer Use is also enabled".to_owned(),
            ));
        }
        Ok(())
    }

    async fn send_text(&self, text: &str) -> VoiceResult<()> {
        self.speak_assistant(text, true)
    }

    async fn send_tool_result(
        &self,
        _call_id: &str,
        _name: &str,
        result: Value,
    ) -> VoiceResult<()> {
        if let Some(summary) = result
            .get("spoken_summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            self.speak_assistant(summary, true)?;
        }
        Ok(())
    }

    async fn interrupt_playback(&self) -> VoiceResult<()> {
        self.mark_assistant_finished();
        self.tts.stop()?;
        let _ = self.events_tx.send(LiveTalkerEvent::BargedIn);
        Ok(())
    }

    async fn ingest_user_transcript(&self, text: &str, is_final: bool) -> VoiceResult<bool> {
        self.ingest_asr_transcript(text, is_final)?;
        Ok(true)
    }

    async fn close(&mut self) -> VoiceResult<()> {
        let _ = self.tts.stop();
        self.close_after_tts_stop().await
    }

    async fn close_after_tts_stop(&mut self) -> VoiceResult<()> {
        self.mark_assistant_finished();
        if let Ok(mut guard) = self.state.lock() {
            guard.connected = false;
        }
        let _ = self.events_tx.send(LiveTalkerEvent::Closed);
        Ok(())
    }
}

fn pcm16_le_to_16k_f32(pcm16_le: &[u8], sample_rate_hz: u32) -> Vec<f32> {
    let samples = crate::playback::pcm16_le_to_f32(pcm16_le);
    if samples.is_empty() {
        return samples;
    }
    if sample_rate_hz == 0 || sample_rate_hz == TARGET_SAMPLE_RATE_HZ {
        samples
    } else {
        resample_to_16k_mono(&samples, 1, sample_rate_hz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tts::FakeTtsEngine;

    #[tokio::test]
    async fn local_hybrid_ingest_after_tts_callback_completion_does_not_barge_in() {
        let tts = Arc::new(FakeTtsEngine::new());
        let mut backend = LocalHybridBackend::new(tts.clone());
        let mut rx = backend
            .connect(LiveTalkerConfig::default())
            .await
            .expect("connect");
        assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::Listening);

        backend.speak_assistant("all done", true).expect("speak");
        assert_eq!(
            rx.recv().await.unwrap(),
            LiveTalkerEvent::AssistantText {
                text: "all done".to_owned(),
                is_final: true,
            }
        );
        tts.finish_speaking();
        let stops_before = tts.stop_count();

        backend
            .ingest_asr_transcript("next question", true)
            .expect("ingest");
        assert_eq!(
            rx.recv().await.unwrap(),
            LiveTalkerEvent::UserTranscript {
                text: "next question".to_owned(),
                is_final: true,
            }
        );
        assert!(rx.try_recv().is_err(), "must not emit spurious BargedIn");
        assert_eq!(tts.stop_count(), stops_before);
    }
}
