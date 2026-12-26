//! Pluggable full-duplex Live Talker backends (`LocalHybrid`, `GeminiLive`, `OpenAiRealtime`),
//! protocol framing, barge-in stop-phrase detection, and deterministic test doubles.

pub mod gemini;
mod handoff;
pub use handoff::ChiefHandoffReceipt;
pub mod local_hybrid;
pub mod openai;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_aec;
#[cfg(test)]
mod tests_cloud;
pub mod transport;

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{broadcast, watch};
use zeroize::Zeroizing;

use crate::error::{VoiceError, VoiceResult};

pub use gemini::GeminiLiveBackend;
pub use local_hybrid::LocalHybridBackend;
pub use openai::OpenAiRealtimeBackend;
pub use transport::{
    LiveFrameSession, LiveFrameTransport, TungsteniteWsTransport, validate_live_ws_url,
};

pub(crate) const LIVE_EVENT_CHANNEL_CAPACITY: usize = 128;

/// Maximum permitted byte length for a Live Talker model identifier.
pub const LIVE_MODEL_MAX_LEN: usize = 128;

/// Validates a Live Talker model identifier against a strict ASCII allowlist.
///
/// When `allow_models_prefix` is `true`, an optional single leading `"models/"` prefix is
/// permitted (for Gemini Live / provider-agnostic config validation). Rejects empty strings,
/// strings exceeding [`LIVE_MODEL_MAX_LEN`], `".."`, whitespace, control characters, and
/// URL/query delimiters (`?`, `&`, `#`, `=`, `%`, `\`, `;`, extra `/`).
pub fn validate_live_model_id(raw: &str, allow_models_prefix: bool) -> VoiceResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > LIVE_MODEL_MAX_LEN || trimmed.contains("..") {
        return Err(VoiceError::RuntimeUnavailable {
            engine: "live_talker".to_owned(),
            detail: format!(
                "Live model identifier must be 1..={LIVE_MODEL_MAX_LEN} safe ASCII characters."
            ),
        });
    }
    let token = if allow_models_prefix {
        trimmed.strip_prefix("models/").unwrap_or(trimmed)
    } else {
        trimmed
    };
    if token.is_empty()
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(VoiceError::RuntimeUnavailable {
            engine: "live_talker".to_owned(),
            detail: "Live model identifier contains invalid characters.".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

/// Selectable Live Talker provider backend.
///
/// Defaults to [`Self::LocalHybrid`] so full-duplex talker works out of the box with zero
/// extra API billing using local ASR + OS-native TTS.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveTalkerProvider {
    #[default]
    LocalHybrid,
    GeminiLive,
    #[serde(rename = "openai_realtime")]
    OpenAiRealtime,
}

impl fmt::Display for LiveTalkerProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LocalHybrid => f.write_str("local_hybrid"),
            Self::GeminiLive => f.write_str("gemini_live"),
            Self::OpenAiRealtime => f.write_str("openai_realtime"),
        }
    }
}

/// Server-side turn detection strategy for cloud Live Talker backends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveTurnDetectionMode {
    #[default]
    SemanticVad,
    ServerVad,
}

impl fmt::Display for LiveTurnDetectionMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SemanticVad => f.write_str("semantic_vad"),
            Self::ServerVad => f.write_str("server_vad"),
        }
    }
}

/// Semantic VAD turn-taking eagerness preset (`low`, `auto`, `medium`, `high`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveTurnEagerness {
    Low,
    #[default]
    Auto,
    Medium,
    High,
}

impl LiveTurnEagerness {
    /// Returns the wire token expected by OpenAI Realtime `semantic_vad.eagerness`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Auto => "auto",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

impl fmt::Display for LiveTurnEagerness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// JSON-Schema tool declaration exposed to a Live Talker session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    /// When `true`, providers supporting non-blocking function declarations (such as Gemini Live
    /// `behavior: "NON_BLOCKING"`) allow live speech to continue while the tool runs asynchronously.
    #[serde(default)]
    pub non_blocking: bool,
}

/// Session configuration passed to [`LiveTalkerBackend::connect`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveTalkerConfig {
    pub provider: LiveTalkerProvider,
    pub locale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tts_rate: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_end_silence_ms: Option<u32>,
    #[serde(default)]
    pub turn_detection: LiveTurnDetectionMode,
    #[serde(default)]
    pub turn_eagerness: LiveTurnEagerness,
    /// `true` when hardware acoustic echo cancellation (e.g. macOS VoiceProcessingIO) is active.
    #[serde(default)]
    pub hardware_aec: bool,
    pub system_prompt: String,
    #[serde(default)]
    pub tools: Vec<LiveToolSpec>,
    /// Strictly `false` unless Computer Use is also explicitly enabled.
    #[serde(default)]
    pub enable_screen_frames: bool,
}

impl Default for LiveTalkerConfig {
    fn default() -> Self {
        Self {
            provider: LiveTalkerProvider::LocalHybrid,
            locale: "en-US".to_owned(),
            model: None,
            voice_name: None,
            tts_rate: None,
            turn_end_silence_ms: None,
            turn_detection: LiveTurnDetectionMode::SemanticVad,
            turn_eagerness: LiveTurnEagerness::Auto,
            hardware_aec: false,
            system_prompt:
                "You are Orbyn Live Talker. Keep spoken replies brief, clear, and action-focused."
                    .to_owned(),
            tools: Vec::new(),
            enable_screen_frames: false,
        }
    }
}

/// Non-fatal turn arbitration and lifecycle notice emitted during a live voice session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceTurnNoticeKind {
    Merged,
    Steered,
    Queued,
    Thinking,
    WorkingInBackground,
    WaitingForMore,
}

/// Asynchronous events emitted by a [`LiveTalkerBackend`] session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveTalkerEvent {
    ChiefHandoff(ChiefHandoffReceipt),
    Listening,
    /// Local playback has actually started. Captions are independent.
    Speaking,
    UserTranscript {
        text: String,
        is_final: bool,
    },
    AssistantText {
        text: String,
        is_final: bool,
    },
    AssistantAudioPcm24k(Vec<u8>),
    ToolCall {
        call_id: String,
        name: String,
        arguments: Value,
    },
    TurnNotice {
        kind: VoiceTurnNoticeKind,
        message: String,
    },
    BargedIn,
    StoppedByVoice,
    Muted {
        muted: bool,
    },
    Error {
        message: String,
    },
    Closed,
}

/// Zeroizing API key wrapper that never prints its contents in `Debug`.
#[derive(Clone)]
pub struct SecretApiKey {
    inner: Zeroizing<String>,
}

impl SecretApiKey {
    /// Wraps a non-empty API key string for scoped header/auth construction.
    pub fn new(raw: impl Into<String>) -> VoiceResult<Self> {
        let trimmed = raw.into().trim().to_owned();
        if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(VoiceError::RuntimeUnavailable {
                engine: "live_talker".to_owned(),
                detail: "API key is empty or contains invalid characters.".to_owned(),
            });
        }
        Ok(Self {
            inner: Zeroizing::new(trimmed),
        })
    }

    /// Exposes the raw secret strictly for outbound auth header construction.
    pub fn expose(&self) -> &str {
        &self.inner
    }
}

impl fmt::Debug for SecretApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretApiKey([REDACTED])")
    }
}

/// Scrubs any accidental occurrence of `secret` from a diagnostic or error string.
pub fn redact_secret(message: &str, secret: &SecretApiKey) -> String {
    let raw = secret.expose();
    if raw.is_empty() {
        return message.to_owned();
    }
    message.replace(raw, "[REDACTED]")
}

/// Returns `true` when `text` is a hands-free stop/cancel voice command.
///
/// Matches `"stop"`, `"stop everything"`, `"wait"`, `"cancel"`, `"hold on"`, `"never mind"`
/// (plus common polite variants like `"cancel that"` / `"stop talking"`), ignoring case and
/// surrounding punctuation.
pub fn is_stop_phrase(text: &str) -> bool {
    let normalized = text
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace())
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(" ");
    matches!(
        normalized.as_str(),
        "stop"
            | "stop everything"
            | "wait"
            | "wait a second"
            | "cancel"
            | "hold on"
            | "hold up"
            | "cancel that"
            | "stop talking"
            | "never mind"
            | "nevermind"
    )
}

/// Pluggable full-duplex Live Talker backend contract.
#[async_trait]
pub trait LiveTalkerBackend: Send + Sync {
    /// Identifies which provider this backend implements.
    fn provider(&self) -> LiveTalkerProvider;

    /// Connects or initializes the talker session and returns an event subscription receiver.
    async fn connect(
        &mut self,
        config: LiveTalkerConfig,
    ) -> VoiceResult<broadcast::Receiver<LiveTalkerEvent>>;

    /// Streams raw little-endian signed 16-bit PCM mono audio at `sample_rate_hz`.
    async fn send_audio_pcm16(&self, pcm16_le: &[u8], sample_rate_hz: u32) -> VoiceResult<()>;

    /// Sends an optional JPEG screen frame (strictly rejected when `!config.enable_screen_frames`).
    async fn send_screen_frame_jpeg(&self, jpeg_bytes: &[u8]) -> VoiceResult<()>;

    /// Injects user/system text (such as a proactive background completion announcement).
    async fn send_text(&self, text: &str) -> VoiceResult<()>;

    /// Returns a tool execution result matching a prior [`LiveTalkerEvent::ToolCall`].
    async fn send_tool_result(&self, call_id: &str, name: &str, result: Value) -> VoiceResult<()>;

    /// Immediately stops assistant audio playback (barge-in or stop phrase).
    async fn interrupt_playback(&self) -> VoiceResult<()>;

    /// Pushes an externally captured user ASR transcript into the live session.
    ///
    /// Returns `Ok(true)` when the backend natively emits [`LiveTalkerEvent::UserTranscript`]
    /// (and barge-in/stop-phrase events) on its own event stream, or `Ok(false)` when the
    /// controller should broadcast the transcript directly.
    async fn ingest_user_transcript(&self, text: &str, is_final: bool) -> VoiceResult<bool> {
        let _ = (text, is_final);
        Ok(false)
    }

    /// Cleanly closes the live talker session and emits [`LiveTalkerEvent::Closed`].
    async fn close(&mut self) -> VoiceResult<()>;

    /// Controller already stopped shared speech. Deferred cleanup must not stop a newer call.
    async fn close_after_tts_stop(&mut self) -> VoiceResult<()> {
        self.close().await
    }
}

/// Recorded tool result observed by [`FakeLiveTalkerBackend`].
#[derive(Debug, Clone, PartialEq)]
pub struct FakeToolResultRecord {
    pub call_id: String,
    pub name: String,
    pub result: Value,
}

#[derive(Debug, Default)]
pub struct FakeLiveTalkerLog {
    pub connected_configs: Vec<LiveTalkerConfig>,
    pub audio_chunks: Vec<(Vec<u8>, u32)>,
    pub screen_frames: Vec<Vec<u8>>,
    pub sent_texts: Vec<String>,
    pub tool_results: Vec<FakeToolResultRecord>,
}

/// Shared handle to inspect and inject events into a [`FakeLiveTalkerBackend`] even after the
/// backend is moved into a controller.
#[derive(Clone)]
pub struct FakeLiveTalkerHandle {
    events_tx: broadcast::Sender<LiveTalkerEvent>,
    log: Arc<Mutex<FakeLiveTalkerLog>>,
    interrupt_count: Arc<AtomicUsize>,
    closed: Arc<AtomicBool>,
    activity_tx: watch::Sender<u64>,
}

impl FakeLiveTalkerHandle {
    /// Injects a deterministic [`LiveTalkerEvent`] into all active subscribers.
    pub fn emit(&self, event: LiveTalkerEvent) {
        let _ = self.events_tx.send(event);
    }

    /// Subscribes to a monotonic counter incremented on every recorded backend call.
    pub fn subscribe_activity(&self) -> watch::Receiver<u64> {
        self.activity_tx.subscribe()
    }

    /// Returns a snapshot of recorded configs passed to `connect`.
    pub fn connected_configs(&self) -> Vec<LiveTalkerConfig> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .connected_configs
            .clone()
    }

    /// Returns a snapshot of texts sent via `send_text`.
    pub fn sent_texts(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent_texts
            .clone()
    }

    /// Returns a snapshot of tool results sent via `send_tool_result`.
    pub fn tool_results(&self) -> Vec<FakeToolResultRecord> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .tool_results
            .clone()
    }

    /// Returns a snapshot of PCM16 chunks sent via `send_audio_pcm16`.
    pub fn audio_chunks(&self) -> Vec<(Vec<u8>, u32)> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .audio_chunks
            .clone()
    }

    /// Returns a snapshot of JPEG frames sent via `send_screen_frame_jpeg`.
    pub fn screen_frames(&self) -> Vec<Vec<u8>> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .screen_frames
            .clone()
    }

    /// Returns how many times `interrupt_playback` was called.
    pub fn interrupt_count(&self) -> usize {
        self.interrupt_count.load(Ordering::SeqCst)
    }

    /// Returns `true` if `close` was called on the backend.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

/// Deterministic in-memory [`LiveTalkerBackend`] for unit and integration tests.
pub struct FakeLiveTalkerBackend {
    provider: LiveTalkerProvider,
    events_tx: broadcast::Sender<LiveTalkerEvent>,
    log: Arc<Mutex<FakeLiveTalkerLog>>,
    interrupt_count: Arc<AtomicUsize>,
    closed: Arc<AtomicBool>,
    screen_frames_enabled: Arc<AtomicBool>,
    activity_tx: watch::Sender<u64>,
}

impl FakeLiveTalkerBackend {
    /// Creates a new fake backend reporting `provider` and returns `(backend, handle)`.
    pub fn new(provider: LiveTalkerProvider) -> (Self, FakeLiveTalkerHandle) {
        let (events_tx, _) = broadcast::channel(LIVE_EVENT_CHANNEL_CAPACITY);
        let log = Arc::new(Mutex::new(FakeLiveTalkerLog::default()));
        let interrupt_count = Arc::new(AtomicUsize::new(0));
        let closed = Arc::new(AtomicBool::new(false));
        let (activity_tx, _) = watch::channel(0u64);
        let handle = FakeLiveTalkerHandle {
            events_tx: events_tx.clone(),
            log: Arc::clone(&log),
            interrupt_count: Arc::clone(&interrupt_count),
            closed: Arc::clone(&closed),
            activity_tx: activity_tx.clone(),
        };
        let backend = Self {
            provider,
            events_tx,
            log,
            interrupt_count,
            closed,
            screen_frames_enabled: Arc::new(AtomicBool::new(false)),
            activity_tx,
        };
        (backend, handle)
    }

    fn bump_activity(&self) {
        self.activity_tx.send_modify(|n| *n += 1);
    }
}

#[async_trait]
impl LiveTalkerBackend for FakeLiveTalkerBackend {
    fn provider(&self) -> LiveTalkerProvider {
        self.provider
    }

    async fn connect(
        &mut self,
        config: LiveTalkerConfig,
    ) -> VoiceResult<broadcast::Receiver<LiveTalkerEvent>> {
        self.closed.store(false, Ordering::SeqCst);
        self.screen_frames_enabled
            .store(config.enable_screen_frames, Ordering::SeqCst);
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .connected_configs
            .push(config);
        let rx = self.events_tx.subscribe();
        let _ = self.events_tx.send(LiveTalkerEvent::Listening);
        Ok(rx)
    }

    async fn send_audio_pcm16(&self, pcm16_le: &[u8], sample_rate_hz: u32) -> VoiceResult<()> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .audio_chunks
            .push((pcm16_le.to_vec(), sample_rate_hz));
        Ok(())
    }

    async fn send_screen_frame_jpeg(&self, jpeg_bytes: &[u8]) -> VoiceResult<()> {
        if !self.screen_frames_enabled.load(Ordering::SeqCst) {
            return Err(VoiceError::Audio(
                "screen frames are disabled unless Computer Use is also enabled".to_owned(),
            ));
        }
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .screen_frames
            .push(jpeg_bytes.to_vec());
        Ok(())
    }

    async fn send_text(&self, text: &str) -> VoiceResult<()> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent_texts
            .push(text.to_owned());
        self.bump_activity();
        Ok(())
    }

    async fn send_tool_result(&self, call_id: &str, name: &str, result: Value) -> VoiceResult<()> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .tool_results
            .push(FakeToolResultRecord {
                call_id: call_id.to_owned(),
                name: name.to_owned(),
                result,
            });
        self.bump_activity();
        Ok(())
    }

    async fn interrupt_playback(&self) -> VoiceResult<()> {
        self.interrupt_count.fetch_add(1, Ordering::SeqCst);
        let _ = self.events_tx.send(LiveTalkerEvent::BargedIn);
        self.bump_activity();
        Ok(())
    }

    async fn close(&mut self) -> VoiceResult<()> {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.events_tx.send(LiveTalkerEvent::Closed);
        self.bump_activity();
        Ok(())
    }
}
