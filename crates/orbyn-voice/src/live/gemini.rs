//! Gemini Live (`BidiGenerateContent`) protocol framing and WebSocket backend.
//!
//! API keys are held inside [`SecretApiKey`], supplied exclusively via the `x-goog-api-key`
//! WebSocket upgrade header (never placed in URLs, logs, or `Debug` output), and scrubbed from
//! any transport error before surfacing.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinHandle;

use crate::error::{VoiceError, VoiceResult};

use super::{
    LIVE_EVENT_CHANNEL_CAPACITY, LiveFrameSession, LiveFrameTransport, LiveTalkerBackend,
    LiveTalkerConfig, LiveTalkerEvent, LiveTalkerProvider, SecretApiKey, TungsteniteWsTransport,
    is_stop_phrase, redact_secret, validate_live_model_id, validate_live_ws_url,
};

/// Default Gemini Live bidirectional WebSocket endpoint (key is sent via header, never in URL).
pub const GEMINI_LIVE_WS_URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

/// Default Gemini Live native-audio model identifier.
pub const GEMINI_LIVE_DEFAULT_MODEL: &str = "models/gemini-2.5-flash-native-audio-preview-12-2025";

/// Builds and validates the Gemini Live WebSocket URL (rejects non-loopback `ws://` and `?key=`).
pub fn build_endpoint_url(base_url: Option<&str>) -> VoiceResult<String> {
    let raw = base_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(GEMINI_LIVE_WS_URL);
    validate_live_ws_url(raw)
}

/// Builds Gemini Live WebSocket upgrade auth headers using `x-goog-api-key`.
pub fn build_auth_headers(api_key: &SecretApiKey) -> Vec<(String, String)> {
    vec![("x-goog-api-key".to_owned(), api_key.expose().to_owned())]
}

/// Encodes the initial Gemini Live `BidiGenerateContentSetup` JSON frame.
pub fn encode_setup_message(model: &str, config: &LiveTalkerConfig) -> Value {
    let trimmed = model.trim();
    let effective = if trimmed.is_empty() {
        GEMINI_LIVE_DEFAULT_MODEL
    } else {
        trimmed
    };
    let normalized_model = if effective.starts_with("models/") {
        effective.to_owned()
    } else {
        format!("models/{effective}")
    };

    let mut generation_config = json!({
        "responseModalities": ["AUDIO"],
    });
    let voice_name = config
        .voice_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let explicit_locale = crate::tts::normalize_locale_hint(Some(&config.locale));
    if voice_name.is_some() || explicit_locale.is_some() {
        let mut speech_config = serde_json::Map::new();
        if let Some(voice_name) = voice_name {
            speech_config.insert(
                "voiceConfig".to_owned(),
                json!({
                    "prebuiltVoiceConfig": {
                        "voiceName": voice_name,
                    }
                }),
            );
        }
        if let Some(locale) = explicit_locale {
            speech_config.insert("languageCode".to_owned(), json!(locale));
        }
        generation_config["speechConfig"] = Value::Object(speech_config);
    }

    let mut setup = json!({
        "model": normalized_model,
        "generationConfig": generation_config,
        "systemInstruction": {
            "parts": [{ "text": config.system_prompt }]
        },
        "inputAudioTranscription": {},
        "outputAudioTranscription": {},
    });

    if !config.tools.is_empty() {
        let declarations: Vec<Value> = config
            .tools
            .iter()
            .map(|tool| {
                let mut decl = json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                });
                if tool.non_blocking {
                    decl["behavior"] = json!("NON_BLOCKING");
                }
                decl
            })
            .collect();
        setup["tools"] = json!([{ "functionDeclarations": declarations }]);
    }

    json!({ "setup": setup })
}

/// Encodes a PCM16 little-endian audio chunk as a Gemini Live `realtimeInput.mediaChunks` frame.
pub fn encode_pcm16_chunk(pcm16_le: &[u8], sample_rate_hz: u32) -> Value {
    let rate = if sample_rate_hz == 0 {
        16_000
    } else {
        sample_rate_hz
    };
    json!({
        "realtimeInput": {
            "mediaChunks": [{
                "mimeType": format!("audio/pcm;rate={rate}"),
                "data": BASE64_STANDARD.encode(pcm16_le),
            }]
        }
    })
}

/// Encodes a JPEG screen frame as a Gemini Live `realtimeInput.mediaChunks` frame.
pub fn encode_screen_frame_jpeg(jpeg_bytes: &[u8]) -> Value {
    json!({
        "realtimeInput": {
            "mediaChunks": [{
                "mimeType": "image/jpeg",
                "data": BASE64_STANDARD.encode(jpeg_bytes),
            }]
        }
    })
}

/// Encodes a text turn (such as a proactive announcement) as a Gemini Live `clientContent` frame.
pub fn encode_client_text(text: &str) -> Value {
    json!({
        "clientContent": {
            "turns": [{
                "role": "user",
                "parts": [{ "text": text }]
            }],
            "turnComplete": true,
        }
    })
}

/// Encodes a Gemini Live `toolResponse` frame for a prior `toolCall.functionCalls` item.
pub fn encode_tool_response(call_id: &str, name: &str, result: Value) -> Value {
    json!({
        "toolResponse": {
            "functionResponses": [{
                "id": call_id,
                "name": name,
                "response": result,
            }]
        }
    })
}

/// Parses one raw JSON text frame from Gemini Live into zero or more [`LiveTalkerEvent`]s.
pub fn parse_server_message(raw: &str) -> VoiceResult<Vec<LiveTalkerEvent>> {
    let mut seen_output_transcription = false;
    parse_server_message_with_state(raw, &mut seen_output_transcription)
}

/// Parses a Gemini Live server frame while tracking whether `outputTranscription` has already
/// supplied captions for the active turn (suppressing duplicate `modelTurn.parts[].text` until
/// `turnComplete` or `interrupted`).
pub(crate) fn parse_server_message_with_state(
    raw: &str,
    seen_output_transcription: &mut bool,
) -> VoiceResult<Vec<LiveTalkerEvent>> {
    let value: Value = serde_json::from_str(raw)
        .map_err(|err| VoiceError::Asr(format!("invalid Gemini Live JSON frame: {err}")))?;
    let mut events = Vec::new();

    if value.get("setupComplete").is_some() {
        events.push(LiveTalkerEvent::Listening);
    }

    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Gemini Live server error")
            .to_owned();
        events.push(LiveTalkerEvent::Error { message });
    }

    if let Some(server_content) = value.get("serverContent") {
        if server_content
            .get("interrupted")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            *seen_output_transcription = false;
            events.push(LiveTalkerEvent::BargedIn);
        }

        if let Some(transcript) = server_content
            .get("inputTranscription")
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            let is_final = server_content
                .get("inputTranscription")
                .and_then(|item| item.get("finished"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            events.push(LiveTalkerEvent::UserTranscript {
                text: transcript.to_owned(),
                is_final,
            });
            if is_final && is_stop_phrase(transcript) {
                events.push(LiveTalkerEvent::StoppedByVoice);
            }
        }

        let turn_complete = server_content
            .get("turnComplete")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if let Some(output_transcription) = server_content.get("outputTranscription")
            && let Some(text) = output_transcription
                .get("text")
                .and_then(Value::as_str)
                .filter(|t| !t.trim().is_empty())
        {
            *seen_output_transcription = true;
            let is_final = output_transcription
                .get("finished")
                .and_then(Value::as_bool)
                .unwrap_or(turn_complete);
            events.push(LiveTalkerEvent::AssistantText {
                text: text.to_owned(),
                is_final,
            });
        }

        let suppress_model_text = *seen_output_transcription;
        if let Some(parts) = server_content
            .get("modelTurn")
            .and_then(|turn| turn.get("parts"))
            .and_then(Value::as_array)
        {
            for part in parts {
                if part.get("thought").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                if !suppress_model_text
                    && let Some(text) = part
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty())
                {
                    events.push(LiveTalkerEvent::AssistantText {
                        text: text.to_owned(),
                        is_final: turn_complete,
                    });
                }
                if let Some(inline) = part.get("inlineData") {
                    let mime = inline
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if mime.starts_with("audio/pcm")
                        && let Some(b64) = inline.get("data").and_then(Value::as_str)
                        && let Ok(bytes) = BASE64_STANDARD.decode(b64)
                    {
                        events.push(LiveTalkerEvent::AssistantAudioPcm24k(bytes));
                    }
                }
            }
        }

        if turn_complete {
            *seen_output_transcription = false;
        }
    }

    if let Some(calls) = value
        .get("toolCall")
        .and_then(|tc| tc.get("functionCalls"))
        .and_then(Value::as_array)
    {
        for call in calls {
            let call_id = call
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let name = call
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if !name.is_empty() {
                let arguments = call.get("args").cloned().unwrap_or_else(|| json!({}));
                events.push(LiveTalkerEvent::ToolCall {
                    call_id,
                    name,
                    arguments,
                });
            }
        }
    }

    Ok(events)
}

struct GeminiSessionHandle {
    session: Box<dyn LiveFrameSession>,
    screen_frames_enabled: bool,
    reader_task: JoinHandle<()>,
    closed_emitted: Arc<AtomicBool>,
}

/// Gemini Live full-duplex talker backend.
pub struct GeminiLiveBackend {
    api_key: SecretApiKey,
    endpoint_url: String,
    model: String,
    transport: Arc<dyn LiveFrameTransport>,
    events_tx: broadcast::Sender<LiveTalkerEvent>,
    active: Arc<Mutex<Option<GeminiSessionHandle>>>,
}

impl fmt::Debug for GeminiLiveBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeminiLiveBackend")
            .field("endpoint_url", &self.endpoint_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key)
            .finish_non_exhaustive()
    }
}

impl GeminiLiveBackend {
    /// Creates a Gemini Live backend using the default WebSocket transport and endpoint.
    pub fn new(api_key: SecretApiKey) -> Self {
        Self::with_transport(api_key, None, None, Arc::new(TungsteniteWsTransport))
    }

    /// Creates a Gemini Live backend with custom endpoint, model, and injectable transport.
    pub fn with_transport(
        api_key: SecretApiKey,
        endpoint_url: Option<&str>,
        model: Option<&str>,
        transport: Arc<dyn LiveFrameTransport>,
    ) -> Self {
        let (events_tx, _) = broadcast::channel(LIVE_EVENT_CHANNEL_CAPACITY);
        let endpoint_url = endpoint_url
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(GEMINI_LIVE_WS_URL)
            .to_owned();
        Self {
            api_key,
            endpoint_url,
            model: model
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .unwrap_or(GEMINI_LIVE_DEFAULT_MODEL)
                .to_owned(),
            transport,
            events_tx,
            active: Arc::new(Mutex::new(None)),
        }
    }

    /// Returns the configured endpoint URL (never contains the API key).
    pub fn endpoint_url(&self) -> &str {
        &self.endpoint_url
    }

    async fn send_json(&self, payload: Value) -> VoiceResult<()> {
        let serialized = serde_json::to_string(&payload)
            .map_err(|err| VoiceError::Audio(format!("failed to encode Gemini frame: {err}")))?;
        let guard = self.active.lock().await;
        let handle = guard
            .as_ref()
            .ok_or_else(|| VoiceError::RuntimeUnavailable {
                engine: "gemini_live".to_owned(),
                detail: "Gemini Live session is not connected".to_owned(),
            })?;
        handle
            .session
            .send_text_frame(serialized)
            .await
            .map_err(|err| self.scrub_error(err))
    }

    fn scrub_error(&self, err: VoiceError) -> VoiceError {
        let scrubbed = redact_secret(&err.to_string(), &self.api_key);
        VoiceError::RuntimeUnavailable {
            engine: "gemini_live".to_owned(),
            detail: scrubbed,
        }
    }
}

#[async_trait]
impl LiveTalkerBackend for GeminiLiveBackend {
    fn provider(&self) -> LiveTalkerProvider {
        LiveTalkerProvider::GeminiLive
    }

    async fn connect(
        &mut self,
        config: LiveTalkerConfig,
    ) -> VoiceResult<broadcast::Receiver<LiveTalkerEvent>> {
        let validated_url =
            build_endpoint_url(Some(&self.endpoint_url)).map_err(|err| self.scrub_error(err))?;
        let raw_model = config
            .model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(&self.model);
        let validated_model =
            validate_live_model_id(raw_model, true).map_err(|err| self.scrub_error(err))?;
        let setup_json = serde_json::to_string(&encode_setup_message(&validated_model, &config))
            .map_err(|err| VoiceError::Audio(format!("failed to encode setup frame: {err}")))?;
        let headers = build_auth_headers(&self.api_key);
        let (session, mut inbound_rx) = self
            .transport
            .connect(&validated_url, headers)
            .await
            .map_err(|err| self.scrub_error(err))?;

        session
            .send_text_frame(setup_json)
            .await
            .map_err(|err| self.scrub_error(err))?;

        let rx = self.events_tx.subscribe();
        let events_tx = self.events_tx.clone();
        let api_key = self.api_key.clone();
        let closed_emitted = Arc::new(AtomicBool::new(false));
        let reader_closed = Arc::clone(&closed_emitted);
        let reader_task = tokio::spawn(async move {
            let mut seen_output_transcription = false;
            while let Some(raw) = inbound_rx.recv().await {
                match parse_server_message_with_state(&raw, &mut seen_output_transcription) {
                    Ok(parsed) => {
                        for event in parsed {
                            let safe_event = match event {
                                LiveTalkerEvent::Error { message } => LiveTalkerEvent::Error {
                                    message: redact_secret(&message, &api_key),
                                },
                                other => other,
                            };
                            let _ = events_tx.send(safe_event);
                        }
                    }
                    Err(err) => {
                        let _ = events_tx.send(LiveTalkerEvent::Error {
                            message: redact_secret(&err.to_string(), &api_key),
                        });
                    }
                }
            }
            if !reader_closed.swap(true, Ordering::SeqCst) {
                let _ = events_tx.send(LiveTalkerEvent::Closed);
            }
        });

        let previous = self.active.lock().await.replace(GeminiSessionHandle {
            session,
            screen_frames_enabled: config.enable_screen_frames,
            reader_task,
            closed_emitted,
        });
        if let Some(old) = previous {
            old.closed_emitted.store(true, Ordering::SeqCst);
            old.reader_task.abort();
            let _ = old.session.close().await;
        }

        Ok(rx)
    }

    async fn send_audio_pcm16(&self, pcm16_le: &[u8], sample_rate_hz: u32) -> VoiceResult<()> {
        self.send_json(encode_pcm16_chunk(pcm16_le, sample_rate_hz))
            .await
    }

    async fn send_screen_frame_jpeg(&self, jpeg_bytes: &[u8]) -> VoiceResult<()> {
        let allowed = self
            .active
            .lock()
            .await
            .as_ref()
            .is_some_and(|handle| handle.screen_frames_enabled);
        if !allowed {
            return Err(VoiceError::Audio(
                "screen frames are disabled unless Computer Use is also enabled".to_owned(),
            ));
        }
        self.send_json(encode_screen_frame_jpeg(jpeg_bytes)).await
    }

    async fn send_text(&self, text: &str) -> VoiceResult<()> {
        self.send_json(encode_client_text(text)).await
    }

    async fn send_tool_result(&self, call_id: &str, name: &str, result: Value) -> VoiceResult<()> {
        self.send_json(encode_tool_response(call_id, name, result))
            .await
    }

    async fn interrupt_playback(&self) -> VoiceResult<()> {
        // Gemini Live cancels active model output when clientContent with empty turnComplete=false
        // or new audio arrives; emit BargedIn immediately so local audio sinks cut playback at once.
        let _ = self.events_tx.send(LiveTalkerEvent::BargedIn);
        Ok(())
    }

    async fn close(&mut self) -> VoiceResult<()> {
        if let Some(handle) = self.active.lock().await.take() {
            handle.reader_task.abort();
            let _ = handle.session.close().await;
            if !handle.closed_emitted.swap(true, Ordering::SeqCst) {
                let _ = self.events_tx.send(LiveTalkerEvent::Closed);
            }
        }
        Ok(())
    }
}
