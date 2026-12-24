//! Runtime mute, interrupt/barge-in, and external audio/transcript ingress for Live Talker.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use orbyn_voice::live::{LiveTalkerEvent, is_stop_phrase};
use orbyn_voice::tts::TtsEngine;
use tokio::sync::broadcast;

use crate::app::Core;
use crate::error::{CoreError, Result};

use super::live::LiveTalkerController;
use super::live_tools::cancel_active_runs;
use super::types::{
    LiveTalkerAudioRequest, LiveTalkerIngestResponse, LiveTalkerInterruptResponse,
    LiveTalkerMuteResponse, LiveTalkerTranscriptRequest, VoiceStreamEvent,
};

const MAX_LIVE_TRANSCRIPT_BYTES: usize = 16 * 1024;
const MAX_EXTERNAL_AUDIO_BYTES: usize = 512 * 1024;
const MIN_EXTERNAL_SAMPLE_RATE_HZ: u32 = 8_000;
const MAX_EXTERNAL_SAMPLE_RATE_HZ: u32 = 96_000;

fn ingest_resp(accepted: bool, muted: bool) -> LiveTalkerIngestResponse {
    LiveTalkerIngestResponse {
        ok: true,
        accepted,
        muted,
    }
}

impl LiveTalkerController {
    /// Atomically mutes or unmutes microphone capture and external ingress for the active session.
    pub fn set_muted(&self, muted: bool) -> Result<LiveTalkerMuteResponse> {
        if !self.set_muted_if_active(muted) {
            return Err(CoreError::Invalid("No active Live Talker session.".into()));
        }
        let _ = self.events_tx.send(LiveTalkerEvent::Muted { muted });
        Ok(LiveTalkerMuteResponse { ok: true, muted })
    }

    /// Immediately clears 24 kHz playback, stops TTS, interrupts backend playback, and broadcasts
    /// [`LiveTalkerEvent::BargedIn`].
    pub async fn interrupt(&self, tts: &Arc<dyn TtsEngine>) -> Result<LiveTalkerInterruptResponse> {
        let snapshot = self
            .active_session_snapshot()
            .ok_or_else(|| CoreError::Invalid("No active Live Talker session.".into()))?;
        self.hybrid_cancel.cancel_active_turn();
        if let Some(sink) = snapshot.output_sink {
            sink.clear();
        }
        let _ = tts.stop();
        if let Some(backend) = snapshot.backend {
            let locked = backend.lock().await;
            locked
                .interrupt_playback()
                .await
                .map_err(|err| CoreError::Invalid(err.to_string()))?;
        } else {
            let _ = self.events_tx.send(LiveTalkerEvent::BargedIn);
        }
        Ok(LiveTalkerInterruptResponse { ok: true })
    }

    /// Ingests an externally captured user transcript into the active Live Talker session.
    ///
    /// Suppressed cleanly when muted. Stop phrases trigger immediate barge-in and bound-thread run
    /// cancellation.
    pub async fn ingest_transcript(
        &self,
        req: LiveTalkerTranscriptRequest,
        core: Option<&Core>,
        voice_events_tx: &broadcast::Sender<VoiceStreamEvent>,
        tts: &Arc<dyn TtsEngine>,
    ) -> Result<LiveTalkerIngestResponse> {
        if req.text.len() > MAX_LIVE_TRANSCRIPT_BYTES {
            return Err(CoreError::Invalid(format!(
                "Live transcript exceeds {MAX_LIVE_TRANSCRIPT_BYTES} bytes."
            )));
        }
        let snapshot = self
            .active_session_snapshot()
            .ok_or_else(|| CoreError::Invalid("No active Live Talker session.".into()))?;
        if self.muted.load(Ordering::Acquire) {
            return Ok(ingest_resp(false, true));
        }
        let trimmed = req.text.trim();
        if trimmed.is_empty() {
            return Ok(ingest_resp(false, false));
        }

        let handled_by_backend = if let Some(ref backend) = snapshot.backend {
            let locked = backend.lock().await;
            locked
                .ingest_user_transcript(trimmed, req.is_final)
                .await
                .map_err(|err| CoreError::Invalid(err.to_string()))?
        } else {
            false
        };

        if handled_by_backend {
            if let Some(ref sink) = snapshot.output_sink
                && sink.is_playing()
            {
                sink.clear();
            }
            if tts.is_speaking() {
                self.hybrid_cancel.cancel_active_turn();
                let _ = tts.stop();
                let _ = self.events_tx.send(LiveTalkerEvent::BargedIn);
            }
            return Ok(ingest_resp(true, false));
        }

        let _ = self.events_tx.send(LiveTalkerEvent::UserTranscript {
            text: trimmed.to_owned(),
            is_final: req.is_final,
        });
        let _ = voice_events_tx.send(VoiceStreamEvent {
            session_id: snapshot.session_id,
            text: trimmed.to_owned(),
            is_final: req.is_final,
            vad_active: !req.is_final,
            active_app_id: None,
            active_window_id: None,
            audio_level: 0.0,
            routed_thread_id: snapshot.thread_id.clone(),
            routed_turn_id: None,
            utterance_seq: None,
            error: None,
        });

        let playback_active = snapshot
            .output_sink
            .as_ref()
            .is_some_and(|sink| sink.is_playing())
            || tts.is_speaking();
        let stop_hit = req.is_final && is_stop_phrase(trimmed);
        if playback_active || stop_hit {
            if let Some(ref sink) = snapshot.output_sink {
                sink.clear();
            }
            let _ = tts.stop();
            if let Some(ref backend) = snapshot.backend {
                let locked = backend.lock().await;
                let _ = locked.interrupt_playback().await;
            } else {
                let _ = self.events_tx.send(LiveTalkerEvent::BargedIn);
            }
        }
        if stop_hit {
            let _ = self.events_tx.send(LiveTalkerEvent::StoppedByVoice);
            if let (Some(tid), Some(core_ref)) = (snapshot.thread_id.as_deref(), core) {
                cancel_active_runs(core_ref, tid);
            }
        }

        Ok(ingest_resp(true, false))
    }

    /// Decodes externally captured PCM16 LE mono audio and forwards it to the active live backend.
    ///
    /// Suppressed cleanly when muted.
    pub async fn ingest_audio(
        &self,
        req: LiveTalkerAudioRequest,
    ) -> Result<LiveTalkerIngestResponse> {
        if !(MIN_EXTERNAL_SAMPLE_RATE_HZ..=MAX_EXTERNAL_SAMPLE_RATE_HZ)
            .contains(&req.sample_rate_hz)
        {
            return Err(CoreError::Invalid(format!(
                "Invalid sample_rate_hz {}; expected {MIN_EXTERNAL_SAMPLE_RATE_HZ}..={MAX_EXTERNAL_SAMPLE_RATE_HZ}.",
                req.sample_rate_hz
            )));
        }
        let encoded = req.pcm16_base64.trim();
        if encoded.len() > (MAX_EXTERNAL_AUDIO_BYTES / 3 + 1) * 4 {
            return Err(CoreError::Invalid(format!(
                "PCM16 audio payload exceeds {MAX_EXTERNAL_AUDIO_BYTES} bytes."
            )));
        }
        let pcm = BASE64_STANDARD
            .decode(encoded)
            .map_err(|err| CoreError::Invalid(format!("Invalid pcm16_base64 payload: {err}")))?;
        if pcm.len() > MAX_EXTERNAL_AUDIO_BYTES {
            return Err(CoreError::Invalid(format!(
                "PCM16 audio payload exceeds {MAX_EXTERNAL_AUDIO_BYTES} bytes."
            )));
        }
        if pcm.len() % 2 != 0 {
            return Err(CoreError::Invalid(
                "PCM16 audio payload must contain an even number of bytes.".into(),
            ));
        }

        let snapshot = self
            .active_session_snapshot()
            .ok_or_else(|| CoreError::Invalid("No active Live Talker session.".into()))?;
        if self.muted.load(Ordering::Acquire) {
            return Ok(ingest_resp(false, true));
        }
        if pcm.is_empty() {
            return Ok(ingest_resp(false, false));
        }
        if let Some(backend) = snapshot.backend {
            let locked = backend.lock().await;
            locked
                .send_audio_pcm16(&pcm, req.sample_rate_hz)
                .await
                .map_err(|err| CoreError::Invalid(err.to_string()))?;
        }
        Ok(ingest_resp(true, false))
    }
}

impl Core {
    /// Atomically sets microphone mute state on the active Live Talker session.
    pub fn set_live_talker_muted(&self, muted: bool) -> Result<LiveTalkerMuteResponse> {
        self.voice.inner.live.set_muted(muted)
    }

    /// Immediately interrupts active Live Talker playback (24 kHz sink, TTS, and backend).
    pub async fn interrupt_live_talker(&self) -> Result<LiveTalkerInterruptResponse> {
        self.voice.inner.live.interrupt(&self.voice.inner.tts).await
    }

    /// Feeds an externally captured user transcript into the active Live Talker session.
    pub async fn ingest_live_transcript(
        &self,
        req: LiveTalkerTranscriptRequest,
    ) -> Result<LiveTalkerIngestResponse> {
        self.voice
            .inner
            .live
            .ingest_transcript(
                req,
                Some(self),
                &self.voice.inner.events_tx,
                &self.voice.inner.tts,
            )
            .await
    }

    /// Feeds externally captured base64 PCM16 LE audio into the active Live Talker session.
    pub async fn ingest_live_audio(
        &self,
        req: LiveTalkerAudioRequest,
    ) -> Result<LiveTalkerIngestResponse> {
        self.voice.inner.live.ingest_audio(req).await
    }
}
