//! OpenAI Realtime GA API protocol framing and WebSocket backend.
//!
//! API keys are held inside [`SecretApiKey`], supplied exclusively via the
//! `Authorization: Bearer <key>` WebSocket upgrade header (never logged or echoed in `Debug`),
//! and scrubbed from any transport error before surfacing.

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::error::{VoiceError, VoiceResult};

use super::transport::CloudLiveSession;
use super::{
    LiveFrameTransport, LiveTalkerBackend, LiveTalkerConfig, LiveTalkerEvent, LiveTalkerProvider,
    LiveTurnDetectionMode, SecretApiKey, TungsteniteWsTransport, is_stop_phrase,
    validate_live_model_id, validate_live_ws_url,
};

/// Default OpenAI Realtime WebSocket endpoint base URL.
pub const OPENAI_REALTIME_WS_URL: &str = "wss://api.openai.com/v1/realtime";

/// Default OpenAI Realtime GA model query parameter.
pub const OPENAI_REALTIME_DEFAULT_MODEL: &str = "gpt-realtime";

fn has_model_query_param(url_without_fragment: &str) -> bool {
    let Some((_, query)) = url_without_fragment.split_once('?') else {
        return false;
    };
    query
        .split('&')
        .any(|pair| pair.split('=').next().is_some_and(|key| key == "model"))
}

fn format_endpoint_url(base: &str, model: &str) -> String {
    let (without_frag, frag) = match base.split_once('#') {
        Some((before, after)) => (before, Some(after)),
        None => (base, None),
    };
    let with_model = if has_model_query_param(without_frag) {
        without_frag.to_owned()
    } else if without_frag.contains('?') {
        if without_frag.ends_with('?') || without_frag.ends_with('&') {
            format!("{without_frag}model={model}")
        } else {
            format!("{without_frag}&model={model}")
        }
    } else {
        format!("{without_frag}?model={model}")
    };
    match frag {
        Some(fragment) => format!("{with_model}#{fragment}"),
        None => with_model,
    }
}

/// Builds and validates the OpenAI Realtime WebSocket URL (`?model=<model>`, rejects
/// non-loopback `ws://`, `?key=` query strings, and invalid model identifiers).
pub fn build_endpoint_url(base_url: Option<&str>, model: Option<&str>) -> VoiceResult<String> {
    let base = base_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(OPENAI_REALTIME_WS_URL);
    let raw_model = model
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(OPENAI_REALTIME_DEFAULT_MODEL);
    let safe_model = validate_live_model_id(raw_model, false)?;
    let candidate = format_endpoint_url(base, &safe_model);
    validate_live_ws_url(&candidate)
}

/// Builds OpenAI Realtime GA WebSocket upgrade auth headers (`Authorization: Bearer <key>`).
pub fn build_auth_headers(api_key: &SecretApiKey) -> Vec<(String, String)> {
    vec![(
        "Authorization".to_owned(),
        format!("Bearer {}", api_key.expose()),
    )]
}

/// Encodes the OpenAI Realtime GA `session.update` client event.
pub fn encode_session_update(config: &LiveTalkerConfig) -> Value {
    let voice = config
        .voice_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("alloy");

    let tools: Vec<Value> = config
        .tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "name": tool.name,
                "description": tool.description,
                "parameters": tool.parameters,
            })
        })
        .collect();

    let mut transcription = json!({ "model": "gpt-4o-mini-transcribe" });
    if let Some(locale) = crate::tts::normalize_locale_hint(Some(&config.locale))
        && let Some(primary_lang) = locale
            .split(['-', '_'])
            .next()
            .filter(|part| !part.is_empty())
    {
        transcription["language"] = json!(primary_lang.to_ascii_lowercase());
    }

    let turn_detection = match config.turn_detection {
        LiveTurnDetectionMode::SemanticVad => json!({
            "type": "semantic_vad",
            "eagerness": config.turn_eagerness.as_str(),
            "create_response": true,
            "interrupt_response": true,
        }),
        LiveTurnDetectionMode::ServerVad => {
            let mut vad = json!({
                "type": "server_vad",
                "create_response": true,
                "interrupt_response": true,
            });
            if let Some(silence_ms) = config.turn_end_silence_ms {
                vad["silence_duration_ms"] =
                    json!(crate::vad::clamp_turn_end_silence_ms(silence_ms));
            }
            vad
        }
    };

    let mut audio_output = json!({
        "format": { "type": "audio/pcm", "rate": 24_000 },
        "voice": voice,
    });
    if let Some(rate) = config.tts_rate {
        audio_output["speed"] = json!(crate::tts::clamp_tts_rate(rate));
    }

    let session = json!({
        "type": "realtime",
        "output_modalities": ["audio"],
        "instructions": config.system_prompt,
        "tools": tools,
        "audio": {
            "input": {
                "format": { "type": "audio/pcm", "rate": 24_000 },
                "transcription": transcription,
                "turn_detection": turn_detection,
            },
            "output": audio_output,
        },
    });

    json!({
        "type": "session.update",
        "session": session,
    })
}

/// Encodes a PCM16 audio chunk as an OpenAI Realtime `input_audio_buffer.append` event.
pub fn encode_audio_append(pcm16_le: &[u8]) -> Value {
    json!({
        "type": "input_audio_buffer.append",
        "audio": BASE64_STANDARD.encode(pcm16_le),
    })
}

/// Encodes an OpenAI Realtime `response.cancel` event for immediate barge-in playback cutoff.
pub fn encode_response_cancel() -> Value {
    json!({ "type": "response.cancel" })
}

/// Encodes a `conversation.item.create` text message event.
pub fn encode_user_text_item(text: &str) -> Value {
    json!({
        "type": "conversation.item.create",
        "item": {
            "type": "message",
            "role": "user",
            "content": [{
                "type": "input_text",
                "text": text,
            }]
        }
    })
}

/// Encodes a `conversation.item.create` JPEG image item (only sent when screen frames enabled).
pub fn encode_screen_frame_item(jpeg_bytes: &[u8]) -> Value {
    json!({
        "type": "conversation.item.create",
        "item": {
            "type": "message",
            "role": "user",
            "content": [{
                "type": "input_image",
                "image_url": format!("data:image/jpeg;base64,{}", BASE64_STANDARD.encode(jpeg_bytes)),
            }]
        }
    })
}

/// Encodes a `conversation.item.create` `function_call_output` event returning a tool result.
pub fn encode_tool_result_item(call_id: &str, result: &Value) -> Value {
    let output = serde_json::to_string(result).unwrap_or_else(|_| "{}".to_owned());
    json!({
        "type": "conversation.item.create",
        "item": {
            "type": "function_call_output",
            "call_id": call_id,
            "output": output,
        }
    })
}

/// Encodes a `response.create` event to trigger spoken/text model output.
pub fn encode_response_create() -> Value {
    json!({ "type": "response.create" })
}

/// Parses one raw OpenAI Realtime server event JSON frame into zero or more [`LiveTalkerEvent`]s.
pub fn parse_server_event(raw: &str) -> VoiceResult<Vec<LiveTalkerEvent>> {
    let value: Value = serde_json::from_str(raw)
        .map_err(|err| VoiceError::Asr(format!("invalid OpenAI Realtime JSON frame: {err}")))?;
    let event_type = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut events = Vec::new();

    match event_type {
        "session.created" | "session.updated" => {
            events.push(LiveTalkerEvent::Listening);
        }
        "input_audio_buffer.speech_started" => {
            events.push(LiveTalkerEvent::BargedIn);
        }
        "conversation.item.input_audio_transcription.completed" => {
            if let Some(transcript) = value
                .get("transcript")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
            {
                events.push(LiveTalkerEvent::UserTranscript {
                    text: transcript.to_owned(),
                    is_final: true,
                });
                if is_stop_phrase(transcript) {
                    events.push(LiveTalkerEvent::StoppedByVoice);
                }
            }
        }
        "response.audio_transcript.delta"
        | "response.output_audio_transcript.delta"
        | "response.text.delta"
        | "response.output_text.delta" => {
            if let Some(delta) = value
                .get("delta")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
            {
                events.push(LiveTalkerEvent::AssistantText {
                    text: delta.to_owned(),
                    is_final: false,
                });
            }
        }
        "response.audio_transcript.done" | "response.output_audio_transcript.done" => {
            if let Some(text) = value
                .get("transcript")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
            {
                events.push(LiveTalkerEvent::AssistantText {
                    text: text.to_owned(),
                    is_final: true,
                });
            }
        }
        "response.text.done" | "response.output_text.done" => {
            if let Some(text) = value
                .get("text")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
            {
                events.push(LiveTalkerEvent::AssistantText {
                    text: text.to_owned(),
                    is_final: true,
                });
            }
        }
        "response.audio.delta" | "response.output_audio.delta" => {
            if let Some(b64) = value.get("delta").and_then(Value::as_str)
                && let Ok(bytes) = BASE64_STANDARD.decode(b64)
            {
                events.push(LiveTalkerEvent::AssistantAudioPcm24k(bytes));
            }
        }
        "response.function_call_arguments.done" => {
            let call_id = value
                .get("call_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let name = value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if !name.is_empty() {
                let arguments = match value.get("arguments") {
                    Some(Value::String(raw_args)) => {
                        serde_json::from_str::<Value>(raw_args).unwrap_or_else(|_| json!({}))
                    }
                    Some(other) => other.clone(),
                    None => json!({}),
                };
                events.push(LiveTalkerEvent::ToolCall {
                    call_id,
                    name,
                    arguments,
                });
            }
        }
        "error" => {
            let message = value
                .get("error")
                .and_then(|err| err.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("OpenAI Realtime server error")
                .to_owned();
            events.push(LiveTalkerEvent::Error { message });
        }
        _ => {}
    }

    Ok(events)
}

/// OpenAI Realtime full-duplex talker backend.
pub struct OpenAiRealtimeBackend {
    base_url: String,
    model_override: Option<String>,
    endpoint_url: String,
    transport: Arc<dyn LiveFrameTransport>,
    session: CloudLiveSession,
}

impl fmt::Debug for OpenAiRealtimeBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiRealtimeBackend")
            .field("endpoint_url", &self.endpoint_url)
            .field("api_key", self.session.api_key())
            .finish_non_exhaustive()
    }
}

impl OpenAiRealtimeBackend {
    /// Creates an OpenAI Realtime backend using the default WebSocket transport and endpoint.
    pub fn new(api_key: SecretApiKey) -> Self {
        Self::with_transport(api_key, None, None, Arc::new(TungsteniteWsTransport))
    }

    /// Creates an OpenAI Realtime backend with custom endpoint, model, and injectable transport.
    pub fn with_transport(
        api_key: SecretApiKey,
        endpoint_url: Option<&str>,
        model: Option<&str>,
        transport: Arc<dyn LiveFrameTransport>,
    ) -> Self {
        let base_url = endpoint_url
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(OPENAI_REALTIME_WS_URL)
            .to_owned();
        let model_override = model
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let endpoint_url = build_endpoint_url(Some(&base_url), model_override.as_deref())
            .unwrap_or_else(|_| base_url.clone());
        Self {
            base_url,
            model_override,
            endpoint_url,
            transport,
            session: CloudLiveSession::new("openai_realtime", "OpenAI Realtime", api_key),
        }
    }

    /// Returns the configured endpoint URL (never contains the API key).
    pub fn endpoint_url(&self) -> &str {
        &self.endpoint_url
    }
}

#[async_trait]
impl LiveTalkerBackend for OpenAiRealtimeBackend {
    fn provider(&self) -> LiveTalkerProvider {
        LiveTalkerProvider::OpenAiRealtime
    }

    async fn connect(
        &mut self,
        config: LiveTalkerConfig,
    ) -> VoiceResult<broadcast::Receiver<LiveTalkerEvent>> {
        let effective_model = config
            .model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or(self.model_override.as_deref());
        let validated_url = build_endpoint_url(Some(&self.base_url), effective_model)
            .map_err(|err| self.session.scrub_error(err))?;
        self.endpoint_url = validated_url.clone();
        let headers = build_auth_headers(self.session.api_key());
        let (session, inbound_rx) = self
            .transport
            .connect(&validated_url, headers)
            .await
            .map_err(|err| self.session.scrub_error(err))?;

        let update_json =
            serde_json::to_string(&encode_session_update(&config)).map_err(|err| {
                VoiceError::Audio(format!("failed to encode session.update frame: {err}"))
            })?;
        session
            .send_text_frame(update_json)
            .await
            .map_err(|err| self.session.scrub_error(err))?;

        let rx = self
            .session
            .activate(
                session,
                inbound_rx,
                config.enable_screen_frames,
                parse_server_event,
            )
            .await;

        Ok(rx)
    }

    async fn send_audio_pcm16(&self, pcm16_le: &[u8], _sample_rate_hz: u32) -> VoiceResult<()> {
        self.session.send_json(encode_audio_append(pcm16_le)).await
    }

    async fn send_screen_frame_jpeg(&self, jpeg_bytes: &[u8]) -> VoiceResult<()> {
        self.session.ensure_screen_frames_enabled().await?;
        self.session
            .send_json(encode_screen_frame_item(jpeg_bytes))
            .await
    }

    async fn send_text(&self, text: &str) -> VoiceResult<()> {
        self.session
            .send_json_sequence(&[encode_user_text_item(text), encode_response_create()])
            .await
    }

    async fn send_tool_result(&self, call_id: &str, _name: &str, result: Value) -> VoiceResult<()> {
        self.session
            .send_json_sequence(&[
                encode_tool_result_item(call_id, &result),
                encode_response_create(),
            ])
            .await
    }

    async fn interrupt_playback(&self) -> VoiceResult<()> {
        self.session.send_json(encode_response_cancel()).await?;
        self.session.emit_event(LiveTalkerEvent::BargedIn);
        Ok(())
    }

    async fn close(&mut self) -> VoiceResult<()> {
        self.session.close().await
    }
}
