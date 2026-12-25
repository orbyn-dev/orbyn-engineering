//! Optional local neural streaming TTS engine with chunked 24 kHz PCM playback,
//! pause/resume, instant barge-in flush, and automatic OS-native fallback.

pub mod sherpa_ffi;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};

use tokio::sync::watch;

use crate::error::{VoiceError, VoiceResult};
use crate::models::ModelDirResolver;
use crate::playback::{
    AudioOutputSink, PLAYBACK_SAMPLE_RATE_HZ, f32_to_pcm16_le, open_default_output_sink,
    resample_mono,
};
use crate::tts::{TTS_RATE_DEFAULT, TtsEngine, clamp_tts_rate};

pub use sherpa_ffi::{
    KOKORO_TTS_PACK_DIR, NeuralTtsPackPaths, SherpaOnnxNeuralTts, parse_speaker_id,
};

/// 40 ms chunk size at 24 kHz mono for `< 150 ms` TTFA and responsive pause/barge-in control.
pub const NEURAL_TTS_CHUNK_SAMPLES_24K: usize = 960;

/// Pluggable local neural TTS synthesizer emitting streaming mono `f32` PCM chunks (`-1.0..=1.0`).
/// Returning `false` from `on_chunk` aborts synthesis immediately on barge-in.
pub trait NeuralTtsSynthesizer: Send + Sync {
    fn is_available(&self) -> bool {
        true
    }
    fn synthesize_chunks(
        &self,
        text: &str,
        voice: Option<&str>,
        speed: f32,
        on_chunk: &mut dyn FnMut(&[f32], u32) -> bool,
    ) -> VoiceResult<()>;
}

struct SharedState {
    sink: Arc<dyn AudioOutputSink>,
    speaking: AtomicBool,
    synthesizing: AtomicBool,
    paused: AtomicBool,
    generation: AtomicU64,
    pause_gate: (Mutex<(bool, u64)>, Condvar),
    completion_tx: watch::Sender<u64>,
}

impl SharedState {
    fn can_continue(&self, my_gen: u64) -> bool {
        if self.generation.load(Ordering::Acquire) != my_gen {
            return false;
        }
        let mut g = self.pause_gate.0.lock().unwrap_or_else(|e| e.into_inner());
        while g.0 && g.1 == my_gen {
            g = self.pause_gate.1.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        g.1 == my_gen
    }

    fn set_gate(&self, paused: bool, next_gen: Option<u64>, notify: bool) {
        let mut g = self.pause_gate.0.lock().unwrap_or_else(|e| e.into_inner());
        g.0 = paused;
        if let Some(id) = next_gen {
            g.1 = id;
        }
        drop(g);
        if notify {
            self.pause_gate.1.notify_all();
        }
    }

    fn finish_if_idle(&self) -> bool {
        let active = self.synthesizing.load(Ordering::SeqCst)
            || (self.speaking.load(Ordering::SeqCst) && self.sink.is_playing());
        if !active && self.speaking.swap(false, Ordering::AcqRel) {
            self.paused.store(false, Ordering::Release);
            self.completion_tx.send_modify(|n| *n = n.wrapping_add(1));
        }
        active
    }
}

/// Streaming local neural [`TtsEngine`] piping resampled 24 kHz PCM16 chunks into an
/// [`AudioOutputSink`] with exact speaking-state synchronization for hardware AEC.
pub struct LocalNeuralTtsEngine {
    synthesizer: Arc<dyn NeuralTtsSynthesizer>,
    shared: Arc<SharedState>,
}

impl LocalNeuralTtsEngine {
    pub fn new(synthesizer: Arc<dyn NeuralTtsSynthesizer>, sink: Arc<dyn AudioOutputSink>) -> Self {
        let (completion_tx, _) = watch::channel(0_u64);
        let shared = Arc::new(SharedState {
            sink: Arc::clone(&sink),
            speaking: AtomicBool::new(false),
            synthesizing: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            pause_gate: (Mutex::new((false, 0)), Condvar::new()),
            completion_tx,
        });
        let weak = Arc::downgrade(&shared);
        sink.register_drain_waker(Arc::new(move || {
            if let Some(st) = weak.upgrade() {
                let _ = st.finish_if_idle();
            }
        }));
        Self {
            synthesizer,
            shared,
        }
    }
}

impl Drop for LocalNeuralTtsEngine {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl TtsEngine for LocalNeuralTtsEngine {
    fn is_available(&self) -> bool {
        self.synthesizer.is_available()
    }
    fn speak(&self, text: &str, locale: Option<&str>) -> VoiceResult<()> {
        self.speak_with_options(text, locale, None, None)
    }

    fn speak_with_options(
        &self,
        text: &str,
        _locale: Option<&str>,
        rate: Option<f32>,
        voice_name: Option<&str>,
    ) -> VoiceResult<()> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        if !self.synthesizer.is_available() {
            return Err(VoiceError::RuntimeUnavailable {
                engine: "local_neural_tts".into(),
                detail: "local neural TTS synthesizer is unavailable".into(),
            });
        }
        let speed = rate.map(clamp_tts_rate).unwrap_or(TTS_RATE_DEFAULT);
        let my_gen = self.shared.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared.set_gate(false, Some(my_gen), true);
        self.shared.paused.store(false, Ordering::Release);
        self.shared.synthesizing.store(true, Ordering::SeqCst);
        self.shared.speaking.store(true, Ordering::SeqCst);
        self.shared.sink.clear();

        let (first_tx, first_rx) = mpsc::sync_channel::<VoiceResult<()>>(1);
        let (synth, st) = (Arc::clone(&self.synthesizer), Arc::clone(&self.shared));
        let owned_text = trimmed.to_owned();
        let owned_voice = voice_name
            .map(str::trim)
            .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("system"))
            .map(str::to_owned);

        std::thread::Builder::new()
            .name("orbyn-neural-tts".into())
            .spawn(move || run_worker(synth, st, my_gen, owned_text, owned_voice, speed, first_tx))
            .map_err(|err| {
                self.shared.synthesizing.store(false, Ordering::SeqCst);
                self.shared.paused.store(false, Ordering::Release);
                self.shared.speaking.store(false, Ordering::Release);
                VoiceError::Tts(format!("spawn neural TTS failed: {err}"))
            })?;
        first_rx.recv().unwrap_or(Ok(()))
    }

    fn is_speaking(&self) -> bool {
        self.shared.finish_if_idle()
    }
    fn pause(&self) -> VoiceResult<bool> {
        if !self.is_speaking() || self.shared.paused.swap(true, Ordering::AcqRel) {
            return Ok(false);
        }
        self.shared.set_gate(true, None, false);
        let _ = self.shared.sink.pause();
        Ok(true)
    }
    fn resume(&self) -> VoiceResult<bool> {
        let speaking = self.is_speaking();
        let was_paused = self.shared.paused.swap(false, Ordering::AcqRel);
        self.shared.set_gate(false, None, true);
        if speaking && was_paused {
            let _ = self.shared.sink.resume();
            return Ok(true);
        }
        Ok(false)
    }
    fn is_paused(&self) -> bool {
        self.is_speaking() && self.shared.paused.load(Ordering::Acquire)
    }
    fn supports_completion_callbacks(&self) -> bool {
        true
    }
    fn subscribe_completion(&self) -> Option<watch::Receiver<u64>> {
        Some(self.shared.completion_tx.subscribe())
    }
    fn stop(&self) -> VoiceResult<()> {
        let next_gen = self.shared.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared.synthesizing.store(false, Ordering::SeqCst);
        self.shared.paused.store(false, Ordering::Release);
        self.shared.set_gate(false, Some(next_gen), true);
        self.shared.sink.clear();
        if self.shared.speaking.swap(false, Ordering::AcqRel) {
            self.shared
                .completion_tx
                .send_modify(|n| *n = n.wrapping_add(1));
        }
        Ok(())
    }
}

fn run_worker(
    synth: Arc<dyn NeuralTtsSynthesizer>,
    st: Arc<SharedState>,
    my_gen: u64,
    text: String,
    voice: Option<String>,
    speed: f32,
    first_tx: mpsc::SyncSender<VoiceResult<()>>,
) {
    let (mut first_sent, mut write_err) = (false, None);
    let res = synth.synthesize_chunks(&text, voice.as_deref(), speed, &mut |samples, sr| {
        if !st.can_continue(my_gen) {
            return false;
        }
        if samples.is_empty() {
            return true;
        }
        let hz = if sr == 0 { PLAYBACK_SAMPLE_RATE_HZ } else { sr };
        for slice in
            resample_mono(samples, hz, PLAYBACK_SAMPLE_RATE_HZ).chunks(NEURAL_TTS_CHUNK_SAMPLES_24K)
        {
            if !st.can_continue(my_gen) {
                return false;
            }
            if let Err(e) = st.sink.write_pcm16_24k(&f32_to_pcm16_le(slice)) {
                write_err = Some(e);
                return false;
            }
            if !first_sent {
                first_sent = true;
                let _ = first_tx.send(Ok(()));
            }
        }
        true
    });
    if let Some(err) = write_err.or_else(|| res.err()) {
        if !first_sent {
            if st.generation.load(Ordering::Acquire) == my_gen {
                st.synthesizing.store(false, Ordering::SeqCst);
                let _ = st.finish_if_idle();
            }
            let _ = first_tx.send(Err(err));
            return;
        }
        tracing::warn!(error = %err, "local neural TTS interrupted mid-utterance");
    } else if !first_sent {
        let _ = first_tx.send(Ok(()));
    }
    if st.generation.load(Ordering::Acquire) == my_gen {
        st.synthesizing.store(false, Ordering::SeqCst);
        let _ = st.finish_if_idle();
    }
}

/// Composite TTS engine preferring an optional [`LocalNeuralTtsEngine`] and falling back
/// transparently to `fallback` (`OsNativeTts` / `AVSpeechSynthesizer`) when absent or failing.
pub struct FallbackTtsEngine {
    primary: Option<Arc<LocalNeuralTtsEngine>>,
    fallback: Arc<dyn TtsEngine>,
    using_primary: AtomicBool,
}

impl FallbackTtsEngine {
    pub fn new(primary: Option<Arc<LocalNeuralTtsEngine>>, fallback: Arc<dyn TtsEngine>) -> Self {
        Self {
            primary,
            fallback,
            using_primary: AtomicBool::new(false),
        }
    }

    pub fn discover_local(
        resolver: &ModelDirResolver,
        app_resources_dir: Option<&Path>,
        fallback: Arc<dyn TtsEngine>,
    ) -> Self {
        let primary = SherpaOnnxNeuralTts::try_load(resolver, app_resources_dir).and_then(|s| {
            open_default_output_sink()
                .ok()
                .map(|sink| Arc::new(LocalNeuralTtsEngine::new(Arc::new(s), sink)))
        });
        Self::new(primary, fallback)
    }

    pub fn has_neural_primary(&self) -> bool {
        self.primary.as_ref().is_some_and(|p| p.is_available())
    }
    pub fn is_using_neural_primary(&self) -> bool {
        self.using_primary.load(Ordering::Acquire)
    }
    fn active(&self) -> &dyn TtsEngine {
        if self.using_primary.load(Ordering::Acquire)
            && let Some(ref p) = self.primary
        {
            return p.as_ref();
        }
        self.fallback.as_ref()
    }
}

impl TtsEngine for FallbackTtsEngine {
    fn is_available(&self) -> bool {
        self.has_neural_primary() || self.fallback.is_available()
    }
    fn speak(&self, text: &str, locale: Option<&str>) -> VoiceResult<()> {
        self.speak_with_options(text, locale, None, None)
    }
    fn speak_with_options(
        &self,
        text: &str,
        locale: Option<&str>,
        rate: Option<f32>,
        voice_name: Option<&str>,
    ) -> VoiceResult<()> {
        if let Some(ref primary) = self.primary
            && primary.is_available()
        {
            let _ = self.fallback.stop();
            self.using_primary.store(true, Ordering::Release);
            match primary.speak_with_options(text, locale, rate, voice_name) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    tracing::warn!(error = %err, "neural TTS failed on first chunk; falling back");
                    self.using_primary.store(false, Ordering::Release);
                    let fb = self
                        .fallback
                        .speak_with_options(text, locale, rate, voice_name);
                    if fb.is_ok()
                        && let Some(mut rx) = self.fallback.subscribe_completion()
                        && let Ok(h) = tokio::runtime::Handle::try_current()
                    {
                        let p = Arc::clone(primary);
                        h.spawn(async move {
                            if rx.changed().await.is_ok() {
                                p.shared
                                    .completion_tx
                                    .send_modify(|n| *n = n.wrapping_add(1));
                            }
                        });
                    }
                    return fb;
                }
            }
        }
        self.using_primary.store(false, Ordering::Release);
        self.fallback
            .speak_with_options(text, locale, rate, voice_name)
    }
    fn is_speaking(&self) -> bool {
        self.active().is_speaking()
    }
    fn pause(&self) -> VoiceResult<bool> {
        self.active().pause()
    }
    fn resume(&self) -> VoiceResult<bool> {
        self.active().resume()
    }
    fn is_paused(&self) -> bool {
        self.active().is_paused()
    }
    fn supports_completion_callbacks(&self) -> bool {
        self.has_neural_primary() || self.fallback.supports_completion_callbacks()
    }
    fn subscribe_completion(&self) -> Option<watch::Receiver<u64>> {
        if let Some(ref p) = self.primary
            && p.is_available()
        {
            return p.subscribe_completion();
        }
        self.fallback.subscribe_completion()
    }
    fn stop(&self) -> VoiceResult<()> {
        self.using_primary.store(false, Ordering::Release);
        if let Some(ref p) = self.primary {
            let _ = p.stop();
        }
        self.fallback.stop()
    }
}

#[cfg(test)]
#[path = "tts_neural/tests.rs"]
mod tests;
