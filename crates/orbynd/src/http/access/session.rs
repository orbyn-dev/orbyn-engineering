use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, header};
use orbyn_core::util::{random_token, secrets_match, sha256_hex};

use super::Access;

const SESSION_COOKIE: &str = "orbyn_session";
const SESSION_LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);

pub(super) struct Remote {
    pub(super) key_sha256: String,
    pub(super) sessions: Mutex<HashMap<String, Instant>>,
}

impl Access {
    pub(super) fn host_allowed(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        let name = host_name(&host);
        matches!(name, "localhost" | "127.0.0.1" | "[::1]")
            || self.allowed_hosts.iter().any(|allowed| {
                *allowed == host || (!allowed.contains(':') && allowed.as_str() == name)
            })
    }

    pub(super) fn token_valid(&self, candidate: &str) -> bool {
        secrets_match(candidate, &self.token_sha256)
    }

    /// Who holds this request: a digest of the credential that `authorized` accepted (the bearer token, else the remote session),
    /// never of a header the request merely carries. A stream is bound to this, so a caller cannot take a new identity, and with
    /// it a new stream allowance, by adding a made-up header beside a valid cookie. `None` when no credential of these two holds.
    pub fn credential_id(&self, headers: &HeaderMap) -> Option<String> {
        let bearer = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        if bearer.is_some_and(|token| self.token_valid(token)) {
            return Some("bearer".to_owned());
        }
        if self.cookie_valid(headers) {
            return cookie_value(headers)
                .map(|value| format!("session:{}", sha256_hex(value.as_bytes())));
        }
        None
    }

    pub(super) fn cookie_valid(&self, headers: &HeaderMap) -> bool {
        let Some(remote) = &self.remote else {
            return false;
        };
        let Some(value) = cookie_value(headers) else {
            return false;
        };
        let digest = sha256_hex(value.as_bytes());
        let mut sessions = remote
            .sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        sessions.retain(|_, expires| *expires > Instant::now());
        sessions.contains_key(&digest)
    }

    /// Exchanges the remote access key for a session. `None` means refused.
    pub fn open_session(&self, key: &str) -> Option<String> {
        let remote = self.remote.as_ref()?;
        if !secrets_match(key, &remote.key_sha256) {
            return None;
        }
        let session = random_token().ok()?;
        remote
            .sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                sha256_hex(session.as_bytes()),
                Instant::now() + SESSION_LIFETIME,
            );
        Some(session)
    }

    pub fn session_cookie(session: &str, secure: bool) -> String {
        format!(
            "{SESSION_COOKIE}={session}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{}",
            SESSION_LIFETIME.as_secs(),
            if secure { "; Secure" } else { "" }
        )
    }
}

/// The host without its port, keeping IPv6 brackets.
pub(super) fn host_name(host: &str) -> &str {
    if host.starts_with('[') {
        return host.split_inclusive(']').next().unwrap_or(host);
    }
    host.split(':').next().unwrap_or(host)
}

fn cookie_value(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(&format!("{SESSION_COOKIE}=")))
}
