//! A settings change can revoke a start while it waits for the lifecycle lock or backend.
use super::*;
use tokio_util::sync::CancellationToken;

impl Core {
    pub(in crate::plugins::voice) fn live_start_settings(
        &self,
    ) -> Result<(CancellationToken, VoiceConfig)> {
        let _settings = self.voice.settings_guard();
        Ok((self.voice.inner.live.start_permit(), self.voice_config()?))
    }

    pub(in crate::plugins) fn update_voice_config(
        &self,
        update: impl FnOnce(VoiceConfig) -> Result<VoiceConfig>,
    ) -> Result<VoiceConfig> {
        // Serialize read/modify/write with teardown, including plugin toggle patches.
        let _write = self.voice.settings_guard();
        let current = self.voice_config()?;
        let route = (current.effective_routing_mode(), current.live_provider);
        let saved = self.store.save_voice_config(&update(current)?)?;
        if !saved.enabled || route != (saved.effective_routing_mode(), saved.live_provider) {
            self.voice.deactivate_live_now();
        }
        if !saved.enabled {
            let _ = self.voice.cancel();
        }
        if !saved.enabled || !saved.tts_replies {
            self.voice.stop_tts();
        }
        Ok(saved)
    }
}

impl LiveTalkerController {
    pub(super) async fn claim_start(
        &self,
        permit: &CancellationToken,
        call_id: Option<&str>,
    ) -> Result<tokio::sync::MutexGuard<'_, session::CallIds>> {
        let mut ids = tokio::select! {
            biased;
            () = permit.cancelled() => return Err(revoked()),
            ids = self.lifecycle.lock() => ids,
        };
        if permit.is_cancelled() {
            return Err(revoked());
        }
        if let Some(id) = call_id {
            ids.claim(id)?;
        }
        Ok(ids)
    }

    pub(in crate::plugins::voice) fn start_permit(&self) -> CancellationToken {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .starts
            .clone()
    }

    /// Connects `backend` with explicit live microphone capture and 24 kHz PCM playback sink.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_with_io(
        self: &Arc<Self>,
        backend: Box<dyn LiveTalkerBackend>,
        config: LiveTalkerConfig,
        chief_chat: bool,
        call_id: Option<String>,
        thread_id: Option<String>,
        core: Option<Weak<Core>>,
        voice_events_tx: broadcast::Sender<VoiceStreamEvent>,
        tts: Arc<dyn TtsEngine>,
        key_configured: bool,
        mic_input: Option<Box<dyn AudioSource>>,
        output_sink: Arc<dyn AudioOutputSink>,
    ) -> Result<LiveTalkerStatus> {
        self.start_permitted(
            self.start_permit(),
            backend,
            config,
            chief_chat,
            call_id,
            thread_id,
            core,
            voice_events_tx,
            tts,
            key_configured,
            mic_input,
            output_sink,
        )
        .await
    }
}

pub(super) fn revoked() -> CoreError {
    CoreError::Invalid("Voice settings changed. Start the call again.".into())
}

pub(super) fn stop_unpublished_io(
    input: &mut Option<Box<dyn AudioSource>>,
    output: &dyn AudioOutputSink,
) {
    if let Some(source) = input {
        source.stop();
    }
    output.stop();
}
