//! Loopback HTTP transport delivering signed desktop live-voice events to local `orbynd`.

use std::fmt::Write as _;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PostOutcome {
    Ok,
    SessionEnded,
    TransientError,
}

pub(super) trait LiveDaemonTransport: Send + Sync {
    fn post_json(&self, path: &str, body: &str) -> PostOutcome;

    fn stop_session(&self, session_id: &str) {
        let body = serde_json::json!({"expected_session_id": session_id});
        let _ = self.post_json("/api/voice/live/stop-session", &body.to_string());
    }

    fn send_final(&self, session_id: &str, text: &str) -> orbyn_voice::VoiceResult<PostOutcome> {
        use base64::Engine as _;
        // Construct once, outside the transport's keep-alive reconnect loop.
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| {
            orbyn_voice::VoiceError::Audio("Cannot identify the spoken turn.".into())
        })?;
        let request_id = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random);
        let body = serde_json::json!({
            "text": text, "is_final": true, "session_id": session_id, "request_id": request_id
        })
        .to_string();
        Ok(self.post_json("/api/voice/live/transcript", &body))
    }
}

#[derive(Debug, Clone)]
pub(super) struct DaemonEndpoint {
    addr: SocketAddr,
    host: String,
    bearer: Option<String>,
    person_key: Option<String>,
}

impl DaemonEndpoint {
    pub(super) fn from_url_and_person_key(
        url: &url::Url,
        person_key: Option<String>,
    ) -> Result<Self, String> {
        if url.scheme() != "http" {
            return Err("Local voice daemon URL must use http:// loopback.".into());
        }
        let host = url.host_str().ok_or("Daemon URL missing host.")?;
        let port = url
            .port_or_known_default()
            .ok_or("Daemon URL missing port.")?;
        let addrs = url
            .socket_addrs(|| None)
            .map_err(|e| format!("Bad daemon addr: {e}"))?;
        let addr = addrs
            .into_iter()
            .find(|a| a.ip().is_loopback())
            .ok_or("Refusing non-loopback voice daemon address.")?;
        let safe = |s: String| (!s.is_empty() && !s.contains(['\r', '\n'])).then_some(s);
        let bearer = url
            .query_pairs()
            .find(|(k, _)| k == "token")
            .and_then(|(_, v)| safe(v.into_owned()));
        Ok(Self {
            addr,
            host: format!("{host}:{port}"),
            bearer,
            person_key: person_key.and_then(safe),
        })
    }

    pub(super) fn from_app(app: &AppHandle) -> Result<Self, String> {
        let (url, key) = {
            let state = app
                .try_state::<crate::Core>()
                .ok_or("Local service is unavailable.")?;
            let guard = state
                .0
                .lock()
                .map_err(|_| "Local service lock unavailable.")?;
            let core = guard.as_ref().ok_or("Local service is not running.")?;
            (core.app_url(), core.person_key())
        };
        Self::from_url_and_person_key(&url, key)
    }
}

pub(super) struct HttpDaemonTransport(DaemonEndpoint, Mutex<Option<BufReader<TcpStream>>>);

impl HttpDaemonTransport {
    pub(super) fn new(endpoint: DaemonEndpoint) -> Self {
        Self(endpoint, Mutex::new(None))
    }
}

fn drain_chunked(output: &mut dyn Write, r: &mut BufReader<TcpStream>, line: &mut String) -> bool {
    let mut total = 0usize;
    loop {
        line.clear();
        if !r
            .by_ref()
            .take(256)
            .read_line(line)
            .is_ok_and(|n| n > 0 && line.ends_with('\n'))
        {
            return false;
        }
        let Some(sz) = line
            .split(';')
            .next()
            .and_then(|h| usize::from_str_radix(h.trim(), 16).ok())
        else {
            return false;
        };
        if sz == 0 {
            let mut trailer_bytes = 0usize;
            loop {
                line.clear();
                match r.by_ref().take(1024).read_line(line) {
                    Ok(t) if t > 0 && line.ends_with('\n') => {
                        trailer_bytes += t;
                        if trailer_bytes > 4096 {
                            return false;
                        }
                        if line == "\r\n" || line == "\n" {
                            return true;
                        }
                    }
                    _ => return false,
                }
            }
        }
        total = total.saturating_add(sz);
        let mut crlf = [0u8; 2];
        if total > 65_536
            || !io::copy(&mut r.by_ref().take(sz as u64), output).is_ok_and(|n| n == sz as u64)
            || r.read_exact(&mut crlf).is_err()
            || &crlf != b"\r\n"
        {
            return false;
        }
    }
}

fn send_and_read(
    output: &mut dyn Write,
    r: &mut BufReader<TcpStream>,
    req: &[u8],
) -> Result<(u16, bool), bool> {
    r.get_mut().write_all(req).map_err(|e| {
        matches!(
            e.kind(),
            io::ErrorKind::BrokenPipe
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
        )
    })?;
    let mut line = String::with_capacity(128);
    line.clear();
    let mut hbytes = match r.by_ref().take(4096).read_line(&mut line) {
        Ok(0) => return Err(true),
        Ok(n) if !line.ends_with('\n') => {
            let _ = n;
            return Err(false);
        }
        Ok(n) => n,
        Err(e) => {
            return Err(matches!(
                e.kind(),
                io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::BrokenPipe
                    | io::ErrorKind::UnexpectedEof
            ));
        }
    };
    let code = line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or(false)?;
    let (http_10, mut len, mut chunked, mut close, mut ka) = (
        line.starts_with("HTTP/1.0"),
        None::<usize>,
        false,
        false,
        false,
    );
    let headers_done = loop {
        line.clear();
        let hn = r
            .by_ref()
            .take(4096)
            .read_line(&mut line)
            .map_err(|_| false)?;
        hbytes += hn;
        if hn == 0 || !line.ends_with('\n') || hbytes > 16_384 {
            return Err(false);
        }
        if line == "\r\n" || line == "\n" {
            break true;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse::<usize>().ok();
            } else if k.trim().eq_ignore_ascii_case("transfer-encoding") {
                chunked |= v.to_ascii_lowercase().contains("chunked");
            } else if k.trim().eq_ignore_ascii_case("connection") {
                let l = v.to_ascii_lowercase();
                (close, ka) = (close || l.contains("close"), ka || l.contains("keep-alive"));
            }
        }
    };
    let mut keep_alive = headers_done && !close && (!http_10 || ka) && !matches!(code, 100..=199);
    if !matches!(code, 100..=199 | 204 | 304) {
        keep_alive &= if chunked {
            drain_chunked(output, r, &mut line)
        } else {
            len.is_some_and(|n| {
                n <= 65_536
                    && io::copy(&mut r.by_ref().take(n as u64), output).is_ok_and(|d| d == n as u64)
            })
        };
    }
    Ok((code, keep_alive))
}

impl LiveDaemonTransport for HttpDaemonTransport {
    fn post_json(&self, path: &str, body: &str) -> PostOutcome {
        self.request("POST", path, body, &mut io::sink())
    }
}

impl HttpDaemonTransport {
    pub(super) fn session_active(&self, expected: &str) -> Option<bool> {
        let mut bytes = Vec::new();
        if self.request("GET", "/api/voice/live/status", "", &mut bytes) != PostOutcome::Ok {
            return None;
        }
        let status: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        Some(status["active"].as_bool()? && status["session_id"].as_str()? == expected)
    }

    fn request(&self, method: &str, path: &str, body: &str, output: &mut dyn Write) -> PostOutcome {
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nAccept: application/json\r\nConnection: keep-alive\r\n",
            self.0.host,
            body.len()
        );
        if let Some(ref tok) = self.0.bearer {
            let _ = write!(req, "Authorization: Bearer {tok}\r\n");
        }
        if let Some(ref key) = self.0.person_key {
            let _ = write!(req, "x-orbyn-person: {key}\r\n");
        }
        req.push_str("\r\n");
        req.push_str(body);
        let io = Duration::from_millis(400);
        let mut slot = self.1.lock().unwrap_or_else(PoisonError::into_inner);
        for _ in 0..2 {
            let reused = slot.is_some();
            let mut reader = match slot.take() {
                Some(r) => r,
                None => {
                    let Ok(s) = TcpStream::connect_timeout(&self.0.addr, io) else {
                        return PostOutcome::TransientError;
                    };
                    let _ = (
                        s.set_nodelay(true),
                        s.set_write_timeout(Some(io)),
                        s.set_read_timeout(Some(Duration::from_millis(1500))),
                    );
                    BufReader::new(s)
                }
            };
            match send_and_read(output, &mut reader, req.as_bytes()) {
                Ok((code, keep_alive)) => {
                    if keep_alive {
                        *slot = Some(reader);
                    }
                    return match code {
                        200..=299 => PostOutcome::Ok,
                        400 | 401 | 403 | 404 => PostOutcome::SessionEnded,
                        _ => PostOutcome::TransientError,
                    };
                }
                Err(true) if reused => continue,
                Err(_) => return PostOutcome::TransientError,
            }
        }
        PostOutcome::TransientError
    }
}
