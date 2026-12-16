use crate::types::{ActiveWindowContext, FinalTranscript, VoiceTurnPayload};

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

        let prompt = match active_window.as_ref() {
            None => trimmed.to_string(),
            Some(ctx) => format_prompt_with_context(trimmed, ctx),
        };

        Some(VoiceTurnPayload {
            prompt,
            transcript: trimmed.to_string(),
            source: "voice".to_string(),
            locale: final_transcript.locale.clone(),
            engine: final_transcript.engine,
            active_window,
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
}
