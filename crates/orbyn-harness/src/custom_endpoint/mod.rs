//! Pure custom OpenAI and Anthropic endpoint resolver and destination preview.
//!
//! Zero network, OS, or storage dependencies. Never stores or echoes raw secrets
//! or header values in errors.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::provider::{
    AuthMode, CapabilitySnapshot, ProviderProfile, ProviderProtocol, ProviderValidationError,
    VerificationState, is_loopback_route, normalize_and_validate_route,
};

/// Whether the user configured a base URL prefix or an exact full request route.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointUrlMode {
    BaseUrl,
    FullRoute,
}

/// Three-state capability support for a custom endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilitySupport {
    Unsupported,
    Unverified,
    Verified,
}

/// Per-capability support matrix for a custom endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CustomEndpointCapabilities {
    pub streaming: CapabilitySupport,
    pub tools: CapabilitySupport,
    pub model_listing: CapabilitySupport,
}

impl Default for CustomEndpointCapabilities {
    fn default() -> Self {
        Self {
            streaming: CapabilitySupport::Unverified,
            tools: CapabilitySupport::Unverified,
            model_listing: CapabilitySupport::Unverified,
        }
    }
}

impl CustomEndpointCapabilities {
    /// Converts the tri-state matrix into a [`CapabilitySnapshot`].
    /// Never sets `observed_tools = Some(true)` unless `self.tools == Verified`.
    pub fn to_snapshot(self, max_context_tokens: Option<u64>) -> CapabilitySnapshot {
        CapabilitySnapshot {
            declared_tools: self.tools != CapabilitySupport::Unsupported,
            observed_tools: support_to_observed(self.tools),
            declared_streaming: self.streaming != CapabilitySupport::Unsupported,
            observed_streaming: support_to_observed(self.streaming),
            max_context_tokens,
            version: 1,
        }
    }

    /// Returns `true` only when tool calling has been explicitly verified.
    pub fn tools_verified(self) -> bool {
        self.tools == CapabilitySupport::Verified
    }
}

fn support_to_observed(support: CapabilitySupport) -> Option<bool> {
    match support {
        CapabilitySupport::Verified => Some(true),
        CapabilitySupport::Unsupported => Some(false),
        CapabilitySupport::Unverified => None,
    }
}

/// User-supplied specification for a custom OpenAI or Anthropic endpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomEndpointSpec {
    pub profile_id: String,
    pub name: String,
    pub protocol: ProviderProtocol,
    pub url_mode: EndpointUrlMode,
    pub endpoint_url: String,
    pub auth_mode: AuthMode,
    pub credential_ref: Option<String>,
    pub model_id: String,
    pub explicit_local_trust: bool,
    pub extra_headers: BTreeMap<String, String>,
}

/// Pure destination preview produced before any network call is attempted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedDestinationPreview {
    pub final_request_url: String,
    pub models_probe_url: Option<String>,
    pub is_loopback: bool,
    pub is_gateway_recipient: bool,
    pub data_recipient_host: String,
    pub warnings: Vec<String>,
    pub capabilities: CustomEndpointCapabilities,
}

/// Validation errors for custom endpoint specifications. Never carries secrets.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CustomEndpointError {
    #[error(transparent)]
    Validation(#[from] ProviderValidationError),
    #[error("custom endpoint name must not be empty")]
    EmptyName,
    #[error("custom header name '{0}' is invalid")]
    InvalidHeaderName(String),
    #[error("duplicate custom header name '{0}'")]
    DuplicateHeaderName(String),
    #[error("custom header '{0}' is forbidden for security reasons")]
    ForbiddenHeader(String),
    #[error("custom header '{header}' contains invalid or control characters in its value")]
    InvalidHeaderValue { header: String },
    #[error("auth mode '{auth_mode:?}' is not compatible with protocol '{protocol:?}'")]
    IncompatibleAuthMode {
        protocol: ProviderProtocol,
        auth_mode: AuthMode,
    },
}

/// Validates `extra_headers`, rejecting arbitrary auth/proxy/host headers and
/// any CRLF or control characters.
pub fn validate_extra_headers(
    extra_headers: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, CustomEndpointError> {
    let (mut normalized, mut seen) = (BTreeMap::new(), BTreeSet::new());
    for (raw_name, raw_value) in extra_headers {
        if raw_name.is_empty() || !raw_name.bytes().all(is_http_token_byte) {
            let safe: String = raw_name
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect();
            return Err(CustomEndpointError::InvalidHeaderName(safe));
        }
        let lowered = raw_name.to_ascii_lowercase();
        if is_forbidden_header_name(&lowered) {
            return Err(CustomEndpointError::ForbiddenHeader(lowered));
        }
        if !seen.insert(lowered.clone()) {
            return Err(CustomEndpointError::DuplicateHeaderName(lowered));
        }
        if raw_value
            .bytes()
            .any(|b| b == b'\r' || b == b'\n' || b == 0 || (b < 0x20 && b != b'\t') || b >= 0x7f)
        {
            return Err(CustomEndpointError::InvalidHeaderValue { header: lowered });
        }
        normalized.insert(lowered, raw_value.trim().to_owned());
    }
    Ok(normalized)
}

/// Defensively filters and normalizes `extra_headers`, dropping any invalid,
/// control-character-bearing, or security-forbidden headers.
pub fn sanitize_extra_headers(
    extra_headers: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut normalized = BTreeMap::new();
    for (raw_name, raw_value) in extra_headers {
        if raw_name.is_empty() || !raw_name.bytes().all(is_http_token_byte) {
            continue;
        }
        let lowered = raw_name.to_ascii_lowercase();
        if is_forbidden_header_name(&lowered) {
            continue;
        }
        if raw_value
            .bytes()
            .any(|b| b == b'\r' || b == b'\n' || b == 0 || (b < 0x20 && b != b'\t') || b >= 0x7f)
        {
            continue;
        }
        normalized
            .entry(lowered)
            .or_insert_with(|| raw_value.trim().to_owned());
    }
    normalized
}

fn is_http_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// Returns `true` when `lowered` (a lowercase HTTP header name) is security-forbidden
/// as a user-supplied custom header (auth, host, proxy, forwarding, framing, etc.).
pub fn is_forbidden_header_name(lowered: &str) -> bool {
    matches!(
        lowered,
        "authorization"
            | "proxy-authorization"
            | "x-api-key"
            | "cookie"
            | "set-cookie"
            | "host"
            | "content-type"
            | "accept"
            | "anthropic-version"
            | "content-length"
            | "transfer-encoding"
            | "connection"
            | "upgrade"
            | "te"
            | "trailer"
            | "forwarded"
    ) || lowered.starts_with("x-forwarded-")
        || lowered.starts_with("proxy-")
        || [
            "key",
            "token",
            "secret",
            "auth",
            "password",
            "credential",
            "bearer",
        ]
        .iter()
        .any(|needle| lowered.contains(needle))
}

/// Resolves and validates a [`CustomEndpointSpec`] into a [`ProviderProfile`]
/// and [`ResolvedDestinationPreview`] with zero network I/O.
pub fn resolve_custom_endpoint(
    spec: &CustomEndpointSpec,
) -> Result<(ProviderProfile, ResolvedDestinationPreview), CustomEndpointError> {
    let profile_id = spec.profile_id.trim();
    if profile_id.is_empty() || profile_id.chars().any(char::is_control) {
        return Err(ProviderValidationError::EmptyProfileId.into());
    }
    let name = spec.name.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(CustomEndpointError::EmptyName);
    }
    let model_id = spec.model_id.trim();
    if model_id.is_empty() || model_id.chars().any(char::is_control) {
        return Err(ProviderValidationError::EmptyModelId.into());
    }
    if matches!(
        (spec.protocol, spec.auth_mode),
        (
            ProviderProtocol::OpenAiChatCompletions | ProviderProtocol::OpenAiResponses,
            AuthMode::AnthropicApiKey
        )
    ) {
        return Err(CustomEndpointError::IncompatibleAuthMode {
            protocol: spec.protocol,
            auth_mode: spec.auth_mode,
        });
    }
    let validated_headers = validate_extra_headers(&spec.extra_headers)?;

    let normalized_input =
        normalize_and_validate_route(&spec.endpoint_url, spec.explicit_local_trust)?;
    let (origin, path, query) = split_canonical_url(&normalized_input)?;

    let (final_path, models_path) = match spec.url_mode {
        EndpointUrlMode::BaseUrl
            if origin == "https://api.deepseek.com" && path.trim_end_matches('/').is_empty() =>
        {
            match spec.protocol {
                ProviderProtocol::AnthropicMessages => {
                    ("/anthropic/v1/messages".into(), Some("/models".into()))
                }
                ProviderProtocol::OpenAiResponses => ("/responses".into(), Some("/models".into())),
                ProviderProtocol::OpenAiChatCompletions => {
                    resolve_base_url_paths(spec.protocol, path)
                }
            }
        }
        EndpointUrlMode::BaseUrl => resolve_base_url_paths(spec.protocol, path),
        EndpointUrlMode::FullRoute => (path.to_owned(), None),
    };

    let final_request_url = normalize_and_validate_route(
        &join_canonical_url(origin, &final_path, query),
        spec.explicit_local_trust,
    )?;
    let models_probe_url = match models_path {
        Some(mp) => Some(normalize_and_validate_route(
            &join_canonical_url(origin, &mp, query),
            spec.explicit_local_trust,
        )?),
        None => None,
    };

    let is_loopback = is_loopback_route(&final_request_url);
    let credential_ref = validate_auth_and_credential_ref(
        spec.auth_mode,
        spec.explicit_local_trust,
        spec.credential_ref.as_deref(),
        is_loopback,
    )?;
    let data_recipient_host = extract_host(origin)?;
    let is_gateway_recipient =
        !is_loopback && data_recipient_host != first_party_host(spec.protocol);

    let mut warnings = Vec::new();
    if is_gateway_recipient {
        warnings.push(format!(
            "Requests will be sent to custom gateway host '{data_recipient_host}' instead of '{}'.",
            first_party_host(spec.protocol)
        ));
    }
    if is_loopback && final_request_url.starts_with("http://") {
        warnings.push(format!(
            "Using unencrypted HTTP on loopback host '{data_recipient_host}' with explicit local trust."
        ));
    }
    if spec.url_mode == EndpointUrlMode::FullRoute {
        warnings.push(
            "Full-route mode sends requests to the exact URL verbatim; automatic model listing is disabled."
                .to_owned(),
        );
    }

    let capabilities = CustomEndpointCapabilities {
        streaming: CapabilitySupport::Unverified,
        tools: CapabilitySupport::Unverified,
        model_listing: if models_probe_url.is_some() {
            CapabilitySupport::Unverified
        } else {
            CapabilitySupport::Unsupported
        },
    };

    let profile = ProviderProfile {
        profile_id: profile_id.to_owned(),
        revision: 1,
        name: name.to_owned(),
        protocol: spec.protocol,
        base_url: final_request_url.clone(),
        normalized_route: final_request_url.clone(),
        auth_mode: spec.auth_mode,
        credential_ref,
        model_id: model_id.to_owned(),
        capabilities: capabilities.to_snapshot(None),
        verification: VerificationState::Configured,
        explicit_local_trust: spec.explicit_local_trust,
        extra_headers: validated_headers,
    };

    let preview = ResolvedDestinationPreview {
        final_request_url,
        models_probe_url,
        is_loopback,
        is_gateway_recipient,
        data_recipient_host,
        warnings,
        capabilities,
    };

    Ok((profile, preview))
}

fn validate_auth_and_credential_ref(
    auth_mode: AuthMode,
    explicit_local_trust: bool,
    credential_ref: Option<&str>,
    is_loopback: bool,
) -> Result<Option<String>, CustomEndpointError> {
    match auth_mode {
        AuthMode::NoneLocalTrusted => {
            if !explicit_local_trust || !is_loopback {
                return Err(ProviderValidationError::UntrustedNoKeyAuth.into());
            }
            if credential_ref.is_some() {
                return Err(ProviderValidationError::UnexpectedCredentialRef.into());
            }
            Ok(None)
        }
        AuthMode::BearerKey | AuthMode::AnthropicApiKey => credential_ref
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(|r| Some(r.to_owned()))
            .ok_or_else(|| ProviderValidationError::MissingCredentialRef.into()),
    }
}

fn first_party_host(protocol: ProviderProtocol) -> &'static str {
    match protocol {
        ProviderProtocol::OpenAiChatCompletions | ProviderProtocol::OpenAiResponses => {
            "api.openai.com"
        }
        ProviderProtocol::AnthropicMessages => "api.anthropic.com",
    }
}

fn resolve_base_url_paths(protocol: ProviderProtocol, path: &str) -> (String, Option<String>) {
    let trimmed = path.trim_end_matches('/');
    let terminal = match protocol {
        ProviderProtocol::OpenAiChatCompletions => "/chat/completions",
        ProviderProtocol::OpenAiResponses => "/responses",
        ProviderProtocol::AnthropicMessages => "/messages",
    };
    if let Some(prefix) = trimmed.strip_suffix(terminal) {
        return (trimmed.to_owned(), Some(format!("{prefix}/models")));
    }
    if has_versioned_api_prefix(trimmed) {
        return (
            format!("{trimmed}{terminal}"),
            Some(format!("{trimmed}/models")),
        );
    }
    (
        format!("{trimmed}/v1{terminal}"),
        Some(format!("{trimmed}/v1/models")),
    )
}

fn has_versioned_api_prefix(trimmed: &str) -> bool {
    if trimmed == "/v1" || trimmed.ends_with("/v1") {
        return true;
    }
    let segments: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    let Some(&last) = segments.last() else {
        return false;
    };
    if is_prerelease_version_segment(last) {
        return true;
    }
    if last.eq_ignore_ascii_case("openai")
        && segments
            .len()
            .checked_sub(2)
            .and_then(|idx| segments.get(idx))
            .is_some_and(|prev| is_api_version_segment(prev))
    {
        return true;
    }
    false
}

fn is_api_version_segment(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix('v') else {
        return false;
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return false;
    }
    let tail = &rest[digits..];
    tail.is_empty() || is_prerelease_tail(tail)
}

fn is_prerelease_version_segment(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix('v') else {
        return false;
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && is_prerelease_tail(&rest[digits..])
}

fn is_prerelease_tail(tail: &str) -> bool {
    let rest = tail
        .strip_prefix("beta")
        .or_else(|| tail.strip_prefix("alpha"));
    rest.is_some_and(|r| r.bytes().all(|b| b.is_ascii_digit()))
}

fn split_canonical_url(url: &str) -> Result<(&str, &str, Option<&str>), CustomEndpointError> {
    let scheme_end = url
        .find("://")
        .ok_or(ProviderValidationError::MalformedUrl)?;
    let split_idx = url[scheme_end + 3..]
        .find(['/', '?'])
        .map_or(url.len(), |idx| scheme_end + 3 + idx);
    let (origin, rest) = (&url[..split_idx], &url[split_idx..]);
    let (path, query) = rest
        .split_once('?')
        .map_or((rest, None), |(p, q)| (p, Some(q)));
    Ok((origin, path, query))
}

fn join_canonical_url(origin: &str, path: &str, query: Option<&str>) -> String {
    match query.filter(|q| !q.is_empty()) {
        Some(q) => format!("{origin}{path}?{q}"),
        None => format!("{origin}{path}"),
    }
}

fn extract_host(origin: &str) -> Result<String, CustomEndpointError> {
    let (_, authority) = origin
        .split_once("://")
        .ok_or(ProviderValidationError::MalformedUrl)?;
    if authority.starts_with('[') {
        let end = authority
            .find(']')
            .ok_or(ProviderValidationError::MalformedUrl)?;
        return Ok(authority[..=end].to_owned());
    }
    Ok(authority
        .split_once(':')
        .map_or(authority, |(h, _)| h)
        .to_owned())
}

#[cfg(test)]
mod tests;
