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
        if is_loopback_authority(authority) {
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

fn is_loopback_authority(authority: &str) -> bool {
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let Some((bracketed, after)) = rest.split_once(']') else {
            return false;
        };
        let port = match after {
            "" => None,
            s => match s.strip_prefix(':') {
                Some(p) => Some(p),
                None => return false,
            },
        };
        (format!("[{}]", bracketed.to_ascii_lowercase()), port)
    } else if let Some((h, port_str)) = authority.split_once(':') {
        (h.to_ascii_lowercase(), Some(port_str))
    } else {
        (authority.to_ascii_lowercase(), None)
    };
    if port.is_some_and(|p| {
        p.is_empty()
            || p.starts_with('0')
            || !p.bytes().all(|b| b.is_ascii_digit())
            || p.parse::<u16>().is_err()
    }) {
        return false;
    }
    matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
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
        let (writer, reader) = match self.tasks.lock() {
            Ok(mut guard) => (guard.0.take(), guard.1.take()),
            Err(_) => (None, None),
        };
        if let Some(mut writer) = writer
            && tokio::time::timeout(std::time::Duration::from_millis(500), &mut writer)
                .await
                .is_err()
        {
            writer.abort();
        }
        if let Some(reader) = reader {
            reader.abort();
        }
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

#[cfg(test)]
mod tests {
    use super::validate_live_ws_url;

    #[test]
    fn validate_live_ws_url_rejects_userinfo_and_malformed_loopback_authorities() {
        for bypass in [
            "ws://localhost:80@evil.com/path",
            "ws://localhost@evil.com",
            "ws://127.0.0.1:1@evil.com",
            "ws://[::1]@evil.com",
            "ws://[::1]evil.com/path",
            "ws://user:pass@localhost:8080/x",
            "ws://localhost:notaport/x",
            "ws://localhost:/x",
            "ws://localhost:0/x",
            "ws://localhost:08080/x",
            "ws://localhost:99999/x",
            "ws://localhost\\@evil.com/",
            "ws://[::1%25eth0]:8080/",
            "ws://localhost./",
            "WS://localhost/x",
        ] {
            assert!(validate_live_ws_url(bypass).is_err(), "{bypass}");
        }
        for valid in [
            "ws://localhost:8080/x",
            "ws://127.0.0.1/x",
            "ws://[::1]:9000/x",
            "ws://[::1]/x",
            "wss://example.com/v1/live",
        ] {
            assert_eq!(validate_live_ws_url(valid).unwrap(), valid);
        }
    }

    #[tokio::test]
    async fn tungstenite_session_close_flushes_websocket_close_frame() {
        use super::{LiveFrameTransport, TungsteniteWsTransport};
        use futures_util::StreamExt as _;
        use tokio::net::TcpListener;
        use tokio_tungstenite::tungstenite::Message;

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept");
            let mut ws = tokio_tungstenite::accept_async(tcp)
                .await
                .expect("handshake");
            ws.next().await
        });

        let url = format!("ws://127.0.0.1:{}/live", addr.port());
        let (session, _rx) = TungsteniteWsTransport
            .connect(&url, Vec::new())
            .await
            .expect("connect");
        session.close().await.expect("close");

        let frame = tokio::time::timeout(std::time::Duration::from_secs(2), server)
            .await
            .expect("server timely")
            .expect("server join");
        assert!(
            matches!(frame, Some(Ok(Message::Close(_)))),
            "expected graceful WebSocket Close frame, got {frame:?}"
        );
    }
}
