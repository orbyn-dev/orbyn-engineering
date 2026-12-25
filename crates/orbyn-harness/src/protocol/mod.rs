//! Pure wire protocol codecs for first-party harness model transports.
//! Zero network, OS, or storage dependencies.

pub mod anthropic_messages;
pub mod deepseek;
pub mod openai_chat;

#[cfg(test)]
mod anthropic_messages_tests;
#[cfg(test)]
mod openai_chat_tests;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::provider::ProviderProtocol;

/// Maximum single SSE line size accepted before failing closed (4 MiB).
pub const MAX_SSE_LINE_BYTES: usize = 4 * 1024 * 1024;

/// Canonical per-step token usage reported by a provider.
/// Absent fields remain `None`; `reasoning_tokens` is never double-counted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageDelta {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
}

impl UsageDelta {
    pub fn is_empty(&self) -> bool {
        self.input_tokens.is_none()
            && self.output_tokens.is_none()
            && self.cached_read_tokens.is_none()
            && self.cache_write_tokens.is_none()
            && self.reasoning_tokens.is_none()
            && self.total_tokens.is_none()
    }
}

/// Cumulative stream usage tracker where the latest non-empty frame wins.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamUsage {
    latest: Option<UsageDelta>,
}

impl StreamUsage {
    pub fn new() -> Self {
        Self { latest: None }
    }
    pub fn observe(&mut self, delta: UsageDelta) {
        if !delta.is_empty() {
            self.latest = Some(delta);
        }
    }
    pub fn latest(&self) -> Option<&UsageDelta> {
        self.latest.as_ref()
    }
    pub fn into_usage(self) -> Option<UsageDelta> {
        self.latest
    }
}

/// Pure function-tool definition exposed to a model protocol request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// Errors returned by pure wire protocol encoders and streaming parsers.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ProtocolError {
    #[error("protocol mismatch: expected {expected:?}, got {actual:?}")]
    ProtocolMismatch {
        expected: ProviderProtocol,
        actual: ProviderProtocol,
    },
    #[error("tools are not permitted by admitted provider plan '{profile_id}'")]
    ToolsNotPermitted { profile_id: String },
    #[error("invalid tool definition: {0}")]
    InvalidToolDefinition(String),
    #[error("malformed UTF-8 in protocol stream")]
    InvalidUtf8,
    #[error("SSE line exceeds maximum size ({MAX_SSE_LINE_BYTES} bytes)")]
    LineTooLong,
    #[error("malformed JSON payload: {0}")]
    InvalidJson(String),
    #[error("invalid tool call '{call_id}': {reason}")]
    InvalidToolCall { call_id: String, reason: String },
    #[error("provider returned refusal: {0}")]
    Refusal(String),
    #[error("stream truncated ({finish_reason}) before clean completion")]
    Truncated { finish_reason: String },
    #[error("provider protocol error: {0}")]
    ProviderError(String),
}

/// Incremental UTF-8 safe Server-Sent Events (SSE) line decoder.
#[derive(Clone, Debug, Default)]
pub struct SseLineDecoder {
    pending: Vec<u8>,
}

impl SseLineDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, ProtocolError> {
        let mut lines = Vec::new();
        let mut start = 0;
        while let Some(rel) = bytes[start..].iter().position(|&b| b == b'\n') {
            let nl = start + rel;
            let seg = &bytes[start..nl];
            if self.pending.len().saturating_add(seg.len()) > MAX_SSE_LINE_BYTES {
                self.pending.clear();
                return Err(ProtocolError::LineTooLong);
            }
            self.pending.extend_from_slice(seg);
            if self.pending.last() == Some(&b'\r') {
                self.pending.pop();
            }
            let raw = std::mem::take(&mut self.pending);
            lines.push(String::from_utf8(raw).map_err(|_| ProtocolError::InvalidUtf8)?);
            start = nl + 1;
        }
        let tail = &bytes[start..];
        if !tail.is_empty() {
            if self.pending.len().saturating_add(tail.len()) > MAX_SSE_LINE_BYTES {
                self.pending.clear();
                return Err(ProtocolError::LineTooLong);
            }
            self.pending.extend_from_slice(tail);
            if let Err(err) = std::str::from_utf8(&self.pending)
                && err.error_len().is_some()
            {
                self.pending.clear();
                return Err(ProtocolError::InvalidUtf8);
            }
        }
        Ok(lines)
    }

    pub fn finish(&mut self) -> Result<Option<String>, ProtocolError> {
        if self.pending.is_empty() {
            return Ok(None);
        }
        if self.pending.last() == Some(&b'\r') {
            self.pending.pop();
        }
        let raw = std::mem::take(&mut self.pending);
        Ok(Some(
            String::from_utf8(raw).map_err(|_| ProtocolError::InvalidUtf8)?,
        ))
    }
}
