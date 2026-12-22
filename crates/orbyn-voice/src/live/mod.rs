//! Pluggable full-duplex Live Talker backends (`LocalHybrid`, `GeminiLive`, `OpenAiRealtime`),
//! protocol framing, barge-in stop-phrase detection, and deterministic test doubles.

pub mod gemini;
pub mod local_hybrid;
pub mod openai;
#[cfg(test)]
mod tests;

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use zeroize::Zeroizing;

use crate::error::{VoiceError, VoiceResult};

pub use gemini::GeminiLiveBackend;
pub use local_hybrid::LocalHybridBackend;
pub use openai::OpenAiRealtimeBackend;

pub(crate) const LIVE_EVENT_CHANNEL_CAPACITY: usize = 128;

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

/// JSON-Schema tool declaration exposed to a Live Talker session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Session configuration passed to [`LiveTalkerBackend::connect`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveTalkerConfig {
    pub provider: LiveTalkerProvider,
    pub locale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tts_rate: Option<f32>,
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
            voice_name: None,
            tts_rate: None,
            system_prompt:
                "You are Orbyn Live Talker. Keep spoken replies brief, clear, and action-focused."
                    .to_owned(),
            tools: Vec::new(),
            enable_screen_frames: false,
        }
    }
}

/// Asynchronous events emitted by a [`LiveTalkerBackend`] session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveTalkerEvent {
    Listening,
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
    BargedIn,
    StoppedByVoice,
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
/// Matches `"stop"`, `"stop everything"`, `"cancel"`, `"hold on"` (plus common polite variants
/// like `"cancel that"` / `"stop talking"`), ignoring case and surrounding punctuation.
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
        "stop" | "stop everything" | "cancel" | "hold on" | "cancel that" | "stop talking"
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

    /// Cleanly closes the live talker session and emits [`LiveTalkerEvent::Closed`].
    async fn close(&mut self) -> VoiceResult<()>;
}

/// Connected JSON text frame session used by WebSocket-backed Live Talker providers.
#[async_trait]
pub trait LiveFrameSession: Send + Sync {
    async fn send_text_frame(&self, payload: String) -> VoiceResult<()>;
    async fn close(&self) -> VoiceResult<()>;
}

/// Injectable WebSocket/frame transport factory so Gemini Live and OpenAI Realtime can run both
/// against live WebSocket endpoints and deterministic in-memory test transports.
#[async_trait]
pub trait LiveFrameTransport: Send + Sync {
    async fn connect(
        &self,
        url: &str,
        headers: Vec<(String, String)>,
    ) -> VoiceResult<(Box<dyn LiveFrameSession>, mpsc::UnboundedReceiver<String>)>;
}

struct TungsteniteFrameSession {
    outbound_tx: mpsc::UnboundedSender<Option<String>>,
}

#[async_trait]
impl LiveFrameSession for TungsteniteFrameSession {
    async fn send_text_frame(&self, payload: String) -> VoiceResult<()> {
        self.outbound_tx
            .send(Some(payload))
            .map_err(|_| VoiceError::Audio("live websocket outbound channel closed".to_owned()))
    }

    async fn close(&self) -> VoiceResult<()> {
        let _ = self.outbound_tx.send(None);
        Ok(())
    }
}

/// Live WebSocket transport backed by workspace `tokio-tungstenite`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TungsteniteWsTransport;

#[async_trait]
impl LiveFrameTransport for TungsteniteWsTransport {
    async fn connect(
        &self,
        url: &str,
        headers: Vec<(String, String)>,
    ) -> VoiceResult<(Box<dyn LiveFrameSession>, mpsc::UnboundedReceiver<String>)> {
        let mut request =
            url.into_client_request()
                .map_err(|err| VoiceError::RuntimeUnavailable {
                    engine: "live_websocket".to_owned(),
                    detail: format!("invalid websocket request URL: {err}"),
                })?;
        for (name, value) in headers {
            let header_name = HeaderName::from_bytes(name.as_bytes()).map_err(|err| {
                VoiceError::RuntimeUnavailable {
                    engine: "live_websocket".to_owned(),
                    detail: format!("invalid websocket header name '{name}': {err}"),
                }
            })?;
            let header_value =
                HeaderValue::from_str(&value).map_err(|_| VoiceError::RuntimeUnavailable {
                    engine: "live_websocket".to_owned(),
                    detail: format!("invalid websocket header value for '{name}'"),
                })?;
            request.headers_mut().insert(header_name, header_value);
        }

        let (ws_stream, _resp) =
            tokio_tungstenite::connect_async(request)
                .await
                .map_err(|err| VoiceError::RuntimeUnavailable {
                    engine: "live_websocket".to_owned(),
                    detail: format!("websocket connect failed: {err}"),
                })?;
        let (mut write, mut read) = ws_stream.split();
        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<Option<String>>();
        let (inbound_tx, inbound_rx) = mpsc::unbounded_channel::<String>();

        tokio::spawn(async move {
            while let Some(item) = outbound_rx.recv().await {
                match item {
                    Some(text) => {
                        if write.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    None => {
                        let _ = write.send(Message::Close(None)).await;
                        break;
                    }
                }
            }
        });

        tokio::spawn(async move {
            while let Some(frame) = read.next().await {
                match frame {
                    Ok(Message::Text(text)) => {
                        if inbound_tx.send(text.to_string()).is_err() {
                            break;
                        }
                    }
                    Ok(Message::Binary(bytes)) => {
                        if let Ok(text) = String::from_utf8(bytes.to_vec())
                            && inbound_tx.send(text).is_err()
                        {
                            break;
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        });

        Ok((
            Box::new(TungsteniteFrameSession { outbound_tx }),
            inbound_rx,
        ))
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
