//! Optional local neural streaming TTS engine with chunked 24 kHz PCM playback,
//! pause/resume, instant barge-in flush, and automatic OS-native fallback.

pub mod sherpa_ffi;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, mpsc};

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

type Hook = Arc<dyn Fn() + Send + Sync>;
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
fn bump(tx: &watch::Sender<u64>) {
    tx.send_modify(|n| *n = n.wrapping_add(1));
}

/// Wait-free signal woken from the CoreAudio RT callback; owns zero sink/Tokio handles.
#[derive(Default)]
struct DrainSignal(AtomicBool, AtomicBool, OnceLock<std::thread::Thread>);
impl DrainSignal {
    fn wake(&self) {
        self.0.store(true, Ordering::Release);
        if let Some(t) = self.2.get() {
            t.unpark();
        }
    }
}

/// Decoupled completion state (never owns `Arc<dyn AudioOutputSink>`).
struct CompletionState {
    speaking: AtomicBool,
    synthesizing: AtomicBool,
    paused: AtomicBool,
    tx: watch::Sender<u64>,
    hook: Mutex<Option<Hook>>,
}
impl CompletionState {
    fn finish_if_idle(&self, playing: bool) -> bool {
        let on = self.synthesizing.load(Ordering::SeqCst)
            || (self.speaking.load(Ordering::SeqCst) && playing);
        if !on && self.speaking.swap(false, Ordering::AcqRel) {
            self.paused.store(false, Ordering::Release);
            bump(&self.tx);
            if let Some(cb) = lock(&self.hook).clone() {
                cb();
            }
        }
        on
    }
    fn clear(&self, spk: bool) {
        self.synthesizing.store(false, Ordering::SeqCst);
        self.paused.store(false, Ordering::Release);
        if spk {
            self.speaking.store(false, Ordering::Release);
        }
    }
}

struct SharedState {
    sink: Arc<dyn AudioOutputSink>,
    comp: Arc<CompletionState>,
    gen_id: AtomicU64,
    gate: (Mutex<(bool, u64)>, Condvar),
    write_lock: Mutex<()>,
}
impl SharedState {
    fn can_continue(&self, id: u64) -> bool {
        if self.gen_id.load(Ordering::Acquire) != id {
            return false;
        }
        let mut g = lock(&self.gate.0);
        while g.0 && g.1 == id {
            g = self.gate.1.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        g.1 == id
    }
    fn set_gate(&self, paused: bool, next_id: Option<u64>, wake: bool) {
        let mut g = lock(&self.gate.0);
        g.0 = paused;
        if let Some(id) = next_id {
            g.1 = id;
        }
        drop(g);
        if wake {
            self.gate.1.notify_all();
        }
    }
}

/// Streaming local neural [`TtsEngine`] piping resampled 24 kHz PCM16 chunks into an
/// [`AudioOutputSink`] with exact speaking-state synchronization for hardware AEC.
pub struct LocalNeuralTtsEngine {
    synth: Arc<dyn NeuralTtsSynthesizer>,
    st: Arc<SharedState>,
    sig: Arc<DrainSignal>,
    notifier: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl LocalNeuralTtsEngine {
    pub fn new(synth: Arc<dyn NeuralTtsSynthesizer>, sink: Arc<dyn AudioOutputSink>) -> Self {
        let (f, tx, hook) = (
            || AtomicBool::new(false),
            watch::channel(0_u64).0,
            Mutex::new(None),
        );
        let comp = Arc::new(CompletionState {
            speaking: f(),
            synthesizing: f(),
            paused: f(),
            tx,
            hook,
        });
        let gate = (Mutex::new((false, 0)), Condvar::new());
        let st = Arc::new(SharedState {
            sink: sink.clone(),
            comp: comp.clone(),
            gen_id: AtomicU64::new(0),
            gate,
            write_lock: Mutex::new(()),
        });
        let sig = Arc::new(DrainSignal::default());
        let (s, wc, ws) = (sig.clone(), Arc::downgrade(&comp), Arc::downgrade(&sink));
        let h = std::thread::Builder::new()
            .name("orbyn-tts-drain".into())
            .spawn(move || {
                while !s.1.load(Ordering::Acquire) {
                    if !s.0.swap(false, Ordering::AcqRel) {
                        std::thread::park();
                    } else if let Some(c) = wc.upgrade() {
                        c.finish_if_idle(ws.upgrade().is_some_and(|k| k.is_playing()));
                    }
                }
            })
            .ok();
        if let Some(ref jh) = h {
            let _ = sig.2.set(jh.thread().clone());
        }
        let rt_sig = sig.clone();
        sink.register_drain_waker(Arc::new(move || rt_sig.wake()));
        Self {
            synth,
            st,
            sig,
            notifier: Mutex::new(h),
        }
    }
    pub(crate) fn set_completion_hook(&self, hook: Hook) {
        *lock(&self.st.comp.hook) = Some(hook);
    }
}

impl Drop for LocalNeuralTtsEngine {
    fn drop(&mut self) {
        let _ = self.stop();
        self.sig.1.store(true, Ordering::Release);
        self.sig.wake();
        if let Some(h) = lock(&self.notifier).take() {
            let _ = h.join();
        }
    }
}

impl TtsEngine for LocalNeuralTtsEngine {
    fn is_available(&self) -> bool {
        self.synth.is_available()
    }
    fn speak(&self, text: &str, locale: Option<&str>) -> VoiceResult<()> {
        self.speak_with_options(text, locale, None, None)
    }
    fn speak_with_options(
        &self,
        text: &str,
        _: Option<&str>,
        rate: Option<f32>,
        voice_name: Option<&str>,
    ) -> VoiceResult<()> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        if !self.synth.is_available() {
            return Err(VoiceError::RuntimeUnavailable {
                engine: "local_neural_tts".into(),
                detail: "local neural TTS synthesizer is unavailable".into(),
            });
        }
        let speed = rate.map(clamp_tts_rate).unwrap_or(TTS_RATE_DEFAULT);
        let id = self.st.gen_id.fetch_add(1, Ordering::AcqRel) + 1;
        self.st.set_gate(false, Some(id), true);
        self.st.comp.paused.store(false, Ordering::Release);
        self.st.comp.synthesizing.store(true, Ordering::SeqCst);
        self.st.comp.speaking.store(true, Ordering::SeqCst);
        let _w = lock(&self.st.write_lock);
        self.st.sink.clear();
        drop(_w);
        let (tx, rx) = mpsc::sync_channel::<VoiceResult<()>>(1);
        let (synth, st, owned) = (self.synth.clone(), self.st.clone(), trimmed.to_owned());
        let voice = voice_name
            .map(str::trim)
            .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("system"))
            .map(str::to_owned);
        std::thread::Builder::new()
            .name("orbyn-neural-tts".into())
            .spawn(move || run_worker(synth, st, id, owned, voice, speed, tx))
            .map_err(|e| {
                self.st.comp.clear(true);
                VoiceError::Tts(format!("spawn neural TTS failed: {e}"))
            })?;
        let e = || VoiceError::Tts("neural TTS worker exited".into());
        rx.recv().unwrap_or_else(|_| Err(e()))
    }
    fn playback_started(&self) -> bool {
        self.st.sink.playback_started() && !self.st.comp.paused.load(Ordering::Acquire)
    }
    fn is_speaking(&self) -> bool {
        self.st.comp.finish_if_idle(self.st.sink.is_playing())
    }
    fn pause(&self) -> VoiceResult<bool> {
        if !self.is_speaking() || self.st.comp.paused.swap(true, Ordering::AcqRel) {
            return Ok(false);
        }
        self.st.set_gate(true, None, false);
        let _ = self.st.sink.pause();
        Ok(true)
    }
    fn resume(&self) -> VoiceResult<bool> {
        let ok = self.is_speaking() & self.st.comp.paused.swap(false, Ordering::AcqRel);
        self.st.set_gate(false, None, true);
        if ok {
            let _ = self.st.sink.resume();
        }
        Ok(ok)
    }
    fn is_paused(&self) -> bool {
        self.is_speaking() && self.st.comp.paused.load(Ordering::Acquire)
    }
    fn supports_completion_callbacks(&self) -> bool {
        true
    }
    fn subscribe_completion(&self) -> Option<watch::Receiver<u64>> {
        Some(self.st.comp.tx.subscribe())
    }
    fn stop(&self) -> VoiceResult<()> {
        let next = self.st.gen_id.fetch_add(1, Ordering::AcqRel) + 1;
        self.st.comp.clear(false);
        self.st.set_gate(false, Some(next), true);
        {
            let _w = lock(&self.st.write_lock);
            self.st.sink.clear();
        }
        if self.st.comp.speaking.swap(false, Ordering::AcqRel) {
            bump(&self.st.comp.tx);
            if let Some(cb) = lock(&self.st.comp.hook).clone() {
                cb();
            }
        }
        Ok(())
    }
}

struct WorkerGuard(Arc<SharedState>, u64);
impl Drop for WorkerGuard {
    fn drop(&mut self) {
        if self.0.gen_id.load(Ordering::Acquire) == self.1 {
            self.0.comp.synthesizing.store(false, Ordering::SeqCst);
            self.0.comp.finish_if_idle(self.0.sink.is_playing());
        }
    }
}

fn run_worker(
    synth: Arc<dyn NeuralTtsSynthesizer>,
    st: Arc<SharedState>,
    id: u64,
    text: String,
    voice: Option<String>,
    speed: f32,
    first_tx: mpsc::SyncSender<VoiceResult<()>>,
) {
    let _guard = WorkerGuard(Arc::clone(&st), id);
    let (mut first_sent, mut write_err) = (false, None);
    let res = synth.synthesize_chunks(&text, voice.as_deref(), speed, &mut |samples, sr| {
        if !st.can_continue(id) {
            return false;
        }
        let hz = if sr == 0 { PLAYBACK_SAMPLE_RATE_HZ } else { sr };
        let resampled = resample_mono(samples, hz, PLAYBACK_SAMPLE_RATE_HZ);
        for s in resampled.chunks(NEURAL_TTS_CHUNK_SAMPLES_24K) {
            if !st.can_continue(id) {
                return false;
            }
            let w_res = {
                let _w = lock(&st.write_lock);
                if st.gen_id.load(Ordering::Acquire) != id {
                    return false;
                }
                st.sink.write_pcm16_24k(&f32_to_pcm16_le(s))
            };
            if let Err(e) = w_res {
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
            if st.gen_id.load(Ordering::Acquire) == id {
                st.comp.clear(true);
            }
            let _ = first_tx.send(Err(err));
        } else {
            tracing::warn!(error = %err, "local neural TTS interrupted mid-utterance");
        }
    } else if !first_sent {
        let _ = first_tx.send(Ok(()));
    }
}

enum LazyPrimary {
    Pending(ModelDirResolver, Option<PathBuf>),
    Loaded(Option<Arc<LocalNeuralTtsEngine>>),
}

/// Composite TTS engine preferring an optional [`LocalNeuralTtsEngine`] (lazily initialized on
/// first speech when discovered on disk) and falling back transparently to `fallback`.
pub struct FallbackTtsEngine {
    primary: Mutex<LazyPrimary>,
    fallback: Arc<dyn TtsEngine>,
    using_primary: AtomicBool,
    comp_tx: Arc<watch::Sender<u64>>,
    fb_rx: Mutex<Option<watch::Receiver<u64>>>,
}

impl FallbackTtsEngine {
    fn build(state: LazyPrimary, fallback: Arc<dyn TtsEngine>) -> Self {
        let comp_tx = Arc::new(watch::channel(0_u64).0);
        if let LazyPrimary::Loaded(Some(ref p)) = state {
            let ct = comp_tx.clone();
            p.set_completion_hook(Arc::new(move || bump(&ct)));
        }
        let using_primary = AtomicBool::new(false);
        let (primary, fb_rx) = (Mutex::new(state), Mutex::new(None));
        Self {
            primary,
            fallback,
            using_primary,
            comp_tx,
            fb_rx,
        }
    }
    pub fn new(primary: Option<Arc<LocalNeuralTtsEngine>>, fallback: Arc<dyn TtsEngine>) -> Self {
        Self::build(LazyPrimary::Loaded(primary), fallback)
    }
    pub fn discover_local(
        resolver: &ModelDirResolver,
        res_dir: Option<&Path>,
        fallback: Arc<dyn TtsEngine>,
    ) -> Self {
        let st = NeuralTtsPackPaths::discover(resolver).map_or(LazyPrimary::Loaded(None), |_| {
            LazyPrimary::Pending(resolver.clone(), res_dir.map(Path::to_path_buf))
        });
        Self::build(st, fallback)
    }
    fn primary_opt(&self, init: bool) -> Option<Arc<LocalNeuralTtsEngine>> {
        let mut g = lock(&self.primary);
        match &*g {
            LazyPrimary::Loaded(p) => p.clone(),
            LazyPrimary::Pending(..) if !init => None,
            LazyPrimary::Pending(res, dir) => {
                let eng = SherpaOnnxNeuralTts::try_load(res, dir.as_deref()).and_then(|s| {
                    let e = Arc::new(LocalNeuralTtsEngine::new(
                        Arc::new(s),
                        open_default_output_sink().ok()?,
                    ));
                    let ct = Arc::clone(&self.comp_tx);
                    e.set_completion_hook(Arc::new(move || bump(&ct)));
                    Some(e)
                });
                *g = LazyPrimary::Loaded(eng.clone());
                eng
            }
        }
    }
    pub fn has_neural_primary(&self) -> bool {
        match &*lock(&self.primary) {
            LazyPrimary::Pending(..) => true,
            LazyPrimary::Loaded(Some(p)) => p.is_available(),
            LazyPrimary::Loaded(None) => false,
        }
    }
    pub fn is_using_neural_primary(&self) -> bool {
        self.using_primary.load(Ordering::Acquire)
    }
    fn active(&self) -> Arc<dyn TtsEngine> {
        if self.using_primary.load(Ordering::Acquire)
            && let Some(p) = self.primary_opt(false)
        {
            return p;
        }
        self.fallback.clone()
    }
    fn poll_fb(&self) {
        let mut s = lock(&self.fb_rx);
        if let Some(rx) = s.as_mut()
            && rx.has_changed().unwrap_or(false)
        {
            let _ = rx.borrow_and_update();
            *s = None;
            drop(s);
            bump(&self.comp_tx);
        }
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
        voice: Option<&str>,
    ) -> VoiceResult<()> {
        if let Some(p) = self.primary_opt(true)
            && p.is_available()
        {
            let _ = self.fallback.stop();
            *lock(&self.fb_rx) = None;
            self.using_primary.store(true, Ordering::Release);
            match p.speak_with_options(text, locale, rate, voice) {
                Ok(()) => return Ok(()),
                Err(e) => tracing::warn!(error = %e, "neural TTS failed; falling back"),
            }
        }
        self.using_primary.store(false, Ordering::Release);
        let fb_rx = self.fallback.subscribe_completion();
        let res = self.fallback.speak_with_options(text, locale, rate, voice);
        if res.is_ok()
            && let Some(mut rx) = fb_rx
        {
            if let Ok(h) = tokio::runtime::Handle::try_current() {
                let tx = self.comp_tx.clone();
                h.spawn(async move {
                    if rx.changed().await.is_ok() {
                        bump(&tx);
                    }
                });
            } else {
                *lock(&self.fb_rx) = Some(rx);
            }
        }
        res
    }
    fn playback_started(&self) -> bool {
        self.active().playback_started()
    }
    fn is_speaking(&self) -> bool {
        if !self.using_primary.load(Ordering::Acquire) {
            self.poll_fb();
        }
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
        self.supports_completion_callbacks()
            .then(|| self.comp_tx.subscribe())
    }
    fn stop(&self) -> VoiceResult<()> {
        let was_fb = !self.using_primary.swap(false, Ordering::AcqRel);
        if let Some(p) = self.primary_opt(false) {
            let _ = p.stop();
        }
        let res = self.fallback.stop();
        if was_fb {
            self.poll_fb();
        }
        res
    }
}

#[cfg(test)]
#[path = "tts_neural/tests.rs"]
mod tests;
