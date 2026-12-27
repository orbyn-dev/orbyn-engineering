//! OpenAI Chat Completions and local-endpoint HTTP/SSE `ModelTransport`.
//!
//! Redirects are disabled (`Policy::none()`), loopback routes disable ambient
//! proxies (`.no_proxy()`), credentials are resolved just-in-time and dropped
//! before streaming, and all error strings are scrubbed.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::StreamExt;
use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, ChatCompletionsStreamParser, ChatRequestOptions,
    DeepSeekChatOptions, DeepSeekError, DeepSeekReasoningContinuation, ModelChunk, ModelTransport,
    ProtocolError, ProviderProtocol, ProviderValidationError, ToolDefinition, TurnInput,
    UsageDelta, build_chat_request_with_options, build_deepseek_chat_request, is_loopback_route,
    normalize_and_validate_route,
};
use reqwest::{Client, StatusCode, redirect};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::credentials::{
    CredentialError, HarnessCredentialResolver, RedactedSecret,
};
use crate::agents::driver::harness::receipts::redact_and_bound_result;

pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ERROR_BODY_BYTES: usize = 4096;
const MAX_ERROR_MESSAGE_BYTES: usize = 512;

/// Typed transport error for [`OpenAiChatTransport`]. Never carries raw secrets.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum TransportError {
    #[error(transparent)]
    InvalidRoute(#[from] ProviderValidationError),
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error(transparent)]
    DeepSeek(#[from] DeepSeekError),
    #[error(transparent)]
    Credential(#[from] CredentialError),
    #[error("provider redirect rejected (HTTP {status})")]
    RedirectRejected { status: u16 },
    #[error("provider rate limited (HTTP 429){}", format_retry_after(*.retry_after_secs))]
    RateLimited { retry_after_secs: Option<u64> },
    #[error("provider returned HTTP {status}: {message}")]
    HttpStatus { status: u16, message: String },
    #[error("provider HTTP transport failed: {0}")]
    RequestFailed(String),
    #[error("failed to initialize HTTP client: {0}")]
    ClientInit(String),
    #[error("provider request cancelled")]
    Cancelled,
}

fn format_retry_after(secs: Option<u64>) -> String {
    secs.map_or_else(String::new, |s| format!("; retry after {s}s"))
}

/// Direct HTTP/SSE `ModelTransport` for OpenAI Chat Completions and local endpoints.
pub struct OpenAiChatTransport {
    pub(crate) budget: crate::agents::driver::harness::request_budget::RequestBudget,
    plan: AdmittedProviderPlan,
    credentials: Arc<dyn HarnessCredentialResolver>,
    tools: Vec<ToolDefinition>,
    request_options: ChatRequestOptions,
    deepseek_options: Option<DeepSeekChatOptions>,
    client: Client,
    last_usage: Arc<Mutex<Option<UsageDelta>>>,
    reasoning_continuation: Arc<Mutex<DeepSeekReasoningContinuation>>,
}

impl OpenAiChatTransport {
    pub fn new(
        plan: AdmittedProviderPlan,
        credentials: Arc<dyn HarnessCredentialResolver>,
        tools: Vec<ToolDefinition>,
    ) -> Result<Self, TransportError> {
        if plan.protocol != ProviderProtocol::OpenAiChatCompletions {
            return Err(TransportError::Protocol(ProtocolError::ProtocolMismatch {
                expected: ProviderProtocol::OpenAiChatCompletions,
                actual: plan.protocol,
            }));
        }
        let allow_local = is_loopback_route(&plan.normalized_route);
        let validated = normalize_and_validate_route(&plan.normalized_route, allow_local)?;
        if validated != plan.normalized_route {
            return Err(TransportError::InvalidRoute(
                ProviderValidationError::MalformedUrl,
            ));
        }

        let mut builder = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT);
        if allow_local {
            builder = builder.no_proxy();
        }
        let client = builder
            .build()
            .map_err(|e| TransportError::ClientInit(redact_and_bound_result(&e.to_string())))?;
        Ok(Self {
            budget: Default::default(),
            plan,
            credentials,
            tools,
            request_options: ChatRequestOptions::default(),
            deepseek_options: None,
            client,
            last_usage: Arc::new(Mutex::new(None)),
            reasoning_continuation: Arc::new(Mutex::new(DeepSeekReasoningContinuation::new())),
        })
    }

    pub fn with_request_options(mut self, options: ChatRequestOptions) -> Self {
        self.request_options = options;
        self
    }

    pub fn with_deepseek_options(mut self, options: DeepSeekChatOptions) -> Self {
        self.deepseek_options = Some(options);
        self
    }

    pub fn with_reasoning_continuation(
        mut self,
        continuation: DeepSeekReasoningContinuation,
    ) -> Self {
        self.reasoning_continuation = Arc::new(Mutex::new(continuation));
        self
    }

    pub fn clear_reasoning_continuation(&self) {
        if let Ok(mut g) = self.reasoning_continuation.lock() {
            g.clear();
        }
    }

    pub fn has_reasoning_continuation(&self, turn_id: &str) -> bool {
        self.reasoning_continuation
            .lock()
            .map(|g| {
                g.has_for(
                    &self.plan.normalized_route,
                    &self.plan.requested_model,
                    turn_id,
                )
            })
            .unwrap_or(false)
    }

    fn remove_reasoning_continuation(&self, turn_id: &str) {
        if let Ok(mut g) = self.reasoning_continuation.lock() {
            g.remove(
                &self.plan.normalized_route,
                &self.plan.requested_model,
                turn_id,
            );
        }
    }

    fn record_reasoning_continuation(&self, turn_id: &str, reasoning: String) {
        if let Ok(mut g) = self.reasoning_continuation.lock() {
            g.record(
                self.plan.normalized_route.clone(),
                self.plan.requested_model.clone(),
                turn_id.to_owned(),
                reasoning,
            );
        }
    }

    pub fn final_request_url(&self) -> &str {
        &self.plan.normalized_route
    }

    pub fn plan(&self) -> &AdmittedProviderPlan {
        &self.plan
    }

    pub fn last_usage(&self) -> Option<UsageDelta> {
        self.last_usage.lock().ok().and_then(|g| g.clone())
    }

    fn set_last_usage(&self, usage: Option<UsageDelta>) {
        if let Ok(mut g) = self.last_usage.lock() {
            *g = usage;
        }
    }

    pub async fn stream_turn_typed(
        &self,
        input: &TurnInput,
        chunks: mpsc::Sender<ModelChunk>,
        cancel: CancellationToken,
    ) -> Result<(), TransportError> {
        if cancel.is_cancelled() {
            return Err(TransportError::Cancelled);
        }
        let mut payload = if let Some(ds_opts) = &self.deepseek_options {
            let continuation = self
                .reasoning_continuation
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            build_deepseek_chat_request(&self.plan, input, &self.tools, ds_opts, &continuation)?
        } else {
            build_chat_request_with_options(&self.plan, input, &self.tools, &self.request_options)?
        };
        self.budget
            .apply(
                &mut payload,
                if self.deepseek_options.is_some() {
                    "max_tokens"
                } else {
                    "max_completion_tokens"
                },
                &input.images,
            )
            .map_err(TransportError::RequestFailed)?;
        let secret = self.credentials.resolve(&self.plan)?;

        let mut req = self
            .client
            .post(self.final_request_url())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .json(&payload);

        match self.plan.auth_mode {
            AuthMode::NoneLocalTrusted => {}
            AuthMode::BearerKey => {
                let token = secret
                    .as_ref()
                    .ok_or(TransportError::Credential(CredentialError::Missing))?;
                req = req.bearer_auth(token.expose());
            }
            AuthMode::AnthropicApiKey => {
                return Err(TransportError::Credential(
                    CredentialError::UnsupportedAuthMode,
                ));
            }
        }
        req = super::apply_safe_extra_headers(req, &self.plan.extra_headers);

        self.set_last_usage(None);
        self.remove_reasoning_continuation(&input.run_id);
        let response = send_and_check_status(req, secret, &cancel).await?;

        let mut parser = ChatCompletionsStreamParser::new();
        let mut stream = response.bytes_stream();
        loop {
            let next = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(TransportError::Cancelled),
                item = stream.next() => item,
            };
            let Some(item) = next else { break };
            let bytes = item.map_err(|e| {
                TransportError::RequestFailed(redact_and_bound_result(&e.to_string()))
            })?;
            let emitted = parser.push_bytes(&bytes).map_err(scrub_protocol_error)?;
            let saw_complete = emitted.iter().any(|c| matches!(c, ModelChunk::Complete));
            if saw_complete {
                self.set_last_usage(parser.usage().cloned());
                if self.deepseek_options.is_some()
                    && let Some(rc) = parser.take_reasoning_content()
                {
                    self.record_reasoning_continuation(&input.run_id, rc);
                }
            }
            if !send_chunks(&chunks, emitted, &cancel).await? || saw_complete {
                if !saw_complete {
                    self.set_last_usage(parser.usage().cloned());
                }
                return Ok(());
            }
        }
        let trailing = parser.finish().map_err(scrub_protocol_error)?;
        self.set_last_usage(parser.usage().cloned());
        if self.deepseek_options.is_some()
            && let Some(rc) = parser.take_reasoning_content()
        {
            self.record_reasoning_continuation(&input.run_id, rc);
        }
        let _ = send_chunks(&chunks, trailing, &cancel).await?;
        Ok(())
    }
}

#[async_trait]
impl ModelTransport for OpenAiChatTransport {
    async fn stream_turn(
        &self,
        input: &TurnInput,
        chunks: mpsc::Sender<ModelChunk>,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        match self.stream_turn_typed(input, chunks, cancel).await {
            Ok(()) | Err(TransportError::Cancelled) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    }
}

pub(super) async fn send_and_check_status(
    req: reqwest::RequestBuilder,
    secret: Option<RedactedSecret>,
    cancel: &CancellationToken,
) -> Result<reqwest::Response, TransportError> {
    let response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(TransportError::Cancelled),
        res = req.send() => res.map_err(|e| {
            TransportError::RequestFailed(scrub_error_text(&e.to_string(), secret.as_ref()))
        })?,
    };

    let status = response.status();
    if status.is_redirection() {
        drop(secret);
        return Err(TransportError::RedirectRejected {
            status: status.as_u16(),
        });
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        let retry_after_secs = parse_retry_after(response.headers());
        drop(secret);
        return Err(TransportError::RateLimited { retry_after_secs });
    }
    if !status.is_success() {
        let body = read_bounded_body(response, cancel).await?;
        let message = extract_and_scrub_error(&body, secret.as_ref());
        drop(secret);
        return Err(TransportError::HttpStatus {
            status: status.as_u16(),
            message,
        });
    }
    drop(secret);
    Ok(response)
}

pub(in crate::agents::driver::harness) async fn send_chunks(
    tx: &mpsc::Sender<ModelChunk>,
    items: Vec<ModelChunk>,
    cancel: &CancellationToken,
) -> Result<bool, TransportError> {
    for chunk in items {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(TransportError::Cancelled),
            sent = tx.send(chunk) => if sent.is_err() { return Ok(false); },
        }
    }
    Ok(true)
}

pub(super) fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
}

pub(in crate::agents::driver::harness) async fn read_bounded_body_bytes(
    response: reqwest::Response,
    max_bytes: usize,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, TransportError> {
    let mut stream = response.bytes_stream();
    let mut buf = Vec::new();
    while buf.len() < max_bytes {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(TransportError::Cancelled),
            item = stream.next() => item,
        };
        let Some(Ok(chunk)) = next else { break };
        let take = chunk.len().min(max_bytes.saturating_sub(buf.len()));
        buf.extend_from_slice(&chunk[..take]);
    }
    Ok(buf)
}

pub(super) async fn read_bounded_body(
    response: reqwest::Response,
    cancel: &CancellationToken,
) -> Result<String, TransportError> {
    let buf = read_bounded_body_bytes(response, MAX_ERROR_BODY_BYTES, cancel).await?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

pub(in crate::agents::driver::harness) fn extract_error_message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(|m| m.as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| body.trim().to_owned())
}

pub(super) fn extract_and_scrub_error(body: &str, secret: Option<&RedactedSecret>) -> String {
    let raw = extract_error_message(body);
    if raw.is_empty() {
        return "upstream request failed".into();
    }
    scrub_error_text(&raw, secret)
}

pub(super) fn scrub_error_text(text: &str, secret: Option<&RedactedSecret>) -> String {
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

pub(super) fn scrub_protocol_error(err: ProtocolError) -> ProtocolError {
    match err {
        ProtocolError::InvalidJson(msg) => ProtocolError::InvalidJson(scrub_error_text(&msg, None)),
        ProtocolError::InvalidToolCall { call_id, reason } => ProtocolError::InvalidToolCall {
            call_id: scrub_error_text(&call_id, None),
            reason: scrub_error_text(&reason, None),
        },
        ProtocolError::Refusal(msg) => ProtocolError::Refusal(scrub_error_text(&msg, None)),
        ProtocolError::ProviderError(msg) => {
            ProtocolError::ProviderError(scrub_error_text(&msg, None))
        }
        ProtocolError::InvalidToolDefinition(msg) => {
            ProtocolError::InvalidToolDefinition(scrub_error_text(&msg, None))
        }
        other => other,
    }
}
