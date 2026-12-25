//! Pure provider profile, route validation, and run-admission contract.
//!
//! Zero network, OS, or storage dependencies. No type in this module carries raw
//! credential values.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Wire protocol spoken by a direct provider profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderProtocol {
    OpenAiResponses,
    OpenAiChatCompletions,
    AnthropicMessages,
}

/// Authentication mode for a direct provider profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    NoneLocalTrusted,
    BearerKey,
    AnthropicApiKey,
}

/// Observed verification state of a provider profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationState {
    Configured,
    Reachable,
    TextVerified,
    ToolsVerified,
    Restricted,
}

/// Declared vs. observed capability snapshot for a provider profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilitySnapshot {
    pub declared_tools: bool,
    pub observed_tools: Option<bool>,
    pub declared_streaming: bool,
    pub observed_streaming: Option<bool>,
    pub max_context_tokens: Option<u64>,
    pub version: u32,
}

impl Default for CapabilitySnapshot {
    fn default() -> Self {
        Self {
            declared_tools: false,
            observed_tools: None,
            declared_streaming: false,
            observed_streaming: None,
            max_context_tokens: None,
            version: 1,
        }
    }
}

impl CapabilitySnapshot {
    /// Returns `true` ONLY when verification reached [`VerificationState::ToolsVerified`]
    /// AND `observed_tools == Some(true)`. Never enables tools solely because
    /// `declared_tools` is `true`.
    pub fn tools_verified(&self, state: VerificationState) -> bool {
        state == VerificationState::ToolsVerified && self.observed_tools == Some(true)
    }
}

/// Pure, serializable direct provider profile definition.
///
/// Contains NO raw secrets; keyed profiles reference credentials strictly via
/// `credential_ref`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProfile {
    pub profile_id: String,
    pub revision: u64,
    pub name: String,
    pub protocol: ProviderProtocol,
    pub base_url: String,
    pub normalized_route: String,
    pub auth_mode: AuthMode,
    pub credential_ref: Option<String>,
    pub model_id: String,
    pub capabilities: CapabilitySnapshot,
    pub verification: VerificationState,
    pub explicit_local_trust: bool,
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
}

/// Immutable provider plan pinned once at run admission.
///
/// Contains NO raw secrets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmittedProviderPlan {
    pub profile_id: String,
    pub revision: u64,
    pub protocol: ProviderProtocol,
    pub normalized_route: String,
    pub auth_mode: AuthMode,
    pub credential_ref: Option<String>,
    pub requested_model: String,
    pub capabilities: CapabilitySnapshot,
    pub capability_version: u32,
    pub tools_permitted: bool,
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
}

/// Validation errors for provider routes, profiles, redirects, and capabilities.
///
/// No variant ever carries secret values or query parameter values.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ProviderValidationError {
    #[error("provider URL is empty or malformed")]
    MalformedUrl,
    #[error("provider URL must not contain embedded userinfo")]
    EmbeddedUserinfo,
    #[error("provider URL must not contain credential-bearing query parameter '{0}'")]
    CredentialQueryParam(String),
    #[error("provider URL scheme '{0}' is not allowed")]
    DisallowedScheme(String),
    #[error("non-HTTPS provider URL requires a loopback host and explicit local trust")]
    InsecureRemoteEndpoint,
    #[error("provider model ID must not be empty")]
    EmptyModelId,
    #[error("provider profile ID must not be empty")]
    EmptyProfileId,
    #[error("no-key local auth mode requires explicit local trust on a loopback route")]
    UntrustedNoKeyAuth,
    #[error("no-key local auth mode must not carry a credential reference")]
    UnexpectedCredentialRef,
    #[error("keyed auth mode requires a non-empty credential reference")]
    MissingCredentialRef,
    #[error("redirect target does not match the admitted provider route")]
    RedirectRejected,
    #[error("tools are not verified for provider profile '{profile_id}'")]
    ToolsNotVerified { profile_id: String },
}

/// Normalized query parameter names (lowercase, `-` folded to `_`) that must
/// never appear in a provider URL.
const FORBIDDEN_CREDENTIAL_QUERY_PARAMS: &[&str] = &[
    "api_key",
    "apikey",
    "key",
    "token",
    "secret",
    "access_token",
    "client_secret",
    "auth",
    "authorization",
    "password",
    "passwd",
    "pwd",
    "bearer",
    "x_api_key",
    "sig",
    "signature",
];

impl AdmittedProviderPlan {
    /// Pins an immutable admission plan from a validated [`ProviderProfile`].
    pub fn from_profile(
        profile: &ProviderProfile,
        requested_model: &str,
        requested_tool_count: usize,
    ) -> Result<Self, ProviderValidationError> {
        if profile.profile_id.trim().is_empty() {
            return Err(ProviderValidationError::EmptyProfileId);
        }
        let model = requested_model.trim();
        if model.is_empty() || model.chars().any(char::is_control) {
            return Err(ProviderValidationError::EmptyModelId);
        }

        let normalized_route =
            normalize_and_validate_route(&profile.base_url, profile.explicit_local_trust)?;

        let trimmed_cred_ref = match profile.auth_mode {
            AuthMode::NoneLocalTrusted => {
                if !profile.explicit_local_trust || !is_loopback_route(&normalized_route) {
                    return Err(ProviderValidationError::UntrustedNoKeyAuth);
                }
                if profile.credential_ref.is_some() {
                    return Err(ProviderValidationError::UnexpectedCredentialRef);
                }
                None
            }
            AuthMode::BearerKey | AuthMode::AnthropicApiKey => {
                let cred_ref = profile
                    .credential_ref
                    .as_deref()
                    .map(str::trim)
                    .filter(|r| !r.is_empty())
                    .ok_or(ProviderValidationError::MissingCredentialRef)?;
                Some(cred_ref.to_owned())
            }
        };

        let extra_headers = crate::custom_endpoint::sanitize_extra_headers(&profile.extra_headers);
        let plan = Self {
            profile_id: profile.profile_id.clone(),
            revision: profile.revision,
            protocol: profile.protocol,
            normalized_route,
            auth_mode: profile.auth_mode,
            credential_ref: trimmed_cred_ref,
            requested_model: model.to_owned(),
            capabilities: profile.capabilities.clone(),
            capability_version: profile.capabilities.version,
            tools_permitted: profile.capabilities.tools_verified(profile.verification),
            extra_headers,
        };
        plan.require_tools_supported(requested_tool_count)?;
        Ok(plan)
    }

    /// Rejects requests that ask for tools when this admitted plan has not
    /// verified tool support.
    pub fn require_tools_supported(
        &self,
        requested_tool_count: usize,
    ) -> Result<(), ProviderValidationError> {
        if requested_tool_count > 0 && !self.tools_permitted {
            return Err(ProviderValidationError::ToolsNotVerified {
                profile_id: self.profile_id.clone(),
            });
        }
        Ok(())
    }
}

struct ParsedRoute {
    scheme: String,
    host: String,
    port: Option<u16>,
    path: String,
    query: Option<String>,
    is_loopback: bool,
}

impl ParsedRoute {
    fn canonical(&self) -> String {
        let mut out = String::with_capacity(self.scheme.len() + self.host.len() + 16);
        out.push_str(&self.scheme);
        out.push_str("://");
        out.push_str(&self.host);
        if let Some(port) = self.port {
            let is_default =
                (self.scheme == "https" && port == 443) || (self.scheme == "http" && port == 80);
            if !is_default {
                out.push(':');
                out.push_str(&port.to_string());
            }
        }
        out.push_str(&self.path);
        if let Some(query) = &self.query {
            out.push('?');
            out.push_str(query);
        }
        out
    }
}

fn parse_route(raw_url: &str) -> Result<ParsedRoute, ProviderValidationError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed.contains('#')
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(ProviderValidationError::MalformedUrl);
    }

    let Some((scheme_raw, after_scheme)) = trimmed.split_once("://") else {
        return Err(ProviderValidationError::MalformedUrl);
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err(ProviderValidationError::DisallowedScheme(scheme));
    }

    let split_idx = after_scheme.find(['/', '?']).unwrap_or(after_scheme.len());
    let authority = &after_scheme[..split_idx];
    let rest = &after_scheme[split_idx..];

    if authority.is_empty() {
        return Err(ProviderValidationError::MalformedUrl);
    }
    if authority.contains('@') {
        return Err(ProviderValidationError::EmbeddedUserinfo);
    }

    let (host, port, is_loopback) = parse_authority(authority)?;
    let (raw_path, raw_query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };

    if let Some(query) = raw_query {
        validate_query_params(query)?;
    }

    let path = normalize_path(raw_path)?;
    let query = raw_query.filter(|q| !q.is_empty()).map(str::to_owned);

    Ok(ParsedRoute {
        scheme,
        host,
        port,
        path,
        query,
        is_loopback,
    })
}

fn parse_authority(
    authority: &str,
) -> Result<(String, Option<u16>, bool), ProviderValidationError> {
    if authority.starts_with('[') {
        let Some(end_bracket) = authority.find(']') else {
            return Err(ProviderValidationError::MalformedUrl);
        };
        let ipv6_str = &authority[1..end_bracket];
        let addr =
            Ipv6Addr::from_str(ipv6_str).map_err(|_| ProviderValidationError::MalformedUrl)?;
        let trailing = &authority[end_bracket + 1..];
        let port = parse_optional_port(trailing)?;
        let normalized_host = format!("[{addr}]");
        return Ok((normalized_host, port, addr.is_loopback()));
    }

    let (host_raw, port) = match authority.split_once(':') {
        Some((h, port_str)) => {
            if port_str.contains(':') {
                return Err(ProviderValidationError::MalformedUrl);
            }
            let port = parse_port(port_str)?;
            (h, Some(port))
        }
        None => (authority, None),
    };

    let host = host_raw.to_ascii_lowercase();
    if !is_valid_host(&host) {
        return Err(ProviderValidationError::MalformedUrl);
    }

    let is_loopback = if host == "localhost" {
        true
    } else if let Ok(v4) = Ipv4Addr::from_str(&host) {
        v4 == Ipv4Addr::LOCALHOST
    } else {
        false
    };

    Ok((host, port, is_loopback))
}

fn parse_optional_port(trailing: &str) -> Result<Option<u16>, ProviderValidationError> {
    if trailing.is_empty() {
        return Ok(None);
    }
    let Some(port_str) = trailing.strip_prefix(':') else {
        return Err(ProviderValidationError::MalformedUrl);
    };
    Ok(Some(parse_port(port_str)?))
}

fn parse_port(port_str: &str) -> Result<u16, ProviderValidationError> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ProviderValidationError::MalformedUrl);
    }
    let port = port_str
        .parse::<u16>()
        .map_err(|_| ProviderValidationError::MalformedUrl)?;
    if port == 0 {
        return Err(ProviderValidationError::MalformedUrl);
    }
    Ok(port)
}

fn is_valid_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    if host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

fn percent_decode_ascii(input: &str) -> Result<String, ProviderValidationError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(ProviderValidationError::MalformedUrl);
            }
            let hi = (bytes[i + 1] as char)
                .to_digit(16)
                .ok_or(ProviderValidationError::MalformedUrl)?;
            let lo = (bytes[i + 2] as char)
                .to_digit(16)
                .ok_or(ProviderValidationError::MalformedUrl)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ProviderValidationError::MalformedUrl)
}

fn validate_query_params(query: &str) -> Result<(), ProviderValidationError> {
    for pair in query.split(['&', ';']) {
        if pair.is_empty() {
            continue;
        }
        let raw_key = pair.split_once('=').map_or(pair, |(k, _)| k);
        let decoded = percent_decode_ascii(raw_key)?;
        let normalized_key = decoded.trim().to_ascii_lowercase().replace('-', "_");
        if FORBIDDEN_CREDENTIAL_QUERY_PARAMS.contains(&normalized_key.as_str()) {
            return Err(ProviderValidationError::CredentialQueryParam(
                normalized_key,
            ));
        }
    }
    Ok(())
}

fn normalize_path(raw_path: &str) -> Result<String, ProviderValidationError> {
    if raw_path.is_empty() || raw_path == "/" {
        return Ok(String::new());
    }
    if !raw_path.starts_with('/') || raw_path.contains('\\') {
        return Err(ProviderValidationError::MalformedUrl);
    }
    let lowered = raw_path.to_ascii_lowercase();
    if lowered.contains("%2e") || lowered.contains("%2f") || lowered.contains("%5c") {
        return Err(ProviderValidationError::MalformedUrl);
    }
    if raw_path.split('/').any(|seg| seg == "." || seg == "..") {
        return Err(ProviderValidationError::MalformedUrl);
    }
    Ok(raw_path.trim_end_matches('/').to_owned())
}

/// Validates and canonicalizes a provider base URL.
///
/// Accepts `https://` with a valid host, or loopback `http://127.0.0.1`,
/// `http://localhost`, `http://[::1]` ONLY when `explicit_local_trust == true`.
/// Rejects embedded userinfo, credential-bearing query parameters, malformed
/// URLs, and non-HTTPS remote URLs.
pub fn normalize_and_validate_route(
    raw_url: &str,
    explicit_local_trust: bool,
) -> Result<String, ProviderValidationError> {
    let parsed = parse_route(raw_url)?;
    if parsed.scheme == "http" && (!explicit_local_trust || !parsed.is_loopback) {
        return Err(ProviderValidationError::InsecureRemoteEndpoint);
    }
    Ok(parsed.canonical())
}

/// Returns `true` when `normalized_route` points to a loopback host
/// (`127.0.0.1`, `localhost`, or `[::1]`).
pub fn is_loopback_route(normalized_route: &str) -> bool {
    parse_route(normalized_route).is_ok_and(|parsed| parsed.is_loopback)
}

/// Rejects any redirect target whose scheme, host, port, path, or query differs
/// from the admitted plan's `normalized_route`. Credentials must never be
/// forwarded across redirects.
pub fn validate_redirect_target(
    plan: &AdmittedProviderPlan,
    redirect_url: &str,
) -> Result<(), ProviderValidationError> {
    let allow_local = is_loopback_route(&plan.normalized_route);
    let normalized_target = normalize_and_validate_route(redirect_url, allow_local)
        .map_err(|_| ProviderValidationError::RedirectRejected)?;
    if normalized_target != plan.normalized_route {
        return Err(ProviderValidationError::RedirectRejected);
    }
    Ok(())
}
