//! Native Anthropic Messages HTTP/SSE `ModelTransport`.
//!
//! Redirects are disabled (`Policy::none()`), loopback routes disable ambient
//! proxies (`.no_proxy()`), credentials are resolved just-in-time and dropped
//! before streaming, signed continuation blocks stay route-and-model-bound,
//! and all error strings are scrubbed.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures_util::StreamExt;
use orbyn_harness::{
    AdmittedProviderPlan, AnthropicMessagesStreamParser, AnthropicRequestOptions,
    AnthropicSignedBlock, AuthMode, DEFAULT_ANTHROPIC_VERSION, DeepSeekMessagesOptions, ModelChunk,
    ModelTransport, ProtocolError, ProviderProtocol, ProviderValidationError, ToolDefinition,
    TurnInput, UsageDelta, build_anthropic_request, build_deepseek_messages_request,
    is_loopback_route, normalize_and_validate_route,
};
use reqwest::{Client, StatusCode, redirect};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::openai_chat::{
    CONNECT_TIMEOUT, TransportError, extract_and_scrub_error, parse_retry_after, read_bounded_body,
    scrub_error_text, scrub_protocol_error, send_chunks,
};
use crate::agents::driver::harness::credentials::{CredentialError, HarnessCredentialResolver};
use crate::agents::driver::harness::receipts::redact_and_bound_result;

/// Direct HTTP/SSE `ModelTransport` for native Anthropic Messages endpoints.
pub struct AnthropicMessagesTransport {
    plan: AdmittedProviderPlan,
    credentials: Arc<dyn HarnessCredentialResolver>,
    tools: Vec<ToolDefinition>,
    request_options: AnthropicRequestOptions,
    deepseek_options: Option<DeepSeekMessagesOptions>,
    client: Client,
    last_usage: Arc<Mutex<Option<UsageDelta>>>,
    signed_continuation: Arc<Mutex<Vec<AnthropicSignedBlock>>>,
}

impl AnthropicMessagesTransport {
    pub fn new(
        plan: AdmittedProviderPlan,
        credentials: Arc<dyn HarnessCredentialResolver>,
        tools: Vec<ToolDefinition>,
    ) -> Result<Self, TransportError> {
        if plan.protocol != ProviderProtocol::AnthropicMessages {
            return Err(TransportError::Protocol(ProtocolError::ProtocolMismatch {
                expected: ProviderProtocol::AnthropicMessages,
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
            plan,
            credentials,
            tools,
            request_options: AnthropicRequestOptions::default(),
            deepseek_options: None,
            client,
            last_usage: Arc::new(Mutex::new(None)),
            signed_continuation: Arc::new(Mutex::new(Vec::new())),
        })
    }

    pub fn with_request_options(mut self, options: AnthropicRequestOptions) -> Self {
        self.request_options = options;
        self
    }

    pub fn with_deepseek_options(mut self, options: DeepSeekMessagesOptions) -> Self {
        self.deepseek_options = Some(options);
        self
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

    /// Takes the route-and-model-bound signed continuation blocks captured from
    /// the most recent completed turn.
    pub fn take_signed_continuation(&self) -> Vec<AnthropicSignedBlock> {
        self.signed_continuation
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default()
    }

    fn set_last_usage(&self, usage: Option<UsageDelta>) {
        if let Ok(mut g) = self.last_usage.lock() {
            *g = usage;
        }
    }

    fn set_signed_continuation(&self, blocks: Vec<AnthropicSignedBlock>) {
        if let Ok(mut g) = self.signed_continuation.lock() {
            *g = blocks;
        }
    }

    fn snapshot_signed_continuation(&self) -> Vec<AnthropicSignedBlock> {
        self.signed_continuation
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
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

        let (payload, anthropic_version) = if let Some(ds_opts) = &self.deepseek_options {
            let mut effective_ds = ds_opts.clone();
            if effective_ds.base.signed_continuation.is_empty() && !input.tool_results.is_empty() {
                effective_ds.base.signed_continuation = self.snapshot_signed_continuation();
            }
            let version = effective_ds.base.anthropic_version.trim().to_owned();
            let anthropic_version = if version.is_empty() {
                DEFAULT_ANTHROPIC_VERSION.to_owned()
            } else {
                version
            };
            let payload =
                build_deepseek_messages_request(&self.plan, input, &self.tools, &effective_ds)?;
            (payload, anthropic_version)
        } else {
            let mut effective_opts = self.request_options.clone();
            if effective_opts.signed_continuation.is_empty() && !input.tool_results.is_empty() {
                effective_opts.signed_continuation = self.snapshot_signed_continuation();
            }
            let version = effective_opts.anthropic_version.trim().to_owned();
            let anthropic_version = if version.is_empty() {
                DEFAULT_ANTHROPIC_VERSION.to_owned()
            } else {
                version
            };
            let payload = build_anthropic_request(&self.plan, input, &self.tools, &effective_opts)?;
            (payload, anthropic_version)
        };
        let secret = self.credentials.resolve(&self.plan)?;

        let mut req = self
            .client
            .post(self.final_request_url())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .header("anthropic-version", anthropic_version.as_str())
            .json(&payload);

        match self.plan.auth_mode {
            AuthMode::NoneLocalTrusted => {}
            AuthMode::AnthropicApiKey => {
                let token = secret
                    .as_ref()
                    .ok_or(TransportError::Credential(CredentialError::Missing))?;
                req = req.header("x-api-key", token.expose());
            }
            AuthMode::BearerKey => {
                let token = secret
                    .as_ref()
                    .ok_or(TransportError::Credential(CredentialError::Missing))?;
                req = req.bearer_auth(token.expose());
            }
        }
        req = super::apply_safe_extra_headers(req, &self.plan.extra_headers);

        self.set_last_usage(None);
        self.set_signed_continuation(Vec::new());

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
            let body = read_bounded_body(response, &cancel).await?;
            let message = extract_and_scrub_error(&body, secret.as_ref());
            drop(secret);
            return Err(TransportError::HttpStatus {
                status: status.as_u16(),
                message,
            });
        }
        drop(secret);

        let mut parser = AnthropicMessagesStreamParser::new();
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
                self.set_signed_continuation(
                    parser.take_signed_blocks(
                        &self.plan.normalized_route,
                        &self.plan.requested_model,
                    ),
                );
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
        self.set_signed_continuation(
            parser.take_signed_blocks(&self.plan.normalized_route, &self.plan.requested_model),
        );
        let _ = send_chunks(&chunks, trailing, &cancel).await?;
        Ok(())
    }
}

#[async_trait]
impl ModelTransport for AnthropicMessagesTransport {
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
