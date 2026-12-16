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

/// OS-native text-to-speech engine.
///
/// Off by default (controlled by `VoiceConfig.tts_replies`, which defaults to `false`).
/// On macOS, spawns `/usr/bin/say` non-blockingly with environment scrubbing routed
/// through `orbyn_host::child_env::for_tool`, keeping a handle so [`Self::stop`] or
/// [`Drop`] cancels active playback cleanly.
pub struct OsNativeTts {
    enabled: bool,
    #[cfg(target_os = "macos")]
    active_child: Mutex<Option<std::process::Child>>,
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
            active_child: Mutex::new(None),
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

    #[cfg(target_os = "macos")]
    fn say_binary_exists() -> bool {
        std::path::Path::new("/usr/bin/say").is_file()
    }
}

impl TtsEngine for OsNativeTts {
    fn is_available(&self) -> bool {
        if !self.enabled {
            return false;
        }
        #[cfg(target_os = "macos")]
        {
            Self::say_binary_exists()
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
        if !self.enabled {
            return Ok(());
        }
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }

        #[cfg(target_os = "macos")]
        {
            use std::process::{Command, Stdio};

            if !Self::say_binary_exists() {
                return Err(VoiceError::RuntimeUnavailable {
                    engine: "os_native_tts".to_string(),
                    detail: "/usr/bin/say was not found".to_string(),
                });
            }

            let mut guard = self
                .active_child
                .lock()
                .map_err(|_| VoiceError::Tts("TTS state lock poisoned".to_string()))?;

            // Cancel and reap any previous utterance while holding the lock so concurrent
            // speak()/stop() calls cannot leak or orphan a child process.
            if let Some(mut previous) = guard.take() {
                let _ = previous.kill();
                let _ = previous.wait();
            }

            let _ = locale;
            let mut command = Command::new("/usr/bin/say");
            orbyn_host::child_env::for_tool(&mut command);
            command
                .arg("--")
                .arg(trimmed)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());

            let child = command
                .spawn()
                .map_err(|err| VoiceError::Tts(format!("failed to spawn /usr/bin/say: {err}")))?;

            *guard = Some(child);
            Ok(())
        }

        #[cfg(windows)]
        {
            let _ = locale;
            Err(VoiceError::RuntimeUnavailable {
                engine: "os_native_tts".to_string(),
                detail: "Windows SpeechSynthesis WinRT bridge is not yet enabled in this build"
                    .to_string(),
            })
        }

        #[cfg(not(any(target_os = "macos", windows)))]
        {
            let _ = locale;
            Err(VoiceError::UnsupportedPlatform(format!(
                "OS-native TTS is not supported on '{}'",
                std::env::consts::OS
            )))
        }
    }

    fn stop(&self) -> VoiceResult<()> {
        #[cfg(target_os = "macos")]
        {
            let mut guard = self
                .active_child
                .lock()
                .map_err(|_| VoiceError::Tts("TTS state lock poisoned".to_string()))?;
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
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
        tts.stop().expect("stop on disabled TTS should succeed");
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
