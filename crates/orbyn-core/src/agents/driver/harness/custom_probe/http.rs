//! Shared bounded HTTP, header, model-list parsing, and error-scrubbing helpers
//! for explicit custom endpoint probes and free pre-save model discovery.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use futures_util::StreamExt;
use orbyn_harness::{AuthMode, DEFAULT_ANTHROPIC_VERSION, ProviderProfile, ProviderProtocol};
use reqwest::{Client, RequestBuilder, StatusCode, redirect};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::credentials::RedactedSecret;
use crate::agents::driver::harness::receipts::redact_and_bound_result;

pub(super) const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const MAX_PROBE_BODY_BYTES: usize = 64 * 1024;
pub(super) const MAX_DISCOVER_MODELS_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_ERROR_MESSAGE_BYTES: usize = 512;

pub(super) fn build_probe_client(
    timeout: Duration,
    is_loopback: bool,
    secret: Option<&RedactedSecret>,
) -> Result<Client, String> {
    let mut builder = Client::builder()
        .redirect(redirect::Policy::none())
        .connect_timeout(timeout)
        .timeout(timeout);
    if is_loopback {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|err| scrub_error_text(&err.to_string(), secret))
}

pub(super) fn redirect_err(status: StatusCode) -> String {
    format!("provider redirect rejected (HTTP {})", status.as_u16())
}

pub(super) async fn send_authed(
    mut req: RequestBuilder,
    profile: &ProviderProfile,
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

pub(super) async fn read_bounded_body(
    response: reqwest::Response,
    max_bytes: usize,
    cancel: &CancellationToken,
    secret: Option<&RedactedSecret>,
) -> Result<String, String> {
    let (mut stream, mut buf) = (response.bytes_stream(), Vec::new());
    while buf.len() < max_bytes {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("probe cancelled".into()),
            item = stream.next() => item,
        };
        match next {
            Some(Ok(chunk)) => {
                let take = chunk.len().min(max_bytes.saturating_sub(buf.len()));
                buf.extend_from_slice(&chunk[..take]);
            }
            Some(Err(err)) => return Err(scrub_error_text(&err.to_string(), secret)),
            None => break,
        }
    }
    if cancel.is_cancelled() {
        return Err("probe cancelled".into());
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

pub(super) fn parse_discovered_models(body: &str) -> Result<Vec<String>, String> {
    let val = serde_json::from_str::<Value>(body)
        .map_err(|_| "models endpoint returned invalid JSON".to_owned())?;
    let mut seen = BTreeSet::new();
    Ok(val
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|id| !id.is_empty() && !id.chars().any(char::is_control))
        .filter(|id| seen.insert((*id).to_owned()))
        .map(str::to_owned)
        .collect())
}

pub(super) async fn format_http_error(
    status: StatusCode,
    resp: reqwest::Response,
    cancel: &CancellationToken,
    secret: Option<&RedactedSecret>,
) -> String {
    match read_bounded_body(resp, MAX_PROBE_BODY_BYTES, cancel, secret).await {
        Ok(body) => format!(
            "HTTP {}: {}",
            status.as_u16(),
            extract_and_scrub_error(&body, secret)
        ),
        Err(err) => err,
    }
}

pub(super) fn extract_and_scrub_error(body: &str, secret: Option<&RedactedSecret>) -> String {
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
