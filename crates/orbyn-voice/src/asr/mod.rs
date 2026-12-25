pub mod macos_speech_analyzer;
pub mod os_native;
#[cfg(target_os = "macos")]
mod os_native_macos;
pub mod sherpa;
pub(crate) mod sherpa_ffi;

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::asr::os_native::OsNativeBackend;
use crate::asr::sherpa::BuiltinSherpaBackend;
use crate::error::VoiceResult;
use crate::models::ModelDirResolver;
use crate::types::{AsrCapabilities, FinalTranscript, PartialTranscript, VoiceEngineKind};

/// Which tier in the fallback chain satisfied ASR engine resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceEngineSource {
    Configured,
    DownloadedLocal,
    AppleOnDevice,
    NeedsSetup,
}

/// Result of resolving the active ASR engine through the fallback chain:
/// `Configured -> DownloadedLocal -> AppleOnDevice -> NeedsSetup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceEngineResolution {
    pub engine: VoiceEngineKind,
    pub source: VoiceEngineSource,
    pub ready: bool,
    pub error: Option<String>,
}

/// Pure probe-driven fallback resolver (`Configured -> DownloadedLocal -> AppleOnDevice -> NeedsSetup`).
pub fn resolve_voice_engine_with_probes(
    configured: VoiceEngineKind,
    sherpa_error: Option<String>,
    os_native_error: Option<String>,
) -> VoiceEngineResolution {
    match configured {
        VoiceEngineKind::Fake => VoiceEngineResolution {
            engine: VoiceEngineKind::Fake,
            source: VoiceEngineSource::Configured,
            ready: true,
            error: None,
        },
        VoiceEngineKind::BuiltinSherpa => {
            if sherpa_error.is_none() {
                return VoiceEngineResolution {
                    engine: VoiceEngineKind::BuiltinSherpa,
                    source: VoiceEngineSource::Configured,
                    ready: true,
                    error: None,
                };
            }
            if os_native_error.is_none() {
                return VoiceEngineResolution {
                    engine: VoiceEngineKind::OsNative,
                    source: VoiceEngineSource::AppleOnDevice,
                    ready: true,
                    error: None,
                };
            }
            VoiceEngineResolution {
                engine: VoiceEngineKind::BuiltinSherpa,
                source: VoiceEngineSource::NeedsSetup,
                ready: false,
                error: combine_probe_errors(sherpa_error, os_native_error),
            }
        }
        VoiceEngineKind::OsNative => {
            if os_native_error.is_none() {
                return VoiceEngineResolution {
                    engine: VoiceEngineKind::OsNative,
                    source: VoiceEngineSource::Configured,
                    ready: true,
                    error: None,
                };
            }
            if sherpa_error.is_none() {
                return VoiceEngineResolution {
                    engine: VoiceEngineKind::BuiltinSherpa,
                    source: VoiceEngineSource::DownloadedLocal,
                    ready: true,
                    error: None,
                };
            }
            VoiceEngineResolution {
                engine: VoiceEngineKind::OsNative,
                source: VoiceEngineSource::NeedsSetup,
                ready: false,
                error: combine_probe_errors(os_native_error, sherpa_error),
            }
        }
    }
}

fn combine_probe_errors(primary: Option<String>, fallback: Option<String>) -> Option<String> {
    match (primary, fallback) {
        (Some(p), Some(f)) if !f.is_empty() && f != p => Some(format!("{p} (Fallback: {f})")),
        (Some(p), _) => Some(p),
        (None, Some(f)) => Some(f),
        (None, None) => None,
    }
}

/// Resolves the best available ASR engine following
/// `Configured -> DownloadedLocal -> AppleOnDevice -> NeedsSetup`.
pub fn resolve_voice_engine(
    configured: VoiceEngineKind,
    locale: &str,
    resolver: &ModelDirResolver,
    app_resources_dir: Option<&Path>,
) -> VoiceEngineResolution {
    if configured == VoiceEngineKind::Fake {
        return resolve_voice_engine_with_probes(VoiceEngineKind::Fake, None, None);
    }
    let sherpa_error =
        match BuiltinSherpaBackend::new(resolver.clone(), app_resources_dir.map(Path::to_path_buf))
        {
            Ok(backend) => backend.availability_error(locale),
            Err(err) => Some(err.to_string()),
        };
    let os_native_error = OsNativeBackend::new().availability_error_for_locale(locale);
    resolve_voice_engine_with_probes(configured, sherpa_error, os_native_error)
}

/// Stateful streaming speech-to-text recognizer handle for a single utterance.
pub trait AsrStream: Send {
    /// Feeds 16 kHz mono PCM floating-point samples (`-1.0..=1.0`) at `timestamp_ms`
    /// and optionally returns an updated [`PartialTranscript`].
    fn push_audio(
        &mut self,
        samples: &[f32],
        timestamp_ms: u64,
    ) -> VoiceResult<Option<PartialTranscript>>;

    /// Flushes remaining decoder state and returns the [`FinalTranscript`].
    fn finish(&mut self) -> VoiceResult<FinalTranscript>;

    /// Cancels the active stream and releases any buffered decoder state.
    fn cancel(&mut self);

    /// Convenience adapter feeding 16 kHz PCM samples and returning raw partial text.
    fn accept_pcm_16k(&mut self, samples: &[f32]) -> VoiceResult<Option<String>> {
        Ok(self.push_audio(samples, 0)?.map(|p| p.text))
    }

    /// Convenience adapter finalizing the stream and returning raw transcript text.
    fn finalize(&mut self) -> VoiceResult<String> {
        Ok(self.finish()?.text)
    }
}

/// Pluggable speech-to-text backend capable of spawning streaming [`AsrStream`]s.
pub trait VoiceEngine: Send + Sync {
    /// Identifies which engine backend this implementation represents.
    fn kind(&self) -> VoiceEngineKind;

    /// Reports static streaming/offline/locale capabilities.
    fn capabilities(&self) -> AsrCapabilities;

    /// Returns `true` when the backend's runtime and any required local models are ready.
    fn is_available(&self) -> bool;

    /// Opens a new streaming ASR session bound to `session_id` and `locale` (e.g. `"en-US"`).
    fn start_stream(&self, session_id: &str, locale: &str) -> VoiceResult<Box<dyn AsrStream>>;

    /// Convenience adapter opening a stream with a default session identifier.
    fn create_stream(&self, locale: &str) -> VoiceResult<Box<dyn AsrStream>> {
        self.start_stream("default", locale)
    }
}

/// Deterministic in-memory ASR backend for unit and integration tests.
///
/// Emits a configured sequence of partial transcripts across successive audio chunks,
/// followed by a deterministic final transcript on `finish`.
#[derive(Debug, Clone)]
pub struct FakeAsrBackend {
    partials: Vec<String>,
    final_text: String,
    supported_locales: Vec<String>,
}

impl FakeAsrBackend {
    /// Creates a fake backend that emits `partials` one per audio chunk and concludes
    /// with `final_text`.
    pub fn new(partials: Vec<String>, final_text: impl Into<String>) -> Self {
        Self {
            partials,
            final_text: final_text.into(),
            supported_locales: vec![
                "en-US".to_string(),
                "vi-VN".to_string(),
                "zh-CN".to_string(),
            ],
        }
    }

    /// Creates a fake backend from a single transcript string, automatically generating
    /// progressive word-by-word partial transcripts before finalizing with `transcript`.
    pub fn with_transcript(transcript: impl Into<String>) -> Self {
        let final_text = transcript.into();
        let words: Vec<&str> = final_text.split_whitespace().collect();
        let partials = (1..=words.len())
            .map(|count| words[..count].join(" "))
            .collect();
        Self::new(partials, final_text)
    }

    /// Creates a fake backend with no intermediate partials and a fixed final transcript.
    pub fn from_final(final_text: impl Into<String>) -> Self {
        Self::new(Vec::new(), final_text)
    }

    /// Overrides the reported list of supported locales.
    pub fn with_locales(mut self, locales: Vec<String>) -> Self {
        self.supported_locales = locales;
        self
    }
}

impl VoiceEngine for FakeAsrBackend {
    fn kind(&self) -> VoiceEngineKind {
        VoiceEngineKind::Fake
    }

    fn capabilities(&self) -> AsrCapabilities {
        AsrCapabilities {
            engine: VoiceEngineKind::Fake,
            streaming_partials: true,
            offline: true,
            requires_model_files: false,
            supported_locales: self.supported_locales.clone(),
        }
    }

    fn is_available(&self) -> bool {
        true
    }

    fn start_stream(&self, session_id: &str, locale: &str) -> VoiceResult<Box<dyn AsrStream>> {
        Ok(Box::new(FakeAsrStream {
            session_id: session_id.to_string(),
            locale: locale.to_string(),
            partials: self.partials.clone(),
            final_text: self.final_text.clone(),
            cursor: 0,
            last_timestamp_ms: 0,
            cancelled: false,
        }))
    }
}

struct FakeAsrStream {
    session_id: String,
    locale: String,
    partials: Vec<String>,
    final_text: String,
    cursor: usize,
    last_timestamp_ms: u64,
    cancelled: bool,
}

impl AsrStream for FakeAsrStream {
    fn push_audio(
        &mut self,
        samples: &[f32],
        timestamp_ms: u64,
    ) -> VoiceResult<Option<PartialTranscript>> {
        if self.cancelled || samples.is_empty() {
            return Ok(None);
        }
        self.last_timestamp_ms = timestamp_ms;
        if self.cursor < self.partials.len() {
            let text = self.partials[self.cursor].clone();
            self.cursor += 1;
            let is_stable = self.cursor == self.partials.len();
            Ok(Some(PartialTranscript {
                session_id: self.session_id.clone(),
                sequence: self.cursor as u64,
                text,
                is_stable,
                elapsed_ms: timestamp_ms,
            }))
        } else {
            Ok(None)
        }
    }

    fn finish(&mut self) -> VoiceResult<FinalTranscript> {
        let text = if self.cancelled {
            String::new()
        } else {
            self.final_text.clone()
        };
        Ok(FinalTranscript {
            session_id: self.session_id.clone(),
            text,
            duration_ms: self.last_timestamp_ms,
            engine: VoiceEngineKind::Fake,
            locale: self.locale.clone(),
        })
    }

    fn cancel(&mut self) {
        self.cancelled = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_asr_emits_deterministic_partials_and_final() {
        let engine = FakeAsrBackend::new(
            vec!["hello".to_string(), "hello world".to_string()],
            "hello world!",
        );
        assert_eq!(engine.kind(), VoiceEngineKind::Fake);
        assert!(engine.is_available());

        let caps = engine.capabilities();
        assert_eq!(caps.engine, VoiceEngineKind::Fake);
        assert!(caps.streaming_partials);
        assert!(caps.offline);
        assert!(!caps.requires_model_files);

        let mut stream = engine
            .start_stream("sess-1", "en-US")
            .expect("start fake stream");
        assert_eq!(stream.push_audio(&[], 0).expect("empty chunk"), None);

        let p1 = stream
            .push_audio(&[0.1; 160], 160)
            .expect("chunk 1")
            .expect("partial 1");
        assert_eq!(p1.text, "hello");
        assert_eq!(p1.sequence, 1);
        assert!(!p1.is_stable);

        let p2 = stream
            .push_audio(&[0.1; 160], 320)
            .expect("chunk 2")
            .expect("partial 2");
        assert_eq!(p2.text, "hello world");
        assert_eq!(p2.sequence, 2);
        assert!(p2.is_stable);

        assert_eq!(stream.push_audio(&[0.1; 160], 480).expect("chunk 3"), None);

        let fin = stream.finish().expect("finish");
        assert_eq!(fin.session_id, "sess-1");
        assert_eq!(fin.text, "hello world!");
        assert_eq!(fin.engine, VoiceEngineKind::Fake);
        assert_eq!(fin.locale, "en-US");
    }

    #[test]
    fn fake_asr_with_transcript_builds_word_partials() {
        let engine = FakeAsrBackend::with_transcript("one two three");
        let mut stream = engine.create_stream("en-US").expect("create stream");
        assert_eq!(
            stream.accept_pcm_16k(&[0.2; 160]).expect("p1"),
            Some("one".to_string())
        );
        assert_eq!(
            stream.accept_pcm_16k(&[0.2; 160]).expect("p2"),
            Some("one two".to_string())
        );
        assert_eq!(stream.finalize().expect("final"), "one two three");
    }

    #[test]
    fn resolve_voice_engine_follows_configured_local_apple_needs_setup_chain() {
        let configured_sherpa =
            resolve_voice_engine_with_probes(VoiceEngineKind::BuiltinSherpa, None, None);
        assert_eq!(configured_sherpa.engine, VoiceEngineKind::BuiltinSherpa);
        assert_eq!(configured_sherpa.source, VoiceEngineSource::Configured);
        assert!(configured_sherpa.ready);

        let fallback_apple = resolve_voice_engine_with_probes(
            VoiceEngineKind::BuiltinSherpa,
            Some("missing sherpa model".to_string()),
            None,
        );
        assert_eq!(fallback_apple.engine, VoiceEngineKind::OsNative);
        assert_eq!(fallback_apple.source, VoiceEngineSource::AppleOnDevice);
        assert!(fallback_apple.ready);

        let fallback_local = resolve_voice_engine_with_probes(
            VoiceEngineKind::OsNative,
            None,
            Some("speech denied".to_string()),
        );
        assert_eq!(fallback_local.engine, VoiceEngineKind::BuiltinSherpa);
        assert_eq!(fallback_local.source, VoiceEngineSource::DownloadedLocal);
        assert!(fallback_local.ready);

        let needs_setup = resolve_voice_engine_with_probes(
            VoiceEngineKind::BuiltinSherpa,
            Some("missing sherpa model".to_string()),
            Some("speech denied".to_string()),
        );
        assert_eq!(needs_setup.engine, VoiceEngineKind::BuiltinSherpa);
        assert_eq!(needs_setup.source, VoiceEngineSource::NeedsSetup);
        assert!(!needs_setup.ready);
        let combined = needs_setup.error.as_deref().unwrap();
        assert!(combined.contains("missing sherpa model"));
        assert!(combined.contains("speech denied"));
    }
}
