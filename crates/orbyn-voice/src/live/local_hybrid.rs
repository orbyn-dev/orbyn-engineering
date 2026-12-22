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
use crate::tts::TtsEngine;
use crate::types::{FinalTranscript, TARGET_SAMPLE_RATE_HZ};
use crate::vad::SileroVad;

use super::{
    LIVE_EVENT_CHANNEL_CAPACITY, LiveTalkerBackend, LiveTalkerConfig, LiveTalkerEvent,
    LiveTalkerProvider, is_stop_phrase,
};

struct LocalHybridState {
    connected: bool,
    config: LiveTalkerConfig,
    vad: SileroVad,
    speaking_until: Option<Instant>,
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
        let vad = SileroVad::new(0.025, 480, &resolver);
        Self {
            tts,
            events_tx,
            assistant_speaking: Arc::new(AtomicBool::new(false)),
            state: Mutex::new(LocalHybridState {
                connected: false,
                config: LiveTalkerConfig::default(),
                vad,
                speaking_until: None,
            }),
        }
    }

    /// Returns whether assistant TTS playback is currently active (automatically clearing
    /// once the estimated utterance playback window elapses so state never sticks `true`).
    pub fn is_assistant_speaking(&self) -> bool {
        self.refresh_speaking_state(Instant::now())
    }

    /// Marks assistant TTS playback finished (for callers observing OS speech completion).
    pub fn mark_assistant_finished(&self) {
        self.assistant_speaking.store(false, Ordering::SeqCst);
        if let Ok(mut guard) = self.state.lock() {
            guard.speaking_until = None;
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
        let expired = self
            .state
            .lock()
            .ok()
            .is_some_and(|guard| guard.speaking_until.is_some_and(|deadline| now >= deadline));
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
            guard.speaking_until = Some(Instant::now() - Duration::from_millis(1));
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

        let was_speaking = self.assistant_speaking.swap(false, Ordering::SeqCst);
        if was_speaking {
            let _ = self.tts.stop();
            let _ = self.events_tx.send(LiveTalkerEvent::BargedIn);
        }

        let _ = self.events_tx.send(LiveTalkerEvent::UserTranscript {
            text: trimmed.to_owned(),
            is_final,
        });

        if is_final && is_stop_phrase(trimmed) {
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
        let locale = {
            let guard = self
                .state
                .lock()
                .map_err(|_| VoiceError::Tts("local hybrid state lock poisoned".to_owned()))?;
            if !guard.connected {
                return Err(VoiceError::Tts(
                    "local hybrid live talker is not connected".to_owned(),
                ));
            }
            guard.config.locale.clone()
        };

        let _ = self.events_tx.send(LiveTalkerEvent::AssistantText {
            text: trimmed.to_owned(),
            is_final,
        });

        if self.tts.is_available() {
            let estimated_ms = (trimmed.chars().count() as u64)
                .saturating_mul(75)
                .clamp(1_500, 30_000);
            if let Ok(mut guard) = self.state.lock() {
                guard.speaking_until = Some(Instant::now() + Duration::from_millis(estimated_ms));
            }
            self.assistant_speaking.store(true, Ordering::SeqCst);
            if let Err(err) = self.tts.speak(trimmed, Some(&locale)) {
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
            // Always feed chunks to VAD: when `!speaking`, non-speech chunks adapt the noise floor;
            // when `speaking`, the elevated barge-in threshold detects direct user interruption.
            let detected = guard.vad.barge_in_detected(&samples_f32, speaking);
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

    async fn close(&mut self) -> VoiceResult<()> {
        self.mark_assistant_finished();
        let _ = self.tts.stop();
        if let Ok(mut guard) = self.state.lock() {
            guard.connected = false;
        }
        let _ = self.events_tx.send(LiveTalkerEvent::Closed);
        Ok(())
    }
}

fn pcm16_le_to_16k_f32(pcm16_le: &[u8], sample_rate_hz: u32) -> Vec<f32> {
    if pcm16_le.len() < 2 {
        return Vec::new();
    }
    let samples: Vec<f32> = pcm16_le
        .chunks_exact(2)
        .map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]]) as f32 / 32768.0)
        .collect();
    if sample_rate_hz == 0 || sample_rate_hz == TARGET_SAMPLE_RATE_HZ {
        samples
    } else {
        resample_to_16k_mono(&samples, 1, sample_rate_hz)
    }
}
