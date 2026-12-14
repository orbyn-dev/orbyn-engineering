//! Secret-redacted `orbynd` credentials and strict loopback URL validation.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

use thiserror::Error;
use url::{Host, Url};
use zeroize::Zeroizing;

/// HTTP header name carrying the optional person key for person-class `orbynd` routes.
pub const PERSON_KEY_HEADER: &str = "x-orbyn-person";

/// Error returned when a supplied `orbynd` base URL is not a strict loopback `http` origin.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum OriginError {
    #[error("invalid orbynd URL: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("orbynd URL must use http scheme")]
    NonHttpScheme,
    #[error("orbynd URL must not embed credentials")]
    EmbeddedCredentials,
    #[error("orbynd URL must target loopback (127.0.0.1, localhost, or [::1])")]
    NonLoopbackHost,
    #[error("orbynd URL must specify an explicit port")]
    MissingPort,
}

/// Validates that `raw_url` is an `http` URL targeting loopback (`127.0.0.1`, `localhost`,
/// or `[::1]`) with an explicit port and no embedded credentials.
pub fn validate_loopback_http_url(raw_url: &str) -> Result<Url, OriginError> {
    let parsed = Url::parse(raw_url)?;
    if parsed.scheme() != "http" {
        return Err(OriginError::NonHttpScheme);
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(OriginError::EmbeddedCredentials);
    }
    let is_loopback = match parsed.host() {
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(addr)) => addr == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(addr)) => addr == Ipv6Addr::LOCALHOST,
        None => false,
    };
    if !is_loopback {
        return Err(OriginError::NonLoopbackHost);
    }
    if parsed.port().is_none() {
        return Err(OriginError::MissingPort);
    }
    Ok(parsed)
}

/// Zeroizing bearer token and optional person key for authenticating with `orbynd`.
///
/// Both fields are wiped on drop and redacted in [`fmt::Debug`].
#[derive(Clone)]
pub struct AuthCredentials {
    token: Zeroizing<String>,
    person_key: Option<Zeroizing<String>>,
}

impl AuthCredentials {
    /// Creates credentials from a bearer token and an optional person key.
    pub fn new(token: impl Into<String>, person_key: Option<String>) -> Self {
        let person_key = person_key.filter(|k| !k.is_empty()).map(Zeroizing::new);
        Self {
            token: Zeroizing::new(token.into()),
            person_key,
        }
    }

    /// Returns the bearer token slice for HTTP header construction.
    pub fn token(&self) -> &str {
        self.token.as_str()
    }

    /// Returns the optional person key slice for the `x-orbyn-person` header.
    pub fn person_key(&self) -> Option<&str> {
        self.person_key.as_deref().map(String::as_str)
    }

    /// Returns `true` when a person key is present.
    pub fn has_person_key(&self) -> bool {
        self.person_key.is_some()
    }
}

impl fmt::Debug for AuthCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthCredentials")
            .field("token", &"[redacted]")
            .field(
                "person_key",
                &self.person_key.as_ref().map(|_| "[redacted]"),
            )
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_token_and_person_key() {
        let creds =
            AuthCredentials::new("super-secret-bearer-token", Some("ultra-secret-pk".into()));
        let formatted = format!("{creds:?}");
        assert!(!formatted.contains("super-secret-bearer-token"));
        assert!(!formatted.contains("ultra-secret-pk"));
        assert!(formatted.contains("[redacted]"));
    }

    #[test]
    fn loopback_validator_accepts_loopback_and_rejects_external() {
        assert!(validate_loopback_http_url("http://127.0.0.1:4242").is_ok());
        assert!(validate_loopback_http_url("http://localhost:4242").is_ok());
        assert!(validate_loopback_http_url("http://[::1]:4242").is_ok());

        for bad in [
            "https://127.0.0.1:4242",
            "http://example.com:4242",
            "http://192.168.1.5:4242",
            "http://127.0.0.2:4242",
            "http://127.0.0.1",
            "http://user:pass@127.0.0.1:4242",
            "file:///tmp/orbynd",
        ] {
            assert!(
                validate_loopback_http_url(bad).is_err(),
                "expected rejection for {bad}"
            );
        }
    }
}
