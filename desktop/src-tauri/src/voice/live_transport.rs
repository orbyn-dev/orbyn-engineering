//! Loopback HTTP transport delivering signed desktop live-voice events to local `orbynd`.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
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

pub(super) struct HttpDaemonTransport(pub(super) DaemonEndpoint);

impl LiveDaemonTransport for HttpDaemonTransport {
    fn post_json(&self, path: &str, body: &str) -> PostOutcome {
        let io = Duration::from_millis(400);
        let Ok(mut s) = TcpStream::connect_timeout(&self.0.addr, io) else {
            return PostOutcome::TransientError;
        };
        let _ = s.set_write_timeout(Some(io));
        let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
        let mut req = format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nAccept: application/json\r\nConnection: close\r\n",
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
        let mut resp = Vec::new();
        if s.write_all(req.as_bytes()).is_err() || s.take(16_384).read_to_end(&mut resp).is_err() {
            return PostOutcome::TransientError;
        }
        let code = std::str::from_utf8(&resp).ok().and_then(|t| {
            t.lines()
                .next()?
                .split_whitespace()
                .nth(1)?
                .parse::<u16>()
                .ok()
        });
        match code {
            Some(200..=299) => PostOutcome::Ok,
            Some(400 | 401 | 403 | 404) => PostOutcome::SessionEnded,
            _ => PostOutcome::TransientError,
        }
    }
}
