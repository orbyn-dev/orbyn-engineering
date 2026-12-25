use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::watch;

use crate::error::{VoiceError, VoiceResult};

/// Minimum supported TTS speech speed multiplier (`0.75x`).
pub const TTS_RATE_MIN: f32 = 0.75;
/// Maximum supported TTS speech speed multiplier (`1.50x`).
pub const TTS_RATE_MAX: f32 = 1.5;
/// Default TTS speech speed multiplier (`1.0x`).
pub const TTS_RATE_DEFAULT: f32 = 1.0;

/// Safely clamps a user-supplied TTS rate multiplier into `[0.75, 1.50]`.
pub fn clamp_tts_rate(rate: f32) -> f32 {
    if !rate.is_finite() {
        return TTS_RATE_DEFAULT;
    }
    rate.clamp(TTS_RATE_MIN, TTS_RATE_MAX)
}

/// Normalizes an optional locale hint (`"auto"` or blank -> `None`, meaning OS/provider default).
pub fn normalize_locale_hint(locale: Option<&str>) -> Option<&str> {
    locale
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("auto"))
}

/// Pluggable text-to-speech engine for optional spoken assistant replies.
pub trait TtsEngine: Send + Sync {
    /// Returns `true` when the engine is enabled and its underlying platform synthesizer is ready.
    fn is_available(&self) -> bool;

    /// Speaks `text` non-blockingly using an optional BCP-47 `locale` hint.
    fn speak(&self, text: &str, locale: Option<&str>) -> VoiceResult<()>;

    /// Speaks `text` with optional BCP-47 `locale`, clamped speed (`0.75..=1.50`), and `voice_name`.
    fn speak_with_options(
        &self,
        text: &str,
        locale: Option<&str>,
        rate: Option<f32>,
        voice_name: Option<&str>,
    ) -> VoiceResult<()> {
        let _ = (rate, voice_name);
        self.speak(text, locale)
    }

    fn is_speaking(&self) -> bool {
        false
    }
    fn pause(&self) -> VoiceResult<bool> {
        Ok(false)
    }
    fn resume(&self) -> VoiceResult<bool> {
        Ok(false)
    }
    fn is_paused(&self) -> bool {
        false
    }

    /// Returns `true` when [`Self::is_speaking`] reflects exact OS/delegate completion callbacks.
    fn supports_completion_callbacks(&self) -> bool {
        false
    }

    /// Subscribes to utterance completion notifications (incremented on finish or cancel).
    fn subscribe_completion(&self) -> Option<watch::Receiver<u64>> {
        None
    }

    /// Immediately stops any in-progress speech playback.
    fn stop(&self) -> VoiceResult<()>;
}

#[cfg(target_os = "macos")]
mod macos_ffi {
    use std::ffi::{CString, c_char, c_void};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use tokio::sync::watch;

    type OrbynMacosTtsCompletionCallback =
        extern "C" fn(generation: u64, cancelled: bool, ctx: *mut c_void);

    unsafe extern "C" {
        fn orbyn_macos_tts_create() -> *mut c_void;
        fn orbyn_macos_tts_set_completion_callback(
            handle: *mut c_void,
            cb: OrbynMacosTtsCompletionCallback,
            ctx: *mut c_void,
        );
        fn orbyn_macos_tts_speak(
            handle: *mut c_void,
            text_utf8: *const c_char,
            locale_utf8: *const c_char,
            voice_name_utf8: *const c_char,
            rate_multiplier: f32,
        ) -> bool;
        fn orbyn_macos_tts_stop(handle: *mut c_void) -> bool;
        fn orbyn_macos_tts_pause(handle: *mut c_void) -> bool;
        fn orbyn_macos_tts_resume(handle: *mut c_void) -> bool;
        fn orbyn_macos_tts_is_paused(handle: *mut c_void) -> bool;
        fn orbyn_macos_tts_is_speaking(handle: *mut c_void) -> bool;
        fn orbyn_macos_tts_destroy(handle: *mut c_void);
    }

    struct CompletionBridgeCtx {
        speaking: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
        completion_tx: watch::Sender<u64>,
    }

    extern "C" fn tts_completion_callback(_generation: u64, _cancelled: bool, ctx: *mut c_void) {
        if ctx.is_null() {
            return;
        }
        // SAFETY: `orbyn_macos_tts_destroy` waits on `NSCondition` until all in-flight callbacks
        // exit before returning to Rust, so `ctx` stays valid for the full callback duration.
        let bridge = unsafe { &*(ctx as *const CompletionBridgeCtx) };
        bridge.paused.store(false, Ordering::Release);
        bridge.speaking.store(false, Ordering::Release);
        bridge.completion_tx.send_modify(|n| *n = n.wrapping_add(1));
    }

    pub(super) struct MacosTtsHandle {
        ptr: *mut c_void,
        ctx: *mut CompletionBridgeCtx,
    }

    // SAFETY: `OrbynMacosTtsSynthesizer` guards shared state with `NSCondition`, and `OsNativeTts`
    // serializes all handle operations behind a Rust `Mutex`.
    unsafe impl Send for MacosTtsHandle {}

    impl MacosTtsHandle {
        pub(super) fn create(
            speaking: Arc<AtomicBool>,
            paused: Arc<AtomicBool>,
            completion_tx: watch::Sender<u64>,
        ) -> Option<Self> {
            let ptr = unsafe { orbyn_macos_tts_create() };
            if ptr.is_null() {
                return None;
            }
            let ctx = Box::into_raw(Box::new(CompletionBridgeCtx {
                speaking,
                paused,
                completion_tx,
            }));
            unsafe {
                orbyn_macos_tts_set_completion_callback(
                    ptr,
                    tts_completion_callback,
                    ctx as *mut c_void,
                );
            }
            Some(Self { ptr, ctx })
        }

        pub(super) fn speak(
            &self,
            text: &str,
            locale: Option<&str>,
            voice_name: Option<&str>,
            rate: Option<f32>,
        ) -> bool {
            let Ok(text_c) = CString::new(text) else {
                return false;
            };
            let locale_c = super::normalize_locale_hint(locale).and_then(|v| CString::new(v).ok());
            let locale_ptr = locale_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
            let voice_c = voice_name
                .map(str::trim)
                .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("system"))
                .and_then(|v| CString::new(v).ok());
            let voice_ptr = voice_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
            let raw_rate = rate.map(super::clamp_tts_rate).unwrap_or(-1.0);
            unsafe {
                orbyn_macos_tts_speak(self.ptr, text_c.as_ptr(), locale_ptr, voice_ptr, raw_rate)
            }
        }

        pub(super) fn stop(&self) -> bool {
            unsafe { orbyn_macos_tts_stop(self.ptr) }
        }
        pub(super) fn pause(&self) -> bool {
            unsafe { orbyn_macos_tts_pause(self.ptr) }
        }
        pub(super) fn resume(&self) -> bool {
            unsafe { orbyn_macos_tts_resume(self.ptr) }
        }
        pub(super) fn is_paused(&self) -> bool {
            unsafe { orbyn_macos_tts_is_paused(self.ptr) }
        }
        pub(super) fn is_speaking(&self) -> bool {
            unsafe { orbyn_macos_tts_is_speaking(self.ptr) }
        }
    }

    impl Drop for MacosTtsHandle {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                unsafe { orbyn_macos_tts_destroy(self.ptr) };
                self.ptr = std::ptr::null_mut();
            }
            if !self.ctx.is_null() {
                // SAFETY: `orbyn_macos_tts_destroy` waited until `inFlightCallbacks == 0`.
                unsafe {
                    drop(Box::from_raw(self.ctx));
                }
                self.ctx = std::ptr::null_mut();
            }
        }
    }
}

/// OS-native text-to-speech engine.
///
/// Off by default (controlled by `VoiceConfig.tts_replies`, which defaults to `false`).
/// On macOS, uses an in-process `AVSpeechSynthesizer` bridge (`AVFoundation`) with zero
/// subprocess spawning, respecting `locale` and optional speech rate while supporting
/// immediate barge-in cancellation via [`Self::stop`].
pub struct OsNativeTts {
    enabled: bool,
    #[cfg(target_os = "macos")]
    speaking: std::sync::Arc<AtomicBool>,
    #[cfg(target_os = "macos")]
    paused: std::sync::Arc<AtomicBool>,
    #[cfg(target_os = "macos")]
    completion_tx: watch::Sender<u64>,
    #[cfg(target_os = "macos")]
    handle: Mutex<Option<macos_ffi::MacosTtsHandle>>,
}

impl Default for OsNativeTts {
    fn default() -> Self {
        Self::disabled()
    }
}

impl OsNativeTts {
    /// Creates an OS-native TTS engine with the given enabled flag.
    pub fn new(enabled: bool) -> Self {
        #[cfg(target_os = "macos")]
        let (completion_tx, _) = watch::channel(0_u64);
        Self {
            enabled,
            #[cfg(target_os = "macos")]
            speaking: std::sync::Arc::new(AtomicBool::new(false)),
            #[cfg(target_os = "macos")]
            paused: std::sync::Arc::new(AtomicBool::new(false)),
            #[cfg(target_os = "macos")]
            completion_tx,
            #[cfg(target_os = "macos")]
            handle: Mutex::new(None),
        }
    }

    /// Creates a disabled OS-native TTS engine (the default configuration).
    pub fn disabled() -> Self {
        Self::new(false)
    }

    /// Returns whether spoken TTS replies are enabled.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Speaks `text` non-blockingly using an optional BCP-47 `locale` hint and clamped speed
    /// multiplier (`0.75..=1.50`, `None` uses the OS default speech rate).
    pub fn speak_with_rate(
        &self,
        text: &str,
        locale: Option<&str>,
        rate: Option<f32>,
    ) -> VoiceResult<()> {
        self.speak_with_options(text, locale, rate, None)
    }
}

impl TtsEngine for OsNativeTts {
    fn is_available(&self) -> bool {
        self.enabled && cfg!(any(target_os = "macos", windows))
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
        if !self.enabled {
            return Ok(());
        }
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            let mut guard = self
                .handle
                .lock()
                .map_err(|_| VoiceError::Tts("TTS state lock poisoned".to_string()))?;
            if guard.is_none() {
                let created = macos_ffi::MacosTtsHandle::create(
                    std::sync::Arc::clone(&self.speaking),
                    std::sync::Arc::clone(&self.paused),
                    self.completion_tx.clone(),
                )
                .ok_or_else(|| VoiceError::RuntimeUnavailable {
                    engine: "os_native_tts".to_string(),
                    detail: "AVSpeechSynthesizer could not be initialized".to_string(),
                })?;
                *guard = Some(created);
            }
            let handle = guard
                .as_ref()
                .ok_or_else(|| VoiceError::Tts("TTS synthesizer unavailable".to_string()))?;
            self.paused.store(false, Ordering::Release);
            self.speaking.store(true, Ordering::Release);
            if !handle.speak(trimmed, locale, voice_name, rate) {
                self.speaking.store(false, Ordering::Release);
                return Err(VoiceError::Tts(
                    "AVSpeechSynthesizer rejected utterance".to_string(),
                ));
            }
            Ok(())
        }
        #[cfg(windows)]
        {
            let _ = (locale, rate, voice_name);
            Err(VoiceError::RuntimeUnavailable {
                engine: "os_native_tts".to_string(),
                detail: "Windows SpeechSynthesis WinRT bridge is not yet enabled in this build"
                    .to_string(),
            })
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            let _ = (locale, rate, voice_name);
            Err(VoiceError::UnsupportedPlatform(format!(
                "OS-native TTS is not supported on '{}'",
                std::env::consts::OS
            )))
        }
    }

    fn is_speaking(&self) -> bool {
        #[cfg(target_os = "macos")]
        if self.speaking.load(Ordering::Acquire)
            && let Ok(guard) = self.handle.lock()
            && let Some(handle) = guard.as_ref()
        {
            let active = handle.is_speaking();
            if !active {
                self.paused.store(false, Ordering::Release);
                self.speaking.store(false, Ordering::Release);
            }
            return active;
        }
        false
    }

    fn pause(&self) -> VoiceResult<bool> {
        #[cfg(target_os = "macos")]
        if self.enabled && self.speaking.load(Ordering::Acquire) {
            let g = self
                .handle
                .lock()
                .map_err(|_| VoiceError::Tts("TTS lock poisoned".into()))?;
            let ok = g.as_ref().is_some_and(macos_ffi::MacosTtsHandle::pause);
            if ok && self.speaking.load(Ordering::Acquire) {
                self.paused.store(true, Ordering::Release);
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn resume(&self) -> VoiceResult<bool> {
        #[cfg(target_os = "macos")]
        if self.enabled && self.paused.load(Ordering::Acquire) {
            let g = self
                .handle
                .lock()
                .map_err(|_| VoiceError::Tts("TTS lock poisoned".into()))?;
            let ok = g.as_ref().is_some_and(macos_ffi::MacosTtsHandle::resume);
            self.paused.store(false, Ordering::Release);
            return Ok(ok);
        }
        Ok(false)
    }
    fn is_paused(&self) -> bool {
        #[cfg(target_os = "macos")]
        if self.paused.load(Ordering::Acquire)
            && let Ok(g) = self.handle.lock()
            && let Some(h) = g.as_ref()
        {
            let p = h.is_paused();
            if !p {
                self.paused.store(false, Ordering::Release);
            }
            return p;
        }
        false
    }
    fn supports_completion_callbacks(&self) -> bool {
        cfg!(target_os = "macos")
    }
    fn subscribe_completion(&self) -> Option<watch::Receiver<u64>> {
        #[cfg(target_os = "macos")]
        return Some(self.completion_tx.subscribe());
        #[cfg(not(target_os = "macos"))]
        None
    }
    fn stop(&self) -> VoiceResult<()> {
        #[cfg(target_os = "macos")]
        {
            self.paused.store(false, Ordering::Release);
            self.speaking.store(false, Ordering::Release);
            let guard = self
                .handle
                .lock()
                .map_err(|_| VoiceError::Tts("TTS lock poisoned".into()))?;
            if let Some(handle) = guard.as_ref() {
                let _ = handle.stop();
            }
        }
        Ok(())
    }
}

impl Drop for OsNativeTts {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Recorded utterance call on [`FakeTtsEngine`].
#[derive(Debug, Clone, PartialEq)]
pub struct FakeTtsUtterance {
    pub text: String,
    pub locale: Option<String>,
    pub rate: Option<f32>,
    pub voice_name: Option<String>,
}

#[derive(Debug, Default)]
struct FakeTtsState {
    utterances: Vec<FakeTtsUtterance>,
    stop_count: usize,
    pause_count: usize,
    resume_count: usize,
}

#[derive(Debug)]
pub struct FakeTtsEngine {
    state: Mutex<FakeTtsState>,
    speaking: AtomicBool,
    paused: AtomicBool,
    completion_tx: watch::Sender<u64>,
}

impl Default for FakeTtsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeTtsEngine {
    pub fn new() -> Self {
        let (completion_tx, _) = watch::channel(0_u64);
        Self {
            state: Mutex::new(FakeTtsState::default()),
            speaking: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            completion_tx,
        }
    }
    fn lock_state(&self) -> VoiceResult<std::sync::MutexGuard<'_, FakeTtsState>> {
        self.state
            .lock()
            .map_err(|_| VoiceError::Tts("fake tts lock poisoned".into()))
    }
    pub fn finish_speaking(&self) {
        self.paused.store(false, Ordering::Release);
        self.speaking.store(false, Ordering::Release);
        self.completion_tx.send_modify(|n| *n = n.wrapping_add(1));
    }
    pub fn spoken_texts(&self) -> Vec<String> {
        self.detailed_utterances()
            .into_iter()
            .map(|u| u.text)
            .collect()
    }
    pub fn spoken_utterances(&self) -> Vec<(String, Option<String>)> {
        self.detailed_utterances()
            .into_iter()
            .map(|u| (u.text, u.locale))
            .collect()
    }
    pub fn detailed_utterances(&self) -> Vec<FakeTtsUtterance> {
        self.state.lock().expect("fake tts").utterances.clone()
    }
    pub fn stop_count(&self) -> usize {
        self.state.lock().expect("fake tts").stop_count
    }
    pub fn pause_count(&self) -> usize {
        self.state.lock().expect("fake tts").pause_count
    }
    pub fn resume_count(&self) -> usize {
        self.state.lock().expect("fake tts").resume_count
    }
}

impl TtsEngine for FakeTtsEngine {
    fn is_available(&self) -> bool {
        true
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
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        self.lock_state()?.utterances.push(FakeTtsUtterance {
            text: trimmed.to_string(),
            locale: normalize_locale_hint(locale).map(str::to_string),
            rate: rate.map(clamp_tts_rate),
            voice_name: voice_name
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string),
        });
        self.paused.store(false, Ordering::Release);
        self.speaking.store(true, Ordering::Release);
        Ok(())
    }
    fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::Acquire)
    }
    fn pause(&self) -> VoiceResult<bool> {
        if self.speaking.load(Ordering::Acquire) && !self.paused.swap(true, Ordering::AcqRel) {
            self.lock_state()?.pause_count += 1;
            return Ok(true);
        }
        Ok(false)
    }
    fn resume(&self) -> VoiceResult<bool> {
        if !self.speaking.load(Ordering::Acquire) {
            self.paused.store(false, Ordering::Release);
            return Ok(false);
        }
        if self.paused.swap(false, Ordering::AcqRel) {
            self.lock_state()?.resume_count += 1;
            return Ok(true);
        }
        Ok(false)
    }
    fn is_paused(&self) -> bool {
        self.speaking.load(Ordering::Acquire) && self.paused.load(Ordering::Acquire)
    }
    fn supports_completion_callbacks(&self) -> bool {
        true
    }
    fn subscribe_completion(&self) -> Option<watch::Receiver<u64>> {
        Some(self.completion_tx.subscribe())
    }
    fn stop(&self) -> VoiceResult<()> {
        self.lock_state()?.stop_count += 1;
        self.paused.store(false, Ordering::Release);
        if self.speaking.swap(false, Ordering::AcqRel) {
            self.completion_tx.send_modify(|n| *n = n.wrapping_add(1));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tts_tests.rs"]
mod tests;
