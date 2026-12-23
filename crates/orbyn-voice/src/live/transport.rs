//! WebSocket/frame transport boundary, URL security validation, and lifecycle-managed
//! `tokio-tungstenite` sessions for cloud Live Talker backends.

use std::sync::Mutex;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};

use crate::error::{VoiceError, VoiceResult};

/// Validates a Live Talker WebSocket endpoint URL:
/// - Rejects any `?key=` / `&key=` query parameter so API keys never enter URLs or logs.
/// - Permits `wss://` for any host.
/// - Permits plaintext `ws://` ONLY for loopback hosts (`localhost`, `127.0.0.1`, `[::1]`).
pub fn validate_live_ws_url(url: &str) -> VoiceResult<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(VoiceError::RuntimeUnavailable {
            engine: "live_websocket".to_owned(),
            detail: "WebSocket endpoint URL must not be empty.".to_owned(),
        });
    }

    if let Some((_, query)) = trimmed.split_once('?') {
        for pair in query.split('&') {
            let key_name = pair.split('=').next().unwrap_or_default();
            if key_name.eq_ignore_ascii_case("key") || key_name.eq_ignore_ascii_case("api_key") {
                return Err(VoiceError::RuntimeUnavailable {
                    engine: "live_websocket".to_owned(),
                    detail: "API keys must be sent via auth headers, never in URL query strings."
                        .to_owned(),
                });
            }
        }
    }

    if trimmed.starts_with("wss://") {
        return Ok(trimmed.to_owned());
    }

    if let Some(rest) = trimmed.strip_prefix("ws://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host = if authority.starts_with('[') {
            authority
                .split(']')
                .next()
                .map(|h| format!("{h}]"))
                .unwrap_or_default()
        } else {
            authority
                .split(':')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
        };
        if matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]") {
            return Ok(trimmed.to_owned());
        }
        return Err(VoiceError::RuntimeUnavailable {
            engine: "live_websocket".to_owned(),
            detail: "Plaintext ws:// is permitted only for loopback hosts; use wss:// for remote endpoints."
                .to_owned(),
        });
    }

    Err(VoiceError::RuntimeUnavailable {
        engine: "live_websocket".to_owned(),
        detail: "Live Talker endpoint URL must use wss:// (or loopback ws://).".to_owned(),
    })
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

type WsTaskPair = (Option<JoinHandle<()>>, Option<JoinHandle<()>>);

struct TungsteniteFrameSession {
    outbound_tx: mpsc::UnboundedSender<Option<String>>,
    tasks: Mutex<WsTaskPair>,
}

impl TungsteniteFrameSession {
    fn abort_tasks(&self) {
        if let Ok(mut guard) = self.tasks.lock() {
            if let Some(writer) = guard.0.take() {
                writer.abort();
            }
            if let Some(reader) = guard.1.take() {
                reader.abort();
            }
        }
    }
}

impl Drop for TungsteniteFrameSession {
    fn drop(&mut self) {
        let _ = self.outbound_tx.send(None);
        self.abort_tasks();
    }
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
        self.abort_tasks();
        Ok(())
    }
}

/// Live WebSocket transport backed by workspace `tokio-tungstenite` with `rustls-tls-webpki-roots`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TungsteniteWsTransport;

#[async_trait]
impl LiveFrameTransport for TungsteniteWsTransport {
    async fn connect(
        &self,
        url: &str,
        headers: Vec<(String, String)>,
    ) -> VoiceResult<(Box<dyn LiveFrameSession>, mpsc::UnboundedReceiver<String>)> {
        let validated_url = validate_live_ws_url(url)?;
        let mut request =
            validated_url
                .into_client_request()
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

        let writer_handle = tokio::spawn(async move {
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

        let reader_handle = tokio::spawn(async move {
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
            Box::new(TungsteniteFrameSession {
                outbound_tx,
                tasks: Mutex::new((Some(writer_handle), Some(reader_handle))),
            }),
            inbound_rx,
        ))
    }
}
