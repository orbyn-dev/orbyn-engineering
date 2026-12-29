//! Native OpenAI Responses HTTP streaming transport implementing `orbyn_harness::ModelTransport`.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::ModelSelection;
use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, ModelChunk, ModelTransport, OpaqueContinuationItem,
    ProviderProtocol, ProviderValidationError, ResponsesError, ResponsesRequestOptions,
    ResponsesStreamParser, ResponsesToolDef, ResponsesUsage, TurnInput, build_responses_request,
    is_loopback_route, normalize_and_validate_route,
};
use reqwest::redirect;
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::{
    HarnessCredentialResolver, RedactedSecret, redact_and_bound_result,
};

const MAX_HTTP_ERROR_BODY_BYTES: usize = 4096;
const MAX_ERROR_MESSAGE_BYTES: usize = 512;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Errors raised when constructing [`OpenAiResponsesTransport`].
#[derive(Debug, Error)]
pub enum ResponsesTransportError {
    #[error(transparent)]
    Protocol(#[from] ResponsesError),
    #[error(transparent)]
    Route(#[from] ProviderValidationError),
    #[error("provider route is not canonical")]
    NonCanonicalRoute,
    #[error("unsupported authentication mode {0:?} for OpenAI Responses transport")]
    UnsupportedAuthMode(AuthMode),
    #[error("failed to build HTTP client: {0}")]
    HttpClient(String),
}

/// Computes the explicit OpenAI Responses endpoint URL for `plan`.
/// Rejects non-`OpenAiResponses` protocols and never switches to `/chat/completions`.
pub fn final_request_url(plan: &AdmittedProviderPlan) -> Result<String, ResponsesError> {
    if plan.protocol != ProviderProtocol::OpenAiResponses {
        return Err(ResponsesError::WrongProtocol(plan.protocol));
    }
    let (base, query) = match plan.normalized_route.trim().split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (plan.normalized_route.trim(), None),
    };
    let base = base.trim_end_matches('/');
    let path = if base.ends_with("/responses") {
        base.to_owned()
    } else {
        format!("{base}/responses")
    };
    Ok(query.map_or(path.clone(), |q| format!("{path}?{q}")))
}

/// Only the native HTTP transport can construct this evidence. Keep the final
/// completed request, replacing it on each tool continuation.
#[derive(Debug)]
pub struct ResponsesSettings {
    sent: ModelSelection,
    reported: ModelSelection,
}

impl ResponsesSettings {
    pub(crate) fn into_choices(self) -> (ModelSelection, ModelSelection) {
        (self.sent, self.reported)
    }
}

#[derive(Default)]
struct TransportState {
    settings: Option<ResponsesSettings>,
    continuation: Vec<OpaqueContinuationItem>,
    compacted_summary: Option<String>,
    last_usage: Option<ResponsesUsage>,
}

/// Native HTTP SSE transport for the OpenAI Responses API.
pub struct OpenAiResponsesTransport {
    pub(crate) budget: crate::agents::driver::harness::request_budget::RequestBudget,
    plan: AdmittedProviderPlan,
    request_url: String,
    credentials: Arc<dyn HarnessCredentialResolver>,
    client: reqwest::Client,
    tools: Vec<ResponsesToolDef>,
    instructions: Option<String>,
    include_encrypted_reasoning: bool,
    reasoning_effort: Option<String>,
    state: Mutex<TransportState>,
}

impl OpenAiResponsesTransport {
    pub fn new(
        plan: AdmittedProviderPlan,
        credentials: Arc<dyn HarnessCredentialResolver>,
    ) -> Result<Self, ResponsesTransportError> {
        let allow_local = is_loopback_route(&plan.normalized_route);
        let validated = normalize_and_validate_route(&plan.normalized_route, allow_local)?;
        if validated != plan.normalized_route {
            return Err(ResponsesTransportError::NonCanonicalRoute);
        }
        let request_url = final_request_url(&plan)?;
        if matches!(plan.auth_mode, AuthMode::AnthropicApiKey) {
            return Err(ResponsesTransportError::UnsupportedAuthMode(plan.auth_mode));
        }
        let mut builder = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT);
        if allow_local {
            builder = builder.no_proxy();
        }
        let client = builder
            .build()
            .map_err(|err| ResponsesTransportError::HttpClient(err.to_string()))?;

        Ok(Self {
            budget: Default::default(),
            plan,
            request_url,
            credentials,
            client,
            tools: Vec::new(),
            instructions: None,
            include_encrypted_reasoning: false,
            reasoning_effort: None,
            state: Mutex::new(TransportState::default()),
        })
    }

    pub fn final_request_url(&self) -> &str {
        &self.request_url
    }

    pub fn with_tools(mut self, tools: Vec<ResponsesToolDef>) -> Self {
        self.tools = tools;
        self
    }
    pub fn with_instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }
    pub fn with_include_encrypted_reasoning(mut self, enabled: bool) -> Self {
        self.include_encrypted_reasoning = enabled;
        self
    }
    pub fn with_reasoning_effort(mut self, effort: Option<String>) -> Self {
        self.reasoning_effort = effort;
        self
    }
    pub fn with_continuation(self, items: Vec<OpaqueContinuationItem>) -> Self {
        if let Ok(mut g) = self.state.lock() {
            g.continuation = items;
        }
        self
    }
    pub fn set_compacted_summary(&self, summary: Option<String>) {
        if let Ok(mut g) = self.state.lock() {
            if summary.is_some() {
                g.continuation.clear();
            }
            g.compacted_summary = summary;
        }
    }

    pub(super) fn take_settings(&self) -> Option<ResponsesSettings> {
        self.state.lock().ok()?.settings.take()
    }

    pub fn last_usage(&self) -> Option<ResponsesUsage> {
        self.state.lock().ok().and_then(|g| g.last_usage.clone())
    }

    pub fn continuation_len(&self) -> usize {
        self.state.lock().map(|g| g.continuation.len()).unwrap_or(0)
    }

    pub fn take_continuation(&self) -> Vec<OpaqueContinuationItem> {
        self.state
            .lock()
            .map(|mut g| std::mem::take(&mut g.continuation))
            .unwrap_or_default()
    }

    fn record_artifacts(
        &self,
        usage: Option<ResponsesUsage>,
        continuation: Option<Vec<OpaqueContinuationItem>>,
    ) {
        if let Ok(mut g) = self.state.lock() {
            if let Some(u) = usage {
                g.last_usage = Some(u);
            }
            if let Some(items) = continuation {
                g.continuation = items;
            }
        }
    }
}

impl fmt::Debug for OpenAiResponsesTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiResponsesTransport")
            .field("profile_id", &self.plan.profile_id)
            .field("request_url", &self.request_url)
            .field("requested_model", &self.plan.requested_model)
            .field("tool_count", &self.tools.len())
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl ModelTransport for OpenAiResponsesTransport {
    async fn stream_turn(
        &self,
        input: &TurnInput,
        chunks: mpsc::Sender<ModelChunk>,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        if cancel.is_cancelled() {
            return Ok(());
        }

        let opts = {
            let mut g = self
                .state
                .lock()
                .map_err(|_| "responses transport state lock poisoned".to_owned())?;
            g.last_usage = None;
            g.settings = None;
            ResponsesRequestOptions {
                instructions: self.instructions.clone(),
                continuation: g.continuation.clone(),
                compacted_summary: g.compacted_summary.clone(),
                include_encrypted_reasoning: self.include_encrypted_reasoning,
                reasoning_effort: self.reasoning_effort.clone(),
            }
        };
        let mut body = build_responses_request(&self.plan, input, &self.tools, &opts)
            .map_err(|e| scrub_and_bound_error(&e.to_string(), None))?;

        self.budget
            .apply(&mut body, "max_output_tokens", &input.images)?;
        let secret = self
            .credentials
            .resolve(&self.plan)
            .map_err(|e| format!("credential resolution failed: {e}"))?;

        let mut req = self
            .client
            .post(&self.request_url)
            .header("accept", "text/event-stream")
            .json(&body);
        match (self.plan.auth_mode, secret.as_ref()) {
            (AuthMode::BearerKey, Some(s)) => req = req.bearer_auth(s.expose()),
            (AuthMode::BearerKey, None) => {
                return Err("credential resolution returned no secret for bearer auth".into());
            }
            (AuthMode::NoneLocalTrusted, _) => {}
            (AuthMode::AnthropicApiKey, _) => {
                return Err("unsupported auth mode for OpenAI Responses".into());
            }
        }
        req = crate::agents::driver::harness::transport::apply_safe_extra_headers(
            req,
            &self.plan.extra_headers,
        );

        let mut response = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(()),
            res = req.send() => res.map_err(|e| {
                scrub_and_bound_error(&format!("responses request failed: {e}"), secret.as_ref())
            })?,
        };

        let status = response.status();
        if status.is_redirection() {
            return Err(format!(
                "responses request rejected unexpected redirect ({status})"
            ));
        }
        if !status.is_success() {
            let err_msg = read_bounded_http_error(response, &cancel, secret.as_ref()).await;
            return Err(format!("responses HTTP error {status}: {err_msg}"));
        }

        let (mut parser, mut err) = (ResponsesStreamParser::new(), None);
        loop {
            let next = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(()),
                res = response.chunk() => res.map_err(|e| {
                    scrub_and_bound_error(
                        &format!("responses stream read error: {e}"),
                        secret.as_ref(),
                    )
                })?,
            };
            let Some(bytes) = next else { break };
            match parser.feed(&bytes) {
                Ok(parsed) => {
                    if !crate::agents::driver::harness::transport::send_chunks(
                        &chunks, parsed, &cancel,
                    )
                    .await
                    .unwrap_or(false)
                    {
                        return Ok(());
                    }
                    if parser.is_terminal() {
                        break;
                    }
                }
                Err(e) => {
                    err = Some(scrub_and_bound_error(&e.to_string(), secret.as_ref()));
                    break;
                }
            }
        }
        if err.is_none() {
            match parser.finish() {
                Ok(t) => {
                    if !crate::agents::driver::harness::transport::send_chunks(&chunks, t, &cancel)
                        .await
                        .unwrap_or(false)
                    {
                        return Ok(());
                    }
                }
                Err(e) => err = Some(scrub_and_bound_error(&e.to_string(), secret.as_ref())),
            }
        }
        let cont = err.is_none().then(|| {
            parser.take_continuation_items(&self.plan.normalized_route, &self.plan.requested_model)
        });
        if err.is_none()
            && let Ok(mut state) = self.state.lock()
        {
            // Never retain the body, headers, or a credential echoed in a response.
            let keep = |s: &str| {
                s.len() <= 256
                    && !self
                        .plan
                        .extra_headers
                        .values()
                        .any(|v| !v.is_empty() && s.contains(v))
                    && !secret
                        .as_ref()
                        .is_some_and(|v| !v.expose().is_empty() && s.contains(v.expose()))
            };
            let settings = |model: Option<&str>, effort: Option<&str>| ModelSelection {
                model: model.filter(|s| keep(s)).map(str::to_owned),
                effort: effort.filter(|s| keep(s)).map(str::to_owned),
                ..Default::default()
            };
            let (model, effort) = parser.reported_settings();
            state.settings = Some(ResponsesSettings {
                sent: settings(body["model"].as_str(), body["reasoning"]["effort"].as_str()),
                reported: settings(model, effort),
            });
        }
        self.record_artifacts(parser.usage().cloned(), cont);
        err.map_or(Ok(()), Err)
    }
}

async fn read_bounded_http_error(
    response: reqwest::Response,
    cancel: &CancellationToken,
    secret: Option<&RedactedSecret>,
) -> String {
    let buf = crate::agents::driver::harness::transport::read_bounded_body_bytes(
        response,
        MAX_HTTP_ERROR_BODY_BYTES,
        cancel,
    )
    .await
    .unwrap_or_default();
    let body = String::from_utf8_lossy(&buf);
    let raw = crate::agents::driver::harness::transport::extract_error_message(&body);
    scrub_and_bound_error(&raw, secret)
}

fn scrub_and_bound_error(raw: &str, secret: Option<&RedactedSecret>) -> String {
    let pre = match secret.map(RedactedSecret::expose).filter(|s| !s.is_empty()) {
        Some(s) => raw.replace(s, "[REDACTED]"),
        None => raw.to_owned(),
    };
    let scrubbed = redact_and_bound_result(&pre);
    if scrubbed.len() <= MAX_ERROR_MESSAGE_BYTES {
        return scrubbed;
    }
    let mut end = MAX_ERROR_MESSAGE_BYTES;
    while end > 0 && !scrubbed.is_char_boundary(end) {
        end -= 1;
    }
    let mut bounded = scrubbed[..end].to_owned();
    if let Some(open) = bounded
        .rfind("[hidden: ")
        .filter(|&idx| !bounded[idx..].contains(']'))
    {
        bounded.truncate(open);
    }
    bounded
}

#[cfg(test)]
mod tests;
