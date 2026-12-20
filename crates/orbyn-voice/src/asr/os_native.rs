use crate::asr::{AsrStream, VoiceEngine};
use crate::error::{VoiceError, VoiceResult};
use crate::types::{AsrCapabilities, VoiceEngineKind};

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

/// OS-native speech recognition backend (zero external model footprint).
///
/// - macOS: `SFSpeechRecognizer` / `SpeechAnalyzer` adapter skeleton with locale validation
///   and `Speech.framework` availability probing.
/// - Windows: `Windows.Media.SpeechRecognition.SpeechRecognizer` adapter stub.
/// - Other platforms (Linux, etc.): reports unavailable and returns
///   [`VoiceError::UnsupportedPlatform`].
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

    #[cfg(target_os = "macos")]
    fn probe_macos_speech_framework() -> bool {
        std::path::Path::new("/System/Library/Frameworks/Speech.framework").exists()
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
        // Availability must track whether a live stream can actually start; a present OS
        // speech framework or platform alone does not mean the bridge is wired.
        let Some(locale) = self.platform_locales().first().copied() else {
            return false;
        };
        self.start_stream("availability-probe", locale).is_ok()
    }

    fn start_stream(&self, _session_id: &str, locale: &str) -> VoiceResult<Box<dyn AsrStream>> {
        #[cfg(target_os = "macos")]
        {
            if !Self::probe_macos_speech_framework() {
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
            Err(VoiceError::RuntimeUnavailable {
                engine: VoiceEngineKind::OsNative.to_string(),
                detail: format!(
                    "macOS SFSpeechRecognizer/SpeechAnalyzer bridge for locale '{canonical}' \
                     requires the desktop app permission entitlements and ObjC/Swift bridge"
                ),
            })
        }

        #[cfg(windows)]
        {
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
            let _ = locale;
            Err(VoiceError::UnsupportedPlatform(format!(
                "OS-native speech recognition is not supported on '{}'",
                std::env::consts::OS
            )))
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
    fn availability_reflects_start_stream_capability() {
        let backend = OsNativeBackend::new();
        let can_start = backend.start_stream("availability-probe", "en-US").is_ok();
        assert_eq!(backend.is_available(), can_start);
        assert!(
            !backend.is_available(),
            "OS-native streaming bridge is still stubbed"
        );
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
        let err = backend
            .create_stream("en-US")
            .err()
            .expect("unsupported platform must fail");
        assert!(matches!(err, VoiceError::UnsupportedPlatform(_)));
    }
}
