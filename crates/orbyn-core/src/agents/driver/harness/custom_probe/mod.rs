//! Explicit connection probe for custom OpenAI and Anthropic endpoints.
//!
//! Zero silent network probes on app start; network I/O runs ONLY when
//! [`probe_custom_endpoint`] is explicitly invoked. Default [`ProbePolicy`]
//! runs non-generating checks only (`allow_metered_text_probe == false`).
//! Metered text probes send ONLY a fixed synthetic `"ping"` payload with
//! `max_tokens: 1` (never checkout or project content). Redirects are disabled
//! (`redirect::Policy::none()`), loopback routes disable ambient proxies
//! (`.no_proxy()`), credentials resolve via [`HarnessCredentialResolver`],
//! error strings are scrubbed, and `/models` alone never claims `ToolsVerified`.

use std::collections::BTreeMap;
use std::time::Duration;

use futures_util::StreamExt;
use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, CapabilitySupport,
    CustomEndpointCapabilities, CustomEndpointError, CustomEndpointSpec, DEFAULT_ANTHROPIC_VERSION,
    ProviderProtocol, VerificationState, resolve_custom_endpoint, validate_extra_headers,
};
use reqwest::{Client, RequestBuilder, StatusCode, redirect};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::credentials::{HarnessCredentialResolver, RedactedSecret};
use crate::agents::driver::harness::receipts::redact_and_bound_result;

const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_PROBE_BODY_BYTES: usize = 64 * 1024;
const MAX_ERROR_MESSAGE_BYTES: usize = 512;
const SYNTHETIC_PING_CONTENT: &str = "ping";

/// Explicit policy controlling whether a connection probe may spend metered tokens.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ProbePolicy {
    pub allow_metered_text_probe: bool,
    pub allow_metered_tool_probe: bool,
    pub timeout: Option<Duration>,
}

impl ProbePolicy {
    pub fn non_generating() -> Self {
        Self::default()
    }

    pub fn metered_text() -> Self {
        Self {
            allow_metered_text_probe: true,
            allow_metered_tool_probe: false,
            timeout: None,
        }
    }

    pub fn metered_tools() -> Self {
        Self {
            allow_metered_text_probe: true,
            allow_metered_tool_probe: true,
            timeout: None,
        }
    }
}

/// Classification of an explicit custom endpoint probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProbeStatus {
    Reachable,
    TextVerified,
    ToolsVerified,
    Unsupported,
    Failed(String),
}

/// Result of an explicit [`probe_custom_endpoint`] call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeOutcome {
    pub status: ProbeStatus,
    pub final_request_url: String,
    pub models_probe_url: Option<String>,
    pub metered_tokens_sent: bool,
    pub discovered_models: Vec<String>,
    pub capabilities: CustomEndpointCapabilities,
    pub verification_state: VerificationState,
    pub manual_model_fallback: bool,
}

impl ProbeOutcome {
    pub fn to_capability_snapshot(&self, max_context_tokens: Option<u64>) -> CapabilitySnapshot {
        self.capabilities.to_snapshot(max_context_tokens)
    }
}

struct ProbeState {
    final_request_url: String,
    models_probe_url: Option<String>,
    discovered_models: Vec<String>,
    capabilities: CustomEndpointCapabilities,
    manual_model_fallback: bool,
}

impl ProbeState {
    fn finish(self, status: ProbeStatus, metered: bool, vs: VerificationState) -> ProbeOutcome {
        ProbeOutcome {
            status,
            final_request_url: self.final_request_url,
            models_probe_url: self.models_probe_url,
            metered_tokens_sent: metered,
            discovered_models: self.discovered_models,
            capabilities: self.capabilities,
            verification_state: vs,
            manual_model_fallback: self.manual_model_fallback,
        }
    }

    fn failed(self, metered: bool, error: String) -> ProbeOutcome {
        self.finish(
            ProbeStatus::Failed(error),
            metered,
            VerificationState::Configured,
        )
    }
}

/// Explicitly probes a custom endpoint according to `policy` at revision `1`.
/// Validates the specification and headers BEFORE resolving credentials or opening sockets.
pub async fn probe_custom_endpoint(
    spec: &CustomEndpointSpec,
    credentials: &dyn HarnessCredentialResolver,
    policy: &ProbePolicy,
    cancel: CancellationToken,
) -> Result<ProbeOutcome, CustomEndpointError> {
    probe_custom_endpoint_at_revision(spec, 1, credentials, policy, cancel).await
}

/// Explicitly probes a custom endpoint at a specific `profile_revision` so
/// destination-bound keyed credentials pinned to `profile_revision >= 1` resolve.
pub async fn probe_custom_endpoint_at_revision(
    spec: &CustomEndpointSpec,
    profile_revision: u64,
    credentials: &dyn HarnessCredentialResolver,
    policy: &ProbePolicy,
    cancel: CancellationToken,
) -> Result<ProbeOutcome, CustomEndpointError> {
    let (mut profile, preview) = resolve_custom_endpoint(spec)?;
    profile.revision = profile_revision.max(1);
    let validated_headers = validate_extra_headers(&spec.extra_headers)?;

    let mut state = ProbeState {
        final_request_url: preview.final_request_url.clone(),
        models_probe_url: preview.models_probe_url.clone(),
        discovered_models: Vec::new(),
        capabilities: preview.capabilities,
        manual_model_fallback: preview.models_probe_url.is_none(),
    };
    if cancel.is_cancelled() {
        return Ok(state.failed(false, "probe cancelled".into()));
    }

    let plan = AdmittedProviderPlan::from_profile(&profile, &profile.model_id, 0)?;
    let secret = match credentials.resolve(&plan) {
        Ok(secret) => secret,
        Err(err) => return Ok(state.failed(false, redact_and_bound_result(&err.to_string()))),
    };
    if matches!(
        profile.auth_mode,
        AuthMode::BearerKey | AuthMode::AnthropicApiKey
    ) && secret.is_none()
    {
        return Ok(state.failed(false, "credential is missing".into()));
    }

    let timeout = policy.timeout.unwrap_or(DEFAULT_PROBE_TIMEOUT);
    let mut builder = Client::builder()
        .redirect(redirect::Policy::none())
        .connect_timeout(timeout)
        .timeout(timeout);
    if preview.is_loopback {
        builder = builder.no_proxy();
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(err) => {
            return Ok(state.failed(false, scrub_error_text(&err.to_string(), secret.as_ref())));
        }
    };

    let run_metered = policy.allow_metered_text_probe || policy.allow_metered_tool_probe;

    if let Some(models_url) = state.models_probe_url.clone() {
        let req = client.get(&models_url);
        let resp =
            match send_authed(req, &profile, secret.as_ref(), &validated_headers, &cancel).await {
                Ok(resp) => resp,
                Err(err) => return Ok(state.failed(false, err)),
            };
        let status = resp.status();
        if status.is_redirection() {
            return Ok(state.failed(false, redirect_err(status)));
        }
        if status.is_success() {
            let body = match read_bounded_body(resp, &cancel).await {
                Ok(body) => body,
                Err(err) => return Ok(state.failed(false, err)),
            };
            state.discovered_models = parse_discovered_models(&body);
            state.capabilities.model_listing = CapabilitySupport::Verified;
            state.manual_model_fallback = state.discovered_models.is_empty();
        } else if matches!(
            status,
            StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED
        ) {
            state.capabilities.model_listing = CapabilitySupport::Unsupported;
            state.manual_model_fallback = true;
        } else {
            let msg = format_http_error(status, resp, &cancel, secret.as_ref()).await;
            return Ok(state.failed(false, msg));
        }
    } else if !run_metered {
        let req = client.request(reqwest::Method::OPTIONS, &state.final_request_url);
        let resp =
            match send_authed(req, &profile, secret.as_ref(), &validated_headers, &cancel).await {
                Ok(resp) => resp,
                Err(err) => return Ok(state.failed(false, err)),
            };
        let status = resp.status();
        if status.is_redirection() {
            return Ok(state.failed(false, redirect_err(status)));
        }
        if status == StatusCode::NOT_IMPLEMENTED {
            return Ok(state.finish(
                ProbeStatus::Unsupported,
                false,
                VerificationState::Configured,
            ));
        }
        if !(status.is_success() || status == StatusCode::METHOD_NOT_ALLOWED) {
            let msg = format_http_error(status, resp, &cancel, secret.as_ref()).await;
            return Ok(state.failed(false, msg));
        }
    }

    if !run_metered {
        return Ok(state.finish(ProbeStatus::Reachable, false, VerificationState::Reachable));
    }

    let payload = if policy.allow_metered_tool_probe {
        build_synthetic_tool_probe_payload(profile.protocol, &profile.model_id)
    } else {
        build_synthetic_text_probe_payload(profile.protocol, &profile.model_id)
    };
    let req = client
        .post(&state.final_request_url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::ACCEPT, "application/json")
        .json(&payload);
    let resp = match send_authed(req, &profile, secret.as_ref(), &validated_headers, &cancel).await
    {
        Ok(resp) => resp,
        Err(err) => return Ok(state.failed(true, err)),
    };
    let status = resp.status();
    if status.is_redirection() {
        drop(secret);
        return Ok(state.failed(true, redirect_err(status)));
    }
    if status == StatusCode::NOT_IMPLEMENTED {
        drop(secret);
        return Ok(state.finish(
            ProbeStatus::Unsupported,
            true,
            VerificationState::Configured,
        ));
    }
    if !status.is_success() {
        let msg = format_http_error(status, resp, &cancel, secret.as_ref()).await;
        drop(secret);
        return Ok(state.failed(true, msg));
    }

    let body = match read_bounded_body(resp, &cancel).await {
        Ok(body) => body,
        Err(err) => {
            drop(secret);
            return Ok(state.failed(true, err));
        }
    };
    let parsed = match serde_json::from_str::<Value>(&body) {
        Ok(v) if v.is_object() => v,
        _ => {
            drop(secret);
            return Ok(state.failed(
                true,
                "provider returned non-JSON response to synthetic probe".into(),
            ));
        }
    };
    if parsed.get("error").is_some_and(|e| !e.is_null()) {
        let msg = extract_and_scrub_error(&body, secret.as_ref());
        drop(secret);
        return Ok(state.failed(true, msg));
    }
    drop(secret);
    if policy.allow_metered_tool_probe {
        state.capabilities.tools = CapabilitySupport::Verified;
        Ok(state.finish(
            ProbeStatus::ToolsVerified,
            true,
            VerificationState::ToolsVerified,
        ))
    } else {
        Ok(state.finish(
            ProbeStatus::TextVerified,
            true,
            VerificationState::TextVerified,
        ))
    }
}

async fn format_http_error(
    status: StatusCode,
    resp: reqwest::Response,
    cancel: &CancellationToken,
    secret: Option<&RedactedSecret>,
) -> String {
    match read_bounded_body(resp, cancel).await {
        Ok(body) => format!(
            "HTTP {}: {}",
            status.as_u16(),
            extract_and_scrub_error(&body, secret)
        ),
        Err(err) => err,
    }
}

fn build_synthetic_text_probe_payload(protocol: ProviderProtocol, model_id: &str) -> Value {
    match protocol {
        ProviderProtocol::OpenAiChatCompletions | ProviderProtocol::AnthropicMessages => json!({
            "model": model_id,
            "messages": [{ "role": "user", "content": SYNTHETIC_PING_CONTENT }],
            "max_tokens": 1,
            "stream": false
        }),
        ProviderProtocol::OpenAiResponses => json!({
            "model": model_id,
            "input": [{ "role": "user", "content": SYNTHETIC_PING_CONTENT }],
            "max_output_tokens": 16,
            "stream": false
        }),
    }
}

fn build_synthetic_tool_probe_payload(protocol: ProviderProtocol, model_id: &str) -> Value {
    let mut payload = build_synthetic_text_probe_payload(protocol, model_id);
    let tools = match protocol {
        ProviderProtocol::OpenAiChatCompletions => json!([{
            "type": "function",
            "function": {
                "name": "ping",
                "description": "Synthetic tool capability probe.",
                "parameters": { "type": "object", "properties": {} }
            }
        }]),
        ProviderProtocol::OpenAiResponses => json!([{
            "type": "function",
            "name": "ping",
            "description": "Synthetic tool capability probe.",
            "parameters": { "type": "object", "properties": {} }
        }]),
        ProviderProtocol::AnthropicMessages => json!([{
            "name": "ping",
            "description": "Synthetic tool capability probe.",
            "input_schema": { "type": "object", "properties": {} }
        }]),
    };
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("tools".to_owned(), tools);
    }
    payload
}

fn redirect_err(status: StatusCode) -> String {
    format!("provider redirect rejected (HTTP {})", status.as_u16())
}

async fn send_authed(
    mut req: RequestBuilder,
    profile: &orbyn_harness::ProviderProfile,
    secret: Option<&RedactedSecret>,
    extra_headers: &BTreeMap<String, String>,
    cancel: &CancellationToken,
) -> Result<reqwest::Response, String> {
    if profile.protocol == ProviderProtocol::AnthropicMessages {
        req = req.header("anthropic-version", DEFAULT_ANTHROPIC_VERSION);
    }
    match (profile.auth_mode, secret) {
        (AuthMode::NoneLocalTrusted, _) => {}
        (AuthMode::BearerKey, Some(token)) => req = req.bearer_auth(token.expose()),
        (AuthMode::AnthropicApiKey, Some(token)) => req = req.header("x-api-key", token.expose()),
        (AuthMode::BearerKey | AuthMode::AnthropicApiKey, None) => {
            return Err("credential is missing".into());
        }
    }
    for (name, value) in extra_headers {
        req = req.header(name.as_str(), value.as_str());
    }
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err("probe cancelled".into()),
        res = req.send() => res.map_err(|err| scrub_error_text(&err.to_string(), secret)),
    }
}

async fn read_bounded_body(
    response: reqwest::Response,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let (mut stream, mut buf) = (response.bytes_stream(), Vec::new());
    while buf.len() < MAX_PROBE_BODY_BYTES {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("probe cancelled".into()),
            item = stream.next() => item,
        };
        let Some(Ok(chunk)) = next else { break };
        let take = chunk
            .len()
            .min(MAX_PROBE_BODY_BYTES.saturating_sub(buf.len()));
        buf.extend_from_slice(&chunk[..take]);
    }
    if cancel.is_cancelled() {
        return Err("probe cancelled".into());
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn parse_discovered_models(body: &str) -> Vec<String> {
    let Ok(val) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    val.get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|id| !id.is_empty() && !id.chars().any(char::is_control))
        .map(str::to_owned)
        .collect()
}

fn extract_and_scrub_error(body: &str, secret: Option<&RedactedSecret>) -> String {
    let raw = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| body.trim().to_owned());
    if raw.is_empty() {
        return "upstream request failed".into();
    }
    scrub_error_text(&raw, secret)
}

fn scrub_error_text(text: &str, secret: Option<&RedactedSecret>) -> String {
    let cleaned = match secret.map(RedactedSecret::expose).filter(|s| !s.is_empty()) {
        Some(raw) => text.replace(raw, "[REDACTED]"),
        None => text.to_owned(),
    };
    let redacted = redact_and_bound_result(&cleaned);
    if redacted.len() <= MAX_ERROR_MESSAGE_BYTES {
        return redacted;
    }
    let mut end = MAX_ERROR_MESSAGE_BYTES;
    while end > 0 && !redacted.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &redacted[..end])
}

#[cfg(test)]
mod tests;
