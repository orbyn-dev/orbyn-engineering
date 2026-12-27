//! Order deferred stops before the next utterance on this playback engine.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, ThreadId};

use orbyn_voice::tts::TtsEngine;

#[derive(Default)]
struct Stops {
    pending: bool,
    owner: Option<ThreadId>,
}

/// Wrapper around [`TtsEngine`] that honors runtime `tts_muted` across `VoiceService`,
/// `LiveTalkerController`, and `LocalHybridBackend`, and bumps `tts_generation` on `stop()`.
pub(in crate::plugins::voice) struct MuteAwareTts {
    inner: Arc<dyn TtsEngine>,
    muted: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    stops: Mutex<Stops>,
    settled: Condvar,
}

impl MuteAwareTts {
    pub(in crate::plugins::voice) fn new(
        inner: Arc<dyn TtsEngine>,
        muted: Arc<AtomicBool>,
        generation: Arc<AtomicU64>,
    ) -> Self {
        Self {
            inner,
            muted,
            generation,
            stops: Mutex::default(),
            settled: Condvar::new(),
        }
    }

    // Publish mute and stop together. An immediate unmute must not overtake
    // either operation, even if the blocking pool has not started the stop.
    fn request(&self, mute: Option<bool>) {
        let mut stops = self
            .stops
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(muted) = mute {
            self.muted.store(muted, Ordering::Release);
            if !muted {
                return;
            }
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
        if stops.owner != Some(thread::current().id()) {
            stops.pending = true;
        }
    }

    pub(in crate::plugins::voice) fn schedule(self: &Arc<Self>, mute: Option<bool>) {
        self.request(mute);
        if mute == Some(false) {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let tts = Arc::clone(self);
            handle.spawn_blocking(move || {
                let _ = tts.drain();
            });
        } else {
            let _ = self.drain();
        }
    }

    // Either the queued worker or playback consumes the stop. Never hold a
    // mutex across an engine callback, or wait for our own stop from a callback.
    fn drain(&self) -> orbyn_voice::VoiceResult<bool> {
        let id = thread::current().id();
        loop {
            let mut stops = self
                .stops
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            while let Some(owner) = stops.owner {
                if owner == id {
                    return Ok(false);
                }
                stops = self
                    .settled
                    .wait(stops)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            if !std::mem::take(&mut stops.pending) {
                return Ok(true);
            }
            stops.owner = Some(id);
            drop(stops);
            let _release = ReleaseStop(self);
            self.inner.stop()?;
        }
    }

    fn can_play(&self) -> orbyn_voice::VoiceResult<bool> {
        let generation = self.generation.load(Ordering::Acquire);
        Ok(!self.muted.load(Ordering::Acquire)
            && self.drain()?
            && !self.muted.load(Ordering::Acquire)
            && generation == self.generation.load(Ordering::Acquire))
    }
}

struct ReleaseStop<'a>(&'a MuteAwareTts);

impl Drop for ReleaseStop<'_> {
    fn drop(&mut self) {
        self.0
            .stops
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .owner = None;
        self.0.settled.notify_all();
    }
}

impl TtsEngine for MuteAwareTts {
    fn is_available(&self) -> bool {
        self.inner.is_available()
    }

    fn speak(&self, text: &str, locale: Option<&str>) -> orbyn_voice::VoiceResult<()> {
        if !self.can_play()? {
            return Ok(());
        }
        self.inner.speak(text, locale)
    }

    fn speak_with_options(
        &self,
        text: &str,
        locale: Option<&str>,
        rate: Option<f32>,
        voice_name: Option<&str>,
    ) -> orbyn_voice::VoiceResult<()> {
        if !self.can_play()? {
            return Ok(());
        }
        self.inner
            .speak_with_options(text, locale, rate, voice_name)
    }

    fn playback_started(&self) -> bool {
        !self.muted.load(Ordering::Acquire) && self.inner.playback_started()
    }

    fn is_speaking(&self) -> bool {
        self.inner.is_speaking()
    }

    fn pause(&self) -> orbyn_voice::VoiceResult<bool> {
        self.inner.pause()
    }

    fn resume(&self) -> orbyn_voice::VoiceResult<bool> {
        if !self.can_play()? {
            return Ok(false);
        }
        self.inner.resume()
    }

    fn is_paused(&self) -> bool {
        self.inner.is_paused()
    }

    fn supports_completion_callbacks(&self) -> bool {
        self.inner.supports_completion_callbacks()
    }

    fn subscribe_completion(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        self.inner.subscribe_completion()
    }

    fn stop(&self) -> orbyn_voice::VoiceResult<()> {
        self.request(None);
        self.drain().map(|_| ())
    }
}
