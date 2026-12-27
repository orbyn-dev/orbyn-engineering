//! Explicit connection probe for custom OpenAI and Anthropic endpoints.
//!
//! Zero silent network probes on app start; network I/O runs ONLY when
//! [`probe_custom_endpoint`] or [`discover_models_for_endpoint`] is explicitly
//! invoked. Default [`ProbePolicy`] runs non-generating checks only
//! (`allow_metered_text_probe == false`). Metered text probes send ONLY a fixed
//! synthetic `"ping"` payload with `max_tokens: 1` (never checkout or project
//! content). Metered tool probes verify that the endpoint actually returns a
//! valid protocol-appropriate tool call before marking `ToolsVerified`.

mod discover;
mod http;
mod listing;

use std::time::Duration;

use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySupport, CustomEndpointCapabilities,
    CustomEndpointError, CustomEndpointSpec, ProviderProtocol, VerificationState,
    resolve_custom_endpoint, validate_extra_headers,
};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

pub use discover::{DiscoverModelsResult, discover_models_for_endpoint};
use http::{
    DEFAULT_PROBE_TIMEOUT, MAX_PROBE_BODY_BYTES, build_probe_client, extract_and_scrub_error,
    format_http_error, read_bounded_body, redirect_err, send_authed,
};

use crate::agents::driver::harness::credentials::HarnessCredentialResolver;
use crate::agents::driver::harness::receipts::redact_and_bound_result;

const SYNTHETIC_PING_CONTENT: &str = "ping";
const SYNTHETIC_TOOL_PROBE_CONTENT: &str = "Call the ping tool now.";
const TEXT_ONLY_TOOL_PROBE_DIAGNOSTIC: &str =
    "Endpoint answered with text only and did not invoke the test tool.";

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
    pub model_details: Vec<orbyn_harness::HarnessModelDetails>,
    pub capabilities: CustomEndpointCapabilities,
    pub verification_state: VerificationState,
    pub manual_model_fallback: bool,
    /// Optional non-fatal diagnostic note (for example when a tool probe got
    /// HTTP 2xx text without invoking the test tool).
    pub diagnostic: Option<String>,
}

struct ProbeState {
    final_request_url: String,
    models_probe_url: Option<String>,
    discovered_models: Vec<String>,
    model_details: Vec<orbyn_harness::HarnessModelDetails>,
    capabilities: CustomEndpointCapabilities,
    manual_model_fallback: bool,
}

impl ProbeState {
    fn finish(
        self,
        status: ProbeStatus,
        metered: bool,
        vs: VerificationState,
        diagnostic: Option<String>,
    ) -> ProbeOutcome {
        ProbeOutcome {
            status,
            final_request_url: self.final_request_url,
            models_probe_url: self.models_probe_url,
            metered_tokens_sent: metered,
            discovered_models: self.discovered_models,
            model_details: self.model_details,
            capabilities: self.capabilities,
            verification_state: vs,
            manual_model_fallback: self.manual_model_fallback,
            diagnostic,
        }
    }

    fn failed(self, metered: bool, error: String) -> ProbeOutcome {
        self.finish(
            ProbeStatus::Failed(error),
            metered,
            VerificationState::Configured,
            None,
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
        model_details: Vec::new(),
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
    let client = match build_probe_client(timeout, preview.is_loopback, secret.as_ref()) {
        Ok(c) => c,
        Err(err) => return Ok(state.failed(false, err)),
    };

    let run_metered = policy.allow_metered_text_probe || policy.allow_metered_tool_probe;

    let mut library_qwen = false;
    if let Some(models_url) = state.models_probe_url.clone() {
        let listing = discover::ModelListing {
            client: &client,
            profile: &profile,
            secret: secret.as_ref(),
            headers: &validated_headers,
            cancel: &cancel,
            url: &models_url,
        };
        match listing.fetch(timeout).await {
            Ok(Some((models, listed_qwen))) => {
                library_qwen = listed_qwen;
                state.model_details = models;
                state.discovered_models =
                    state.model_details.iter().map(|m| m.id.clone()).collect();
                state.capabilities.model_listing = CapabilitySupport::Verified;
                state.manual_model_fallback = state.discovered_models.is_empty();
            }
            Ok(None) => {
                state.capabilities.model_listing = CapabilitySupport::Unsupported;
                state.manual_model_fallback = true;
            }
            Err(err) => return Ok(state.failed(false, err)),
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
                None,
            ));
        }
        if !(status.is_success() || status == StatusCode::METHOD_NOT_ALLOWED) {
            let msg = format_http_error(status, resp, &cancel, secret.as_ref()).await;
            return Ok(state.failed(false, msg));
        }
    }

    if !run_metered {
        return Ok(state.finish(
            ProbeStatus::Reachable,
            false,
            VerificationState::Reachable,
            None,
        ));
    }

    let payload = if policy.allow_metered_tool_probe {
        tool_probe_for_endpoint(spec, &state.final_request_url, library_qwen)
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
            None,
        ));
    }
    if !status.is_success() {
        let msg = format_http_error(status, resp, &cancel, secret.as_ref()).await;
        drop(secret);
        return Ok(state.failed(true, msg));
    }

    let body = match read_bounded_body(resp, MAX_PROBE_BODY_BYTES, &cancel, secret.as_ref()).await {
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
        if profile.protocol == ProviderProtocol::OpenAiChatCompletions
            && parsed
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str)
                == Some("length")
        {
            return Ok(state.failed(
                true,
                "The test reached its token limit before tool use could be verified.".into(),
            ));
        }
        if response_contains_valid_tool_call(profile.protocol, &parsed) {
            state.capabilities.tools = CapabilitySupport::Verified;
            Ok(state.finish(
                ProbeStatus::ToolsVerified,
                true,
                VerificationState::ToolsVerified,
                None,
            ))
        } else {
            state.capabilities.tools = CapabilitySupport::Unsupported;
            Ok(state.finish(
                ProbeStatus::TextVerified,
                true,
                VerificationState::TextVerified,
                Some(TEXT_ONLY_TOOL_PROBE_DIAGNOSTIC.into()),
            ))
        }
    } else {
        Ok(state.finish(
            ProbeStatus::TextVerified,
            true,
            VerificationState::TextVerified,
            None,
        ))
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

fn tool_probe_for_endpoint(spec: &CustomEndpointSpec, route: &str, library_qwen: bool) -> Value {
    let model_id = spec.model_id.trim();
    let mut payload = build_synthetic_tool_probe_payload(spec.protocol, model_id);
    // Only the qualified local Ollama model spends the entire ping budget thinking.
    // Listing metadata tunes the synthetic request only, never admission.
    if library_qwen
        && model_id == "qwen3:0.6b"
        && spec.protocol == ProviderProtocol::OpenAiChatCompletions
        && spec.auth_mode == AuthMode::NoneLocalTrusted
        && spec.explicit_local_trust
        && spec.extra_headers.is_empty()
        && matches!(
            route,
            "http://127.0.0.1:11434/v1/chat/completions"
                | "http://localhost:11434/v1/chat/completions"
                | "http://[::1]:11434/v1/chat/completions"
        )
    {
        payload["reasoning_effort"] = json!("none");
    }
    payload
}

fn build_synthetic_tool_probe_payload(protocol: ProviderProtocol, model_id: &str) -> Value {
    match protocol {
        ProviderProtocol::OpenAiChatCompletions => json!({
            "model": model_id,
            "messages": [{ "role": "user", "content": SYNTHETIC_TOOL_PROBE_CONTENT }],
            "max_tokens": 64,
            "stream": false,
            "tools": [{
                "type": "function",
                "function": {
                    "name": "ping",
                    "description": "Synthetic tool capability probe.",
                    "parameters": { "type": "object", "properties": {} }
                }
            }],
            "tool_choice": "required"
        }),
        ProviderProtocol::OpenAiResponses => json!({
            "model": model_id,
            "input": [{ "role": "user", "content": SYNTHETIC_TOOL_PROBE_CONTENT }],
            "max_output_tokens": 64,
            "stream": false,
            "tools": [{
                "type": "function",
                "name": "ping",
                "description": "Synthetic tool capability probe.",
                "parameters": { "type": "object", "properties": {} }
            }],
            "tool_choice": "required"
        }),
        ProviderProtocol::AnthropicMessages => json!({
            "model": model_id,
            "messages": [{ "role": "user", "content": SYNTHETIC_TOOL_PROBE_CONTENT }],
            "max_tokens": 64,
            "stream": false,
            "tools": [{
                "name": "ping",
                "description": "Synthetic tool capability probe.",
                "input_schema": { "type": "object", "properties": {} }
            }],
            "tool_choice": { "type": "tool", "name": "ping" }
        }),
    }
}

fn response_contains_valid_tool_call(protocol: ProviderProtocol, parsed: &Value) -> bool {
    let matches_ping = |name: &str| name.trim().eq_ignore_ascii_case("ping");
    match protocol {
        ProviderProtocol::OpenAiChatCompletions => parsed
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(|choices| {
                choices.iter().any(|choice| {
                    choice
                        .pointer("/message/tool_calls")
                        .and_then(Value::as_array)
                        .is_some_and(|calls| {
                            calls.iter().any(|tc| {
                                tc.is_object()
                                    && tc
                                        .get("type")
                                        .and_then(Value::as_str)
                                        .is_none_or(|t| t == "function")
                                    && tc
                                        .pointer("/function/name")
                                        .and_then(Value::as_str)
                                        .is_some_and(matches_ping)
                            })
                        })
                })
            }),
        ProviderProtocol::OpenAiResponses => parsed
            .get("output")
            .and_then(Value::as_array)
            .is_some_and(|output| {
                output.iter().any(|item| {
                    item.get("type").and_then(Value::as_str) == Some("function_call")
                        && item
                            .get("name")
                            .and_then(Value::as_str)
                            .is_some_and(matches_ping)
                })
            }),
        ProviderProtocol::AnthropicMessages => parsed
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|content| {
                content.iter().any(|block| {
                    block.get("type").and_then(Value::as_str) == Some("tool_use")
                        && block
                            .get("name")
                            .and_then(Value::as_str)
                            .is_some_and(matches_ping)
                })
            }),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tool_and_discover_tests;
