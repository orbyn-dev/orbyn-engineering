use std::sync::Mutex;

use crate::error::{VoiceError, VoiceResult};

/// Pluggable text-to-speech engine for optional spoken assistant replies.
pub trait TtsEngine: Send + Sync {
    /// Returns `true` when the engine is enabled and its underlying platform synthesizer is ready.
    fn is_available(&self) -> bool;

    /// Speaks `text` non-blockingly using an optional BCP-47 `locale` hint.
    fn speak(&self, text: &str, locale: Option<&str>) -> VoiceResult<()>;

    /// Immediately stops any in-progress speech playback.
    fn stop(&self) -> VoiceResult<()>;
}

#[cfg(target_os = "macos")]
mod macos_ffi {
    use std::ffi::{CString, c_char, c_void};

    unsafe extern "C" {
        fn orbyn_macos_tts_create() -> *mut c_void;
        fn orbyn_macos_tts_speak(
            handle: *mut c_void,
            text_utf8: *const c_char,
            locale_utf8: *const c_char,
            rate: f32,
        ) -> bool;
        fn orbyn_macos_tts_stop(handle: *mut c_void) -> bool;
        fn orbyn_macos_tts_destroy(handle: *mut c_void);
    }

    pub(super) struct MacosTtsHandle(*mut c_void);

    // SAFETY: The Objective-C `OrbynMacosTtsSynthesizer` guards all `AVSpeechSynthesizer` calls
    // with an internal `NSLock`, and `OsNativeTts` serializes access behind a Rust `Mutex`.
    unsafe impl Send for MacosTtsHandle {}

    impl MacosTtsHandle {
        pub(super) fn create() -> Option<Self> {
            // SAFETY: `orbyn_macos_tts_create` returns an owned Objective-C handle or null.
            let ptr = unsafe { orbyn_macos_tts_create() };
            if ptr.is_null() { None } else { Some(Self(ptr)) }
        }

        pub(super) fn speak(&self, text: &str, locale: Option<&str>, rate: Option<f32>) -> bool {
            let Ok(text_c) = CString::new(text) else {
                return false;
            };
            let locale_c = locale
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .and_then(|v| CString::new(v).ok());
            let locale_ptr = locale_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
            let raw_rate = rate.unwrap_or(-1.0);
            // SAFETY: `self.0` is a valid live handle, and both C strings live across the call.
            unsafe { orbyn_macos_tts_speak(self.0, text_c.as_ptr(), locale_ptr, raw_rate) }
        }

        pub(super) fn stop(&self) -> bool {
            // SAFETY: `self.0` is a valid live handle.
            unsafe { orbyn_macos_tts_stop(self.0) }
        }
    }

    impl Drop for MacosTtsHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was returned by `orbyn_macos_tts_create` and is destroyed once.
                unsafe { orbyn_macos_tts_destroy(self.0) };
                self.0 = std::ptr::null_mut();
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
        Self {
            enabled,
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

    /// Speaks `text` non-blockingly using an optional BCP-47 `locale` hint and optional
    /// `AVSpeechUtterance` speech `rate` (`None` uses the OS default speech rate).
    pub fn speak_with_rate(
        &self,
        text: &str,
        locale: Option<&str>,
        rate: Option<f32>,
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
                let created = macos_ffi::MacosTtsHandle::create().ok_or_else(|| {
                    VoiceError::RuntimeUnavailable {
                        engine: "os_native_tts".to_string(),
                        detail: "AVSpeechSynthesizer could not be initialized".to_string(),
                    }
                })?;
                *guard = Some(created);
            }
            let handle = guard
                .as_ref()
                .ok_or_else(|| VoiceError::Tts("TTS synthesizer unavailable".to_string()))?;
            if !handle.speak(trimmed, locale, rate) {
                return Err(VoiceError::Tts(
                    "AVSpeechSynthesizer rejected utterance".to_string(),
                ));
            }
            Ok(())
        }

        #[cfg(windows)]
        {
            let _ = (locale, rate);
            Err(VoiceError::RuntimeUnavailable {
                engine: "os_native_tts".to_string(),
                detail: "Windows SpeechSynthesis WinRT bridge is not yet enabled in this build"
                    .to_string(),
            })
        }

        #[cfg(not(any(target_os = "macos", windows)))]
        {
            let _ = (locale, rate);
            Err(VoiceError::UnsupportedPlatform(format!(
                "OS-native TTS is not supported on '{}'",
                std::env::consts::OS
            )))
        }
    }
}

impl TtsEngine for OsNativeTts {
    fn is_available(&self) -> bool {
        if !self.enabled {
            return false;
        }
        #[cfg(target_os = "macos")]
        {
            true
        }
        #[cfg(windows)]
        {
            true
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            false
        }
    }

    fn speak(&self, text: &str, locale: Option<&str>) -> VoiceResult<()> {
        self.speak_with_rate(text, locale, None)
    }

    fn stop(&self) -> VoiceResult<()> {
        #[cfg(target_os = "macos")]
        {
            let guard = self
                .handle
                .lock()
                .map_err(|_| VoiceError::Tts("TTS state lock poisoned".to_string()))?;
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

#[derive(Debug, Default)]
struct FakeTtsState {
    utterances: Vec<(String, Option<String>)>,
    stop_count: usize,
}

/// Thread-safe in-memory TTS engine that records spoken utterances and stop calls for tests.
#[derive(Debug, Default)]
pub struct FakeTtsEngine {
    state: Mutex<FakeTtsState>,
}

impl FakeTtsEngine {
    /// Creates a new fake TTS engine.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns all spoken text strings recorded so far.
    pub fn spoken_texts(&self) -> Vec<String> {
        let guard = self.state.lock().expect("fake tts lock");
        guard
            .utterances
            .iter()
            .map(|(text, _)| text.clone())
            .collect()
    }

    /// Returns all recorded `(text, locale)` pairs.
    pub fn spoken_utterances(&self) -> Vec<(String, Option<String>)> {
        let guard = self.state.lock().expect("fake tts lock");
        guard.utterances.clone()
    }

    /// Returns the number of times [`TtsEngine::stop`] was called.
    pub fn stop_count(&self) -> usize {
        let guard = self.state.lock().expect("fake tts lock");
        guard.stop_count
    }
}

impl TtsEngine for FakeTtsEngine {
    fn is_available(&self) -> bool {
        true
    }

    fn speak(&self, text: &str, locale: Option<&str>) -> VoiceResult<()> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let mut guard = self
            .state
            .lock()
            .map_err(|_| VoiceError::Tts("fake tts lock poisoned".to_string()))?;
        guard
            .utterances
            .push((trimmed.to_string(), locale.map(str::to_string)));
        Ok(())
    }

    fn stop(&self) -> VoiceResult<()> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| VoiceError::Tts("fake tts lock poisoned".to_string()))?;
        guard.stop_count += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_native_tts_is_disabled_by_default() {
        let tts = OsNativeTts::default();
        assert!(!tts.is_enabled());
        assert!(!tts.is_available());
        tts.speak("hello world", Some("en-US"))
            .expect("disabled TTS should be a no-op");
        tts.speak_with_rate("hello world", Some("en-US"), Some(0.5))
            .expect("disabled TTS with rate should be a no-op");
        tts.stop().expect("stop on disabled TTS should succeed");
    }

    #[test]
    fn os_native_tts_enabled_handles_empty_text_and_stop() {
        let tts = OsNativeTts::new(true);
        assert!(tts.is_enabled());
        #[cfg(target_os = "macos")]
        assert!(tts.is_available());
        tts.speak("   ", Some("en-US"))
            .expect("whitespace text should be ignored");
        tts.stop().expect("stop without active speech succeeds");
    }

    #[test]
    fn fake_tts_records_utterances_and_stops() {
        let tts = FakeTtsEngine::new();
        assert!(tts.is_available());
        tts.speak("   ", None).expect("whitespace ignored");
        tts.speak("Build succeeded", Some("en-US"))
            .expect("speak 1");
        tts.speak("Tests passed", None).expect("speak 2");
        tts.stop().expect("stop 1");
        tts.stop().expect("stop 2");

        assert_eq!(tts.spoken_texts(), vec!["Build succeeded", "Tests passed"]);
        assert_eq!(
            tts.spoken_utterances(),
            vec![
                ("Build succeeded".to_string(), Some("en-US".to_string())),
                ("Tests passed".to_string(), None),
            ]
        );
        assert_eq!(tts.stop_count(), 2);
    }
}
