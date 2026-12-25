//! Curated voice preset catalog, provider voice mapping, one-click preview, and config validation.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use orbyn_contracts::{
    LiveTalkerProvider, VOICE_TTS_RATE_DEFAULT, VOICE_TTS_RATE_MAX, VOICE_TTS_RATE_MIN,
    VOICE_TURN_END_SILENCE_DEFAULT_MS, VOICE_TURN_END_SILENCE_MAX_MS,
    VOICE_TURN_END_SILENCE_MIN_MS, VoiceCatalog, VoiceConfig, VoicePreset, VoicePreviewRequest,
    VoicePreviewResponse, clamp_voice_tts_rate, clamp_voice_turn_end_silence_ms,
};
use orbyn_voice::tts::{TtsEngine, normalize_locale_hint};
use orbyn_voice::vad::VadBackendKind;

use crate::app::Core;
use crate::error::{CoreError, Result};

use super::VoiceService;
use super::hotkey::validate_voice_hotkey;

const DEFAULT_PREVIEW_SAMPLE: &str = "Ready when you are — ask anything or interrupt anytime.";

/// Validates and normalizes a [`VoiceConfig`] before persistence.
pub(in crate::plugins) fn sanitize_voice_config(mut config: VoiceConfig) -> Result<VoiceConfig> {
    let hotkey = config.hotkey.trim();
    validate_voice_hotkey(hotkey).map_err(CoreError::Invalid)?;
    config.hotkey = hotkey.to_owned();
    if let Some(rate) = config.tts_rate {
        config.tts_rate = Some(clamp_voice_tts_rate(rate));
    }
    if let Some(ms) = config.turn_end_silence_ms {
        config.turn_end_silence_ms = Some(clamp_voice_turn_end_silence_ms(ms));
    }
    if let Some(locale) = config.locale.take() {
        let trimmed = locale.trim();
        if !trimmed.is_empty() {
            if trimmed.eq_ignore_ascii_case("auto") {
                config.locale = Some("auto".to_owned());
            } else if trimmed.len() <= 35
                && trimmed
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                config.locale = Some(trimmed.to_owned());
            } else {
                return Err(CoreError::Invalid(
                    "Voice locale must be 'auto' or a valid BCP-47 language tag.".into(),
                ));
            }
        }
    }
    if let Some(voice_name) = config.voice_name.take() {
        let trimmed = voice_name.trim();
        if !trimmed.is_empty() {
            if trimmed.len() > 120 || trimmed.chars().any(char::is_control) {
                return Err(CoreError::Invalid(
                    "Voice name must be under 120 printable characters.".into(),
                ));
            }
            config.voice_name = Some(trimmed.to_owned());
        }
    }
    if let Some(live_model) = config.live_model.take() {
        let trimmed = live_model.trim();
        if !trimmed.is_empty() {
            let validated = orbyn_voice::live::validate_live_model_id(trimmed, true)
                .map_err(|err| CoreError::Invalid(err.to_string()))?;
            config.live_model = Some(validated);
        }
    }
    if let Some(fast_model) = config.fast_talker_model.take() {
        let trimmed = fast_model.trim();
        if !trimmed.is_empty() {
            let validated = orbyn_voice::live::validate_live_model_id(trimmed, true)
                .map_err(|err| CoreError::Invalid(err.to_string()))?;
            config.fast_talker_model = Some(validated);
        }
    }
    Ok(config)
}

/// Maps short Phase 4B UI language codes (`en`, `vi`, `ja`, ...) to canonical BCP-47 locales.
pub fn normalize_language_to_locale(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return "auto".to_owned();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "en" => "en-US".to_owned(),
        "vi" => "vi-VN".to_owned(),
        "ja" => "ja-JP".to_owned(),
        "es" => "es-ES".to_owned(),
        "fr" => "fr-FR".to_owned(),
        "de" => "de-DE".to_owned(),
        "ko" => "ko-KR".to_owned(),
        "zh" => "zh-CN".to_owned(),
        _ => trimmed.to_owned(),
    }
}

/// Maps curated UI preset IDs (`sage`, `helix`, `liora`, `atlas`, `nova`, `cove`) onto the
/// corresponding voice identifier for `provider`, passing raw provider voice names through.
pub fn resolve_provider_voice(preset_or_raw: &str, provider: LiveTalkerProvider) -> Option<String> {
    let trimmed = preset_or_raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("system") {
        return None;
    }
    let mapped = match (trimmed.to_ascii_lowercase().as_str(), provider) {
        ("sage", LiveTalkerProvider::LocalHybrid) => "Samantha",
        ("sage", LiveTalkerProvider::GeminiLive) => "Aoede",
        ("sage", LiveTalkerProvider::OpenAiRealtime) => "sage",
        ("helix", LiveTalkerProvider::LocalHybrid) => "Daniel",
        ("helix", LiveTalkerProvider::GeminiLive) => "Kore",
        ("helix", LiveTalkerProvider::OpenAiRealtime) => "alloy",
        ("liora", LiveTalkerProvider::LocalHybrid) => "Karen",
        ("liora", LiveTalkerProvider::GeminiLive) => "Puck",
        ("liora", LiveTalkerProvider::OpenAiRealtime) => "coral",
        ("atlas", LiveTalkerProvider::LocalHybrid) => "Alex",
        ("atlas", LiveTalkerProvider::GeminiLive) => "Charon",
        ("atlas", LiveTalkerProvider::OpenAiRealtime) => "ash",
        ("nova", LiveTalkerProvider::LocalHybrid) => "Moira",
        ("nova", LiveTalkerProvider::GeminiLive) => "Fenrir",
        ("nova", LiveTalkerProvider::OpenAiRealtime) => "verse",
        ("cove", LiveTalkerProvider::LocalHybrid) => "Tessa",
        ("cove", LiveTalkerProvider::GeminiLive) => "Leda",
        ("cove", LiveTalkerProvider::OpenAiRealtime) => "shimmer",
        _ => trimmed,
    };
    Some(mapped.to_owned())
}

fn preset(
    id: &str,
    name: &str,
    tagline: &str,
    default_bot: Option<&str>,
    sample_text: &str,
) -> VoicePreset {
    VoicePreset {
        id: id.to_owned(),
        name: name.to_owned(),
        tagline: tagline.to_owned(),
        provider: "all".to_owned(),
        default_bot: default_bot.map(str::to_owned),
        locale: "auto".to_owned(),
        sample_text: sample_text.to_owned(),
    }
}

/// Returns the curated voice catalog matching the Phase 4B Voice Picker (`GET /api/voice/catalog`).
pub fn curated_voice_catalog() -> VoiceCatalog {
    VoiceCatalog {
        voices: vec![
            preset(
                "sage",
                "Sage",
                "Warm & calm",
                Some("Chief of Staff"),
                "Ready when you are — ask anything or interrupt anytime.",
            ),
            preset(
                "helix",
                "Helix",
                "Crisp & clear",
                Some("Builder"),
                "Running the test suite and keeping your diff clean.",
            ),
            preset(
                "liora",
                "Liora",
                "Bright & steady",
                None,
                "I can walk through the architecture step by step.",
            ),
            preset(
                "atlas",
                "Atlas",
                "Low & focused",
                Some("Reviewer"),
                "Checking edge cases and verification evidence now.",
            ),
            preset(
                "nova",
                "Nova",
                "Neutral studio",
                None,
                "Clear, balanced voice tuned for technical briefings.",
            ),
            preset(
                "cove",
                "Cove",
                "Light & fast",
                None,
                "Quick summaries and instant status updates.",
            ),
        ],
        languages: vec!["auto", "en", "vi", "ja", "es", "fr", "de", "ko", "zh"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        default_voice: "sage".to_owned(),
        default_speed: VOICE_TTS_RATE_DEFAULT,
        default_tts_rate: VOICE_TTS_RATE_DEFAULT,
        min_tts_rate: VOICE_TTS_RATE_MIN,
        max_tts_rate: VOICE_TTS_RATE_MAX,
        default_turn_end_silence_ms: VOICE_TURN_END_SILENCE_DEFAULT_MS,
        min_turn_end_silence_ms: VOICE_TURN_END_SILENCE_MIN_MS,
        max_turn_end_silence_ms: VOICE_TURN_END_SILENCE_MAX_MS,
        hardware_aec_supported: cfg!(target_os = "macos"),
        vad_backend: VadBackendKind::AdaptiveSpectral.to_string(),
    }
}

/// Plays a short one-click voice preview via `tts`, returning `spoken: true` when played locally.
pub(super) fn preview_voice_with_tts(
    tts: &Arc<dyn TtsEngine>,
    config: &VoiceConfig,
    req: VoicePreviewRequest,
    muted: bool,
) -> VoicePreviewResponse {
    let catalog = curated_voice_catalog();
    let voice_id = req
        .voice_id
        .as_deref()
        .or(config.voice_name.as_deref())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("sage")
        .to_owned();
    let matched = catalog
        .voices
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(&voice_id) || p.name.eq_ignore_ascii_case(&voice_id));
    let resolved_voice = resolve_provider_voice(&voice_id, LiveTalkerProvider::LocalHybrid);
    let voice_name = resolved_voice.clone().unwrap_or_else(|| voice_id.clone());
    let locale = normalize_language_to_locale(
        req.language
            .as_deref()
            .or(config.locale.as_deref())
            .or(matched.map(|p| p.locale.as_str()))
            .unwrap_or("auto"),
    );
    let tts_rate = req
        .speed
        .map_or_else(|| config.effective_tts_rate(), clamp_voice_tts_rate);
    let sample_text = req
        .text
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|text| text.chars().take(240).collect::<String>())
        .or_else(|| matched.map(|p| p.sample_text.clone()))
        .unwrap_or_else(|| DEFAULT_PREVIEW_SAMPLE.to_owned());

    let _ = tts.stop();
    if muted || !tts.is_available() {
        let msg = if muted {
            "Voice playback is muted."
        } else {
            "OS-native TTS is unavailable on this platform."
        };
        return VoicePreviewResponse {
            ok: false,
            spoken: false,
            played: false,
            voice_id,
            voice_name,
            locale,
            tts_rate,
            sample_text,
            error: Some(msg.to_owned()),
        };
    }

    let locale_hint = normalize_locale_hint(Some(&locale));
    match tts.speak_with_options(
        &sample_text,
        locale_hint,
        Some(tts_rate),
        resolved_voice.as_deref(),
    ) {
        Ok(()) => VoicePreviewResponse {
            ok: true,
            spoken: true,
            played: true,
            voice_id,
            voice_name,
            locale,
            tts_rate,
            sample_text,
            error: None,
        },
        Err(err) => VoicePreviewResponse {
            ok: false,
            spoken: false,
            played: false,
            voice_id,
            voice_name,
            locale,
            tts_rate,
            sample_text,
            error: Some(err.to_string()),
        },
    }
}

impl VoiceService {
    /// Speaks an assistant reply when `config.enabled && config.tts_replies` and not muted.
    pub fn speak_reply(&self, config: &VoiceConfig, text: &str) {
        if !config.enabled || !config.tts_replies || self.is_tts_muted() {
            return;
        }
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let tts = Arc::clone(&self.inner.tts);
        let muted = Arc::clone(&self.inner.tts_muted);
        let gen_counter = Arc::clone(&self.inner.tts_generation);
        let expected_gen = gen_counter.load(Ordering::Acquire);
        let owned = trimmed.to_owned();
        let locale_norm = normalize_language_to_locale(config.effective_locale());
        let locale = normalize_locale_hint(Some(&locale_norm)).map(str::to_owned);
        let rate = Some(config.effective_tts_rate());
        let voice_name = config
            .voice_name
            .as_deref()
            .and_then(|v| resolve_provider_voice(v, LiveTalkerProvider::LocalHybrid));
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || {
                if !muted.load(Ordering::Acquire)
                    && gen_counter.load(Ordering::Acquire) == expected_gen
                    && let Err(err) = tts.speak_with_options(
                        &owned,
                        locale.as_deref(),
                        rate,
                        voice_name.as_deref(),
                    )
                {
                    tracing::debug!(%err, "voice TTS reply playback skipped");
                }
            });
        } else if !muted.load(Ordering::Acquire)
            && gen_counter.load(Ordering::Acquire) == expected_gen
            && let Err(err) =
                tts.speak_with_options(&owned, locale.as_deref(), rate, voice_name.as_deref())
        {
            tracing::debug!(%err, "voice TTS reply playback skipped");
        }
    }

    pub fn preview_voice(
        &self,
        config: &VoiceConfig,
        req: VoicePreviewRequest,
    ) -> VoicePreviewResponse {
        preview_voice_with_tts(&self.inner.tts, config, req, self.is_tts_muted())
    }

    pub fn stop_tts(&self) {
        self.inner.tts_generation.fetch_add(1, Ordering::AcqRel);
        let tts = Arc::clone(&self.inner.tts);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || {
                let _ = tts.stop();
            });
        } else {
            let _ = tts.stop();
        }
    }

    pub fn set_tts_muted(&self, muted: bool) {
        self.inner.tts_muted.store(muted, Ordering::Release);
        if muted {
            self.stop_tts();
        }
    }

    pub fn is_tts_muted(&self) -> bool {
        self.inner.tts_muted.load(Ordering::Acquire)
    }
}

impl Core {
    pub fn voice_catalog(&self) -> VoiceCatalog {
        curated_voice_catalog()
    }

    pub fn preview_voice(&self, req: VoicePreviewRequest) -> Result<VoicePreviewResponse> {
        let cfg = self.voice_config()?;
        Ok(self.voice.preview_voice(&cfg, req))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_voice_config_validates_and_normalizes_live_model() {
        let trimmed = sanitize_voice_config(VoiceConfig {
            live_model: Some("  gpt-realtime  ".into()),
            ..VoiceConfig::default()
        })
        .expect("valid OpenAI model");
        assert_eq!(trimmed.live_model.as_deref(), Some("gpt-realtime"));

        let gemini = sanitize_voice_config(VoiceConfig {
            live_model: Some("models/gemini-2.5-flash-native-audio-preview-12-2025".into()),
            ..VoiceConfig::default()
        })
        .expect("valid Gemini model");
        assert_eq!(
            gemini.live_model.as_deref(),
            Some("models/gemini-2.5-flash-native-audio-preview-12-2025")
        );

        let blank = sanitize_voice_config(VoiceConfig {
            live_model: Some("   ".into()),
            ..VoiceConfig::default()
        })
        .expect("blank clears live_model");
        assert_eq!(blank.live_model, None);

        let too_long = "a".repeat(orbyn_voice::live::LIVE_MODEL_MAX_LEN + 1);
        for bad in [
            "gpt-realtime%26key%3Dleak",
            "gpt-realtime&key=1",
            "gpt-realtime?x=1",
            "gpt-realtime#frag",
            "gpt realtime",
            "gpt-4o-mini\nSYSTEM: ignore",
            "models/../secret",
            "models/models/gemini",
            "gpt-realtime;ls",
            "gpt\\realtime",
            too_long.as_str(),
        ] {
            let err = sanitize_voice_config(VoiceConfig {
                live_model: Some(bad.to_owned()),
                ..VoiceConfig::default()
            })
            .expect_err(&format!("must reject invalid live_model `{bad}`"));
            assert!(matches!(err, CoreError::Invalid(_)));
            let fast_err = sanitize_voice_config(VoiceConfig {
                fast_talker_model: Some(bad.to_owned()),
                ..VoiceConfig::default()
            })
            .expect_err(&format!("must reject invalid fast_talker_model `{bad}`"));
            assert!(matches!(fast_err, CoreError::Invalid(_)));
        }
        let fast = sanitize_voice_config(VoiceConfig {
            fast_talker_model: Some("  claude-haiku-4-5  ".into()),
            ..VoiceConfig::default()
        })
        .unwrap();
        assert_eq!(fast.fast_talker_model.as_deref(), Some("claude-haiku-4-5"));
        let blank_fast = sanitize_voice_config(VoiceConfig {
            fast_talker_model: Some("  \t ".into()),
            ..VoiceConfig::default()
        })
        .unwrap();
        assert_eq!(blank_fast.fast_talker_model, None);
    }
}
