use crate::types::{ActiveWindowContext, FinalTranscript, VoiceTurnPayload};

const PROTECTED_VOICE_APP_MARKERS: &[&str] = &[
    "com.apple.keychainaccess",
    "keychainaccess",
    "com.apple.passwords",
    "com.apple.securityagent",
    "securityagent",
    "com.apple.localauthentication.uiagent",
    "localauthentication.uiagent",
    "com.apple.coreservicesuiagent",
    "coreservicesuiagent",
    "consent.exe",
    "credentialuibroker.exe",
    "com.agilebits.onepassword",
    "1password",
    "com.bitwarden.desktop",
    "bitwarden",
    "org.keepassxc.keepassxc",
    "keepassxc",
    "com.dashlane",
    "dashlane",
    "com.lastpass",
    "lastpass",
];

/// Returns `true` when `value` identifies a protected password manager, keychain, or OS auth dialog
/// whose window metadata must never be captured or leaked into voice prompts.
pub fn is_protected_voice_app(value: &str) -> bool {
    let lower = value
        .trim()
        .trim_end_matches(['/', '\\'])
        .trim()
        .to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    let trimmed_compact = compact.trim_end_matches(['/', '\\']);
    let leaf = trimmed_compact
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed_compact)
        .trim_end_matches(".app");
    leaf == "passwords"
        || leaf == "keychain"
        || PROTECTED_VOICE_APP_MARKERS.iter().any(|marker| {
            lower.contains(marker) || trimmed_compact.contains(marker) || leaf == *marker
        })
}

/// Returns `true` when `ctx` belongs to a protected password manager, keychain, or auth dialog.
pub fn is_protected_active_window(ctx: &ActiveWindowContext) -> bool {
    is_protected_voice_app(&ctx.active_app_id)
        || ctx.app_name.as_deref().is_some_and(is_protected_voice_app)
}

/// Routes finalized voice transcripts into Chief of Staff turn payloads.
///
/// This router is strictly decoupled from Computer Use Beta: when no active
/// window context is supplied, the prompt is the clean trimmed transcript text.
/// When active window metadata is supplied, it is attached as lightweight
/// advisory context without forcing any `computer_*` tool invocations.
#[derive(Debug, Default, Clone, Copy)]
pub struct VoiceTranscriptRouter;

impl VoiceTranscriptRouter {
    /// Creates a new transcript router.
    pub fn new() -> Self {
        Self
    }

    /// Converts a [`FinalTranscript`] and optional [`ActiveWindowContext`] into
    /// a [`VoiceTurnPayload`]. Returns `None` for empty or whitespace-only transcripts.
    pub fn route(
        &self,
        final_transcript: &FinalTranscript,
        active_window: Option<ActiveWindowContext>,
    ) -> Option<VoiceTurnPayload> {
        let trimmed = final_transcript.text.trim();
        if trimmed.is_empty() {
            return None;
        }

        let safe_window = active_window.filter(|ctx| !is_protected_active_window(ctx));

        let prompt = match safe_window.as_ref() {
            None => trimmed.to_string(),
            Some(ctx) => format_prompt_with_context(trimmed, ctx),
        };

        Some(VoiceTurnPayload {
            prompt,
            transcript: trimmed.to_string(),
            source: "voice".to_string(),
            locale: final_transcript.locale.clone(),
            engine: final_transcript.engine,
            active_window: safe_window,
        })
    }
}

fn format_prompt_with_context(transcript: &str, ctx: &ActiveWindowContext) -> String {
    let mut parts = Vec::new();
    if let Some(app_name) = ctx
        .app_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("app={app_name} ({})", ctx.active_app_id.trim()));
    } else if !ctx.active_app_id.trim().is_empty() {
        parts.push(format!("app_id={}", ctx.active_app_id.trim()));
    }

    if let Some(title) = ctx
        .window_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("window=\"{title}\""));
    }

    if let Some(window_id) = ctx
        .active_window_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("window_id={window_id}"));
    }

    if parts.is_empty() {
        return transcript.to_string();
    }

    format!("[Active window: {}]\n\n{}", parts.join(", "), transcript)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::VoiceEngineKind;

    fn sample_transcript(text: &str) -> FinalTranscript {
        FinalTranscript {
            session_id: "sess-1".to_string(),
            text: text.to_string(),
            duration_ms: 960,
            engine: VoiceEngineKind::Fake,
            locale: "en-US".to_string(),
        }
    }

    #[test]
    fn rejects_empty_and_whitespace_transcripts() {
        let router = VoiceTranscriptRouter::new();
        assert!(router.route(&sample_transcript(""), None).is_none());
        assert!(router.route(&sample_transcript("   \n\t "), None).is_none());
    }

    #[test]
    fn routes_clean_prompt_without_active_window() {
        let router = VoiceTranscriptRouter::new();
        let payload = router
            .route(&sample_transcript("  summarize today's PRs  "), None)
            .expect("should route non-empty transcript");

        assert_eq!(payload.prompt, "summarize today's PRs");
        assert_eq!(payload.transcript, "summarize today's PRs");
        assert_eq!(payload.source, "voice");
        assert_eq!(payload.locale, "en-US");
        assert_eq!(payload.engine, VoiceEngineKind::Fake);
        assert!(payload.active_window.is_none());
    }

    #[test]
    fn attaches_active_window_context_without_forcing_computer_use_tools() {
        let router = VoiceTranscriptRouter::new();
        let ctx = ActiveWindowContext {
            active_app_id: "com.apple.Terminal".to_string(),
            active_window_id: Some("win-42".to_string()),
            app_name: Some("Terminal".to_string()),
            window_title: Some("orbyn-engineering".to_string()),
        };

        let payload = router
            .route(&sample_transcript("run cargo test"), Some(ctx.clone()))
            .expect("should route with context");

        assert_eq!(payload.transcript, "run cargo test");
        assert_eq!(payload.active_window, Some(ctx));
        assert!(payload.prompt.contains("Terminal (com.apple.Terminal)"));
        assert!(payload.prompt.contains("window=\"orbyn-engineering\""));
        assert!(payload.prompt.ends_with("\n\nrun cargo test"));
        assert!(!payload.prompt.contains("computer_"));
    }

    #[test]
    fn strips_protected_password_and_auth_apps_from_prompt() {
        let router = VoiceTranscriptRouter::new();
        let protected_cases = [
            ("com.1password.1password", "1Password", "Vault - Bank Login"),
            ("com.agilebits.onepassword7", "1Password", "Master Secret"),
            (
                "com.apple.keychainaccess",
                "Keychain Access",
                "login keychain",
            ),
            ("com.apple.Passwords", "Passwords", "Apple ID"),
            ("com.apple.SecurityAgent", "SecurityAgent", "Authenticate"),
            ("com.bitwarden.desktop", "Bitwarden", "Vault"),
        ];

        for (app_id, app_name, title) in protected_cases {
            let ctx = ActiveWindowContext {
                active_app_id: app_id.to_string(),
                active_window_id: Some("win-secret".to_string()),
                app_name: Some(app_name.to_string()),
                window_title: Some(title.to_string()),
            };
            assert!(
                is_protected_active_window(&ctx),
                "expected protected: {app_id}"
            );
            let payload = router
                .route(&sample_transcript("what is the weather"), Some(ctx))
                .expect("should route transcript without protected context");
            assert_eq!(payload.prompt, "what is the weather");
            assert!(payload.active_window.is_none());
            assert!(!payload.prompt.contains(title));
            assert!(!payload.prompt.contains(app_name));
        }
    }
}
