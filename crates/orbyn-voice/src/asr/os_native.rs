use serde::Deserialize;

#[cfg(target_os = "macos")]
use crate::asr::os_native_macos as macos_bridge;
use crate::asr::{AsrStream, VoiceEngine};
use crate::error::{VoiceError, VoiceResult};
use crate::types::{AsrCapabilities, VoiceEngineKind};

/// Environment variable pointing to a bundled `orbyn-macos-speech` helper binary.
pub const MACOS_SPEECH_HELPER_ENV_VAR: &str = "ORBYN_MACOS_SPEECH_HELPER";

/// Curated set of locales supported by Apple's `SFSpeechRecognizer` / `SpeechAnalyzer`.
pub const MACOS_SUPPORTED_LOCALES: &[&str] = &[
    "en-US", "en-GB", "en-AU", "en-CA", "vi-VN", "zh-CN", "zh-TW", "zh-HK", "ja-JP", "ko-KR",
    "es-ES", "es-MX", "fr-FR", "fr-CA", "de-DE", "it-IT", "pt-BR", "pt-PT", "ru-RU", "ar-SA",
    "hi-IN", "th-TH", "id-ID", "ms-MY", "nl-NL", "sv-SE", "nb-NO", "da-DK", "fi-FI", "pl-PL",
    "tr-TR", "uk-UA",
];

/// Core locales exposed by the Windows `SpeechRecognizer` adapter.
pub const WINDOWS_SUPPORTED_LOCALES: &[&str] = &[
    "en-US", "en-GB", "zh-CN", "zh-TW", "ja-JP", "ko-KR", "es-ES", "fr-FR", "de-DE", "it-IT",
    "pt-BR",
];

/// Structured JSON-line event emitted on stdout by the OS-native speech bridge.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OsNativeBridgeEvent {
    Partial { text: String },
    Final { text: String },
    Error { message: String },
    NoSpeech,
}

/// Joins two transcript segments with a single space, trimming outer whitespace.
pub fn join_transcript_segments(prefix: &str, suffix: &str) -> String {
    match (prefix.trim(), suffix.trim()) {
        ("", right) => right.to_owned(),
        (left, "") => left.to_owned(),
        (left, right) => format!("{left} {right}"),
    }
}

/// Returns whether an OS ASR error message represents a benign no-speech timeout.
pub fn is_recoverable_no_speech_error(message: &str) -> bool {
    message.to_ascii_lowercase().contains("no speech")
}

/// Accumulates recognized speech across recognizer task restarts without wiping earlier sentences.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TranscriptAccumulator {
    committed_prefix: String,
    current_partial: String,
    last_emitted: String,
}

impl TranscriptAccumulator {
    pub fn on_partial(&mut self, text: &str) -> Option<String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.current_partial = trimmed.to_owned();
        self.take_if_changed()
    }
    pub fn on_segment_final(&mut self, text: &str) -> Option<String> {
        let seg = match text.trim() {
            "" => std::mem::take(&mut self.current_partial),
            v => {
                self.current_partial.clear();
                v.to_owned()
            }
        };
        if !seg.is_empty() {
            self.committed_prefix = join_transcript_segments(&self.committed_prefix, &seg);
        }
        self.take_if_changed()
    }
    pub fn on_recoverable_no_speech(&mut self) {
        let seg = std::mem::take(&mut self.current_partial);
        if !seg.trim().is_empty() {
            self.committed_prefix = join_transcript_segments(&self.committed_prefix, &seg);
        }
    }
    pub fn finish(&mut self, trailing_final: Option<&str>) -> String {
        if let Some(text) = trailing_final {
            let _ = self.on_segment_final(text);
        }
        self.combined()
    }
    pub fn combined(&self) -> String {
        join_transcript_segments(&self.committed_prefix, &self.current_partial)
    }
    fn take_if_changed(&mut self) -> Option<String> {
        let combined = self.combined();
        if combined.is_empty() || combined == self.last_emitted {
            return None;
        }
        self.last_emitted = combined.clone();
        Some(combined)
    }
}

/// Parses a single JSON line from the OS-native speech bridge protocol.
pub fn parse_os_native_event_line(line: &str) -> VoiceResult<OsNativeBridgeEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err(VoiceError::Asr(
            "empty event line from OS speech recognition bridge".to_string(),
        ));
    }
    serde_json::from_str::<OsNativeBridgeEvent>(trimmed).map_err(|err| {
        VoiceError::Asr(format!(
            "invalid JSON event from OS speech recognition bridge: {err}"
        ))
    })
}

/// Encodes normalized mono `f32` PCM (`-1.0..=1.0`) as little-endian 16-bit signed PCM bytes.
pub fn f32_to_pcm16_le_bytes(samples: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for &sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        let scaled = (clamped * 32_767.0).round() as i16;
        bytes.extend_from_slice(&scaled.to_le_bytes());
    }
    bytes
}

/// OS-native speech recognition backend (zero external model footprint).
///
/// - macOS: `SFSpeechRecognizer` streaming bridge via bundled `orbyn-macos-speech`
///   helper or staged Swift `Speech.framework` script reading 16 kHz mono PCM16 on
///   stdin and writing JSON lines on stdout.
/// - Windows / Linux / other platforms: reports unavailable with an actionable error.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsNativeBackend;

impl OsNativeBackend {
    /// Creates a new OS-native speech recognition backend.
    pub fn new() -> Self {
        Self
    }

    /// Returns the static list of supported BCP-47 locales for the current platform.
    pub fn platform_locales(&self) -> &'static [&'static str] {
        #[cfg(target_os = "macos")]
        {
            MACOS_SUPPORTED_LOCALES
        }
        #[cfg(windows)]
        {
            WINDOWS_SUPPORTED_LOCALES
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            &[]
        }
    }

    /// Checks whether `locale` matches a supported locale on the current platform
    /// (case-insensitive exact match or primary language prefix such as `"vi"` -> `"vi-VN"`).
    pub fn supports_locale(&self, locale: &str) -> bool {
        self.resolve_locale(locale).is_some()
    }

    /// Normalizes `locale` to the canonical platform locale identifier if supported.
    pub fn resolve_locale(&self, locale: &str) -> Option<&'static str> {
        let normalized = locale.trim().replace('_', "-").to_ascii_lowercase();
        if normalized.is_empty() {
            return None;
        }
        let locales = self.platform_locales();
        if let Some(&exact) = locales
            .iter()
            .find(|candidate| candidate.to_ascii_lowercase() == normalized)
        {
            return Some(exact);
        }
        let lang_prefix = format!("{normalized}-");
        locales
            .iter()
            .find(|candidate| candidate.to_ascii_lowercase().starts_with(&lang_prefix))
            .copied()
    }

    /// Returns `None` when OS speech recognition is ready on this platform,
    /// or a specific actionable error message otherwise.
    pub fn availability_error(&self) -> Option<String> {
        self.availability_error_for_locale("en-US")
    }

    /// Returns `None` when OS speech recognition is ready for `locale` on this platform,
    /// or a specific actionable error message otherwise.
    pub fn availability_error_for_locale(&self, locale: &str) -> Option<String> {
        #[cfg(target_os = "macos")]
        {
            let target = self.resolve_locale(locale).unwrap_or(locale);
            macos_bridge::availability_error(target)
        }

        #[cfg(windows)]
        {
            let _ = locale;
            Some(
                VoiceError::RuntimeUnavailable {
                    engine: VoiceEngineKind::OsNative.to_string(),
                    detail:
                        "Windows SpeechRecognizer WinRT bridge is not yet enabled in this build"
                            .to_string(),
                }
                .to_string(),
            )
        }

        #[cfg(not(any(target_os = "macos", windows)))]
        {
            let _ = locale;
            Some(
                VoiceError::RuntimeUnavailable {
                    engine: VoiceEngineKind::OsNative.to_string(),
                    detail: "OS speech recognition is not supported on this platform.".to_string(),
                }
                .to_string(),
            )
        }
    }
}

impl VoiceEngine for OsNativeBackend {
    fn kind(&self) -> VoiceEngineKind {
        VoiceEngineKind::OsNative
    }

    fn capabilities(&self) -> AsrCapabilities {
        AsrCapabilities {
            engine: VoiceEngineKind::OsNative,
            streaming_partials: true,
            offline: true,
            requires_model_files: false,
            supported_locales: self
                .platform_locales()
                .iter()
                .map(|locale| (*locale).to_string())
                .collect(),
        }
    }

    fn is_available(&self) -> bool {
        self.availability_error().is_none()
    }

    fn start_stream(&self, session_id: &str, locale: &str) -> VoiceResult<Box<dyn AsrStream>> {
        #[cfg(target_os = "macos")]
        {
            if !macos_bridge::has_speech_framework() {
                return Err(VoiceError::RuntimeUnavailable {
                    engine: VoiceEngineKind::OsNative.to_string(),
                    detail: "macOS Speech.framework was not found on this system".to_string(),
                });
            }
            let canonical = self.resolve_locale(locale).ok_or_else(|| {
                VoiceError::Asr(format!(
                    "locale '{locale}' is not supported by macOS SFSpeechRecognizer"
                ))
            })?;
            let stream = macos_bridge::OsNativeStream::spawn(session_id, canonical)?;
            Ok(Box::new(stream))
        }

        #[cfg(windows)]
        {
            let _ = session_id;
            let canonical = self.resolve_locale(locale).ok_or_else(|| {
                VoiceError::Asr(format!(
                    "locale '{locale}' is not supported by Windows SpeechRecognizer"
                ))
            })?;
            Err(VoiceError::RuntimeUnavailable {
                engine: VoiceEngineKind::OsNative.to_string(),
                detail: format!(
                    "Windows SpeechRecognizer WinRT bridge for locale '{canonical}' is not yet \
                     enabled in this build"
                ),
            })
        }

        #[cfg(not(any(target_os = "macos", windows)))]
        {
            let _ = (session_id, locale);
            Err(VoiceError::RuntimeUnavailable {
                engine: VoiceEngineKind::OsNative.to_string(),
                detail: "OS speech recognition is not supported on this platform.".to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_report_zero_external_model_footprint() {
        let backend = OsNativeBackend::new();
        let caps = backend.capabilities();

        assert_eq!(backend.kind(), VoiceEngineKind::OsNative);
        assert_eq!(caps.engine, VoiceEngineKind::OsNative);
        assert!(caps.streaming_partials);
        assert!(caps.offline);
        assert!(!caps.requires_model_files);
    }

    #[test]
    fn parse_os_native_event_line_handles_partial_final_error_and_malformed() {
        assert_eq!(
            parse_os_native_event_line(r#"{"kind":"partial","text":"hello"}"#).expect("partial"),
            OsNativeBridgeEvent::Partial {
                text: "hello".to_string()
            }
        );
        assert_eq!(
            parse_os_native_event_line(r#"  {"kind":"final","text":"hello world"}  "#)
                .expect("final"),
            OsNativeBridgeEvent::Final {
                text: "hello world".to_string()
            }
        );
        assert_eq!(
            parse_os_native_event_line(r#"{"kind":"error","message":"permission denied"}"#)
                .expect("error"),
            OsNativeBridgeEvent::Error {
                message: "permission denied".to_string()
            }
        );

        let empty_err = parse_os_native_event_line("   ").expect_err("empty line must fail");
        assert!(matches!(empty_err, VoiceError::Asr(_)));

        let malformed_err =
            parse_os_native_event_line("{not-json").expect_err("malformed JSON must fail");
        assert!(matches!(malformed_err, VoiceError::Asr(_)));
    }

    #[test]
    fn f32_to_pcm16_le_bytes_clamps_and_encodes_little_endian() {
        let bytes = f32_to_pcm16_le_bytes(&[-1.5, -1.0, 0.0, 1.0, 1.5]);
        let decoded: Vec<i16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&chunk| i16::from_le_bytes(chunk))
            .collect();
        assert_eq!(decoded, vec![-32_767, -32_767, 0, 32_767, 32_767]);
    }

    #[test]
    fn macos_locale_catalog_contains_expected_languages() {
        assert!(MACOS_SUPPORTED_LOCALES.len() >= 30);
        for required in [
            "en-US", "vi-VN", "zh-CN", "zh-TW", "ja-JP", "ko-KR", "fr-FR", "de-DE",
        ] {
            assert!(
                MACOS_SUPPORTED_LOCALES.contains(&required),
                "missing expected locale {required}"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_locale_matching_and_validation() {
        let backend = OsNativeBackend::new();
        assert_eq!(backend.resolve_locale("en-US"), Some("en-US"));
        assert_eq!(backend.resolve_locale("vi_vn"), Some("vi-VN"));
        assert_eq!(backend.resolve_locale("ja"), Some("ja-JP"));
        assert!(!backend.supports_locale("xx-INVALID"));

        let err = backend
            .create_stream("xx-INVALID")
            .err()
            .expect("invalid locale must fail");
        assert!(matches!(err, VoiceError::Asr(_)));
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn unsupported_platforms_report_unavailable_and_error() {
        let backend = OsNativeBackend::new();
        assert!(!backend.is_available());
        let avail_err = backend
            .availability_error()
            .expect("unsupported platform must report error");
        assert!(avail_err.contains("not supported on this platform"));

        let err = backend
            .create_stream("en-US")
            .err()
            .expect("unsupported platform must fail");
        assert!(matches!(err, VoiceError::RuntimeUnavailable { .. }));
    }

    #[test]
    fn transcript_accumulator_preserves_segments_across_restarts_and_no_speech() {
        let mut acc = TranscriptAccumulator::default();
        assert_eq!(acc.on_partial("Hello"), Some("Hello".into()));
        assert_eq!(acc.on_partial(""), None);
        assert_eq!(
            acc.on_segment_final("Hello world."),
            Some("Hello world.".into())
        );
        assert_eq!(
            acc.on_partial("thinking"),
            Some("Hello world. thinking".into())
        );
        acc.on_recoverable_no_speech();
        assert_eq!(
            acc.on_partial("done"),
            Some("Hello world. thinking done".into())
        );
        assert_eq!(
            acc.finish(Some("done now.")),
            "Hello world. thinking done now."
        );
        assert!(is_recoverable_no_speech_error("No speech detected"));
        assert!(!is_recoverable_no_speech_error("permission denied"));
    }
}
