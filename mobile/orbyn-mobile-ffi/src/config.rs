use std::fmt;
use std::time::Duration;

use reqwest::header::HeaderValue;
use url::{Host, Url};
use zeroize::Zeroizing;

use crate::error::MobileError;

/// Default timeout for unary HTTP API requests.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Default timeout for establishing an SSE connection.
pub const DEFAULT_STREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Maximum allowed timeout for unary HTTP API requests.
pub const MAX_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
/// Maximum allowed timeout for establishing an SSE connection.
pub const MAX_STREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(120);

/// Validated connection configuration for [`crate::MobileClient`].
#[derive(Clone)]
pub struct MobileConfig {
    endpoint: Url,
    token: Zeroizing<String>,
    person_key: Option<Zeroizing<String>>,
    request_timeout: Duration,
    stream_connect_timeout: Duration,
}

impl fmt::Debug for MobileConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MobileConfig")
            .field("endpoint", &self.endpoint.as_str())
            .field("token", &"<redacted>")
            .field(
                "person_key",
                &self.person_key.as_ref().map(|_| "<redacted>"),
            )
            .field("request_timeout", &self.request_timeout)
            .field("stream_connect_timeout", &self.stream_connect_timeout)
            .finish()
    }
}

impl MobileConfig {
    /// Creates a new validated configuration with default timeouts and no person key.
    pub fn new(endpoint: &str, token: impl Into<String>) -> Result<Self, MobileError> {
        let endpoint = validate_endpoint_url(endpoint)?;
        let token = validate_secret(token.into(), "bearer token")?;

        Ok(Self {
            endpoint,
            token,
            person_key: None,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            stream_connect_timeout: DEFAULT_STREAM_CONNECT_TIMEOUT,
        })
    }

    /// Attaches a desktop-issued person key (`x-orbyn-person`) for person-gated write routes.
    pub fn with_person_key(mut self, key: impl Into<String>) -> Result<Self, MobileError> {
        self.person_key = Some(validate_secret(key.into(), "person key")?);
        Ok(self)
    }

    /// Removes any configured person key.
    pub fn clear_person_key(mut self) -> Self {
        self.person_key = None;
        self
    }

    /// Sets a bounded unary request timeout (`> 0` and `<= 300s`).
    pub fn with_request_timeout(mut self, timeout: Duration) -> Result<Self, MobileError> {
        validate_timeout(timeout, MAX_REQUEST_TIMEOUT, "request_timeout")?;
        self.request_timeout = timeout;
        Ok(self)
    }

    /// Sets a bounded SSE connect timeout (`> 0` and `<= 120s`).
    pub fn with_stream_connect_timeout(mut self, timeout: Duration) -> Result<Self, MobileError> {
        validate_timeout(
            timeout,
            MAX_STREAM_CONNECT_TIMEOUT,
            "stream_connect_timeout",
        )?;
        self.stream_connect_timeout = timeout;
        Ok(self)
    }

    /// Returns the validated base endpoint URL.
    pub fn endpoint(&self) -> &Url {
        &self.endpoint
    }

    /// Returns whether a person key is configured.
    pub fn has_person_key(&self) -> bool {
        self.person_key.is_some()
    }

    /// Returns the configured unary request timeout.
    pub fn request_timeout(&self) -> Duration {
        self.request_timeout
    }

    /// Returns the configured SSE connect timeout.
    pub fn stream_connect_timeout(&self) -> Duration {
        self.stream_connect_timeout
    }

    pub(crate) fn token(&self) -> &str {
        self.token.as_str()
    }

    pub(crate) fn person_key(&self) -> Option<&str> {
        self.person_key.as_deref().map(String::as_str)
    }
}

/// Validates that `raw` is a safe Orbyn service base URL.
///
/// Allows `https://` for any host, and `http://` strictly for loopback hosts
/// (`localhost`, `127.0.0.1`, `::1`, `[::1]`). Rejects userinfo, query strings,
/// fragments, and control characters.
pub fn validate_endpoint_url(raw: &str) -> Result<Url, MobileError> {
    if raw.chars().any(char::is_control) {
        return Err(MobileError::InvalidEndpoint(
            "endpoint URL must not contain control characters".to_owned(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(MobileError::InvalidEndpoint(
            "endpoint URL must not be empty".to_owned(),
        ));
    }

    let url = Url::parse(trimmed)
        .map_err(|err| MobileError::InvalidEndpoint(format!("invalid URL syntax: {err}")))?;

    if !url.username().is_empty() || url.password().is_some() {
        return Err(MobileError::InvalidEndpoint(
            "endpoint URL must not contain embedded credentials".to_owned(),
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(MobileError::InvalidEndpoint(
            "endpoint URL must not contain query parameters or fragments".to_owned(),
        ));
    }

    match url.scheme() {
        "https" => {
            if url.host().is_none() {
                return Err(MobileError::InvalidEndpoint(
                    "https endpoint URL must include a host".to_owned(),
                ));
            }
        }
        "http" => {
            if !is_loopback_host(&url) {
                return Err(MobileError::InvalidEndpoint(
                    "cleartext http:// is only allowed for loopback hosts (localhost, 127.0.0.1, ::1)"
                        .to_owned(),
                ));
            }
        }
        other => {
            return Err(MobileError::InvalidEndpoint(format!(
                "unsupported URL scheme '{other}'; expected https or loopback http"
            )));
        }
    }

    Ok(url)
}

fn is_loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn validate_secret(raw: String, label: &str) -> Result<Zeroizing<String>, MobileError> {
    if raw.trim().is_empty() {
        return Err(MobileError::InvalidArgument(format!(
            "{label} must not be blank"
        )));
    }
    if raw.chars().any(char::is_control) {
        return Err(MobileError::InvalidArgument(format!(
            "{label} must not contain control characters"
        )));
    }
    HeaderValue::from_str(&raw).map_err(|_| {
        MobileError::InvalidArgument(format!("{label} contains invalid HTTP header bytes"))
    })?;
    Ok(Zeroizing::new(raw))
}

fn validate_timeout(timeout: Duration, max: Duration, label: &str) -> Result<(), MobileError> {
    if timeout.is_zero() || timeout > max {
        return Err(MobileError::InvalidArgument(format!(
            "{label} must be > 0s and <= {}s",
            max.as_secs()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_https_and_loopback_http_endpoints() {
        for valid in [
            "https://orbyn.example.com",
            "https://box.tailnet.ts.net:8443/prefix",
            "http://localhost:7474",
            "http://127.0.0.1:8080",
            "http://[::1]:9000",
        ] {
            let cfg = MobileConfig::new(valid, "tok-123").expect("valid endpoint");
            assert!(!cfg.endpoint().as_str().is_empty());
        }
    }

    #[test]
    fn rejects_non_loopback_http_and_malformed_endpoints() {
        for invalid in [
            "http://example.com",
            "http://192.168.1.50:8080",
            "http://localhost.evil.test:8080",
            "http://0.0.0.0:8080",
            "https://user:pass@example.com",
            "https://example.com?token=abc",
            "https://example.com#frag",
            "ws://localhost:8080",
            "https://example.com\n",
            "   ",
        ] {
            let err = MobileConfig::new(invalid, "tok-123").expect_err("should reject");
            assert!(
                matches!(err, MobileError::InvalidEndpoint(_)),
                "{invalid}: {err:?}"
            );
        }
    }

    #[test]
    fn rejects_blank_and_control_char_secrets() {
        assert!(matches!(
            MobileConfig::new("https://example.com", "   "),
            Err(MobileError::InvalidArgument(_))
        ));
        assert!(matches!(
            MobileConfig::new("https://example.com", "tok\r\ninjected"),
            Err(MobileError::InvalidArgument(_))
        ));
        let cfg = MobileConfig::new("https://example.com", "tok-123").expect("valid");
        assert!(matches!(
            cfg.with_person_key("key\nbad"),
            Err(MobileError::InvalidArgument(_))
        ));
    }

    #[test]
    fn debug_redacts_token_and_person_key() {
        let cfg = MobileConfig::new("https://example.com", "super-secret-bearer")
            .expect("valid")
            .with_person_key("super-secret-person-key")
            .expect("valid key");
        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("super-secret-bearer"), "{rendered}");
        assert!(!rendered.contains("super-secret-person-key"), "{rendered}");
        assert!(rendered.contains("<redacted>"), "{rendered}");
        assert!(rendered.contains("https://example.com/"), "{rendered}");
    }
}
