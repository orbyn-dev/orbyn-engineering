//! Direct HTTP/SSE `ModelTransport` implementations for first-party harness profiles.

pub mod anthropic_messages;
pub mod openai_chat;

#[cfg(test)]
mod anthropic_messages_tests;
#[cfg(test)]
mod deepseek_tests;
#[cfg(test)]
mod openai_chat_tests;

use std::collections::BTreeMap;

use orbyn_harness::sanitize_extra_headers;
use reqwest::RequestBuilder;

pub use anthropic_messages::AnthropicMessagesTransport;
pub use openai_chat::{OpenAiChatTransport, TransportError};
pub(in crate::agents::driver::harness) use openai_chat::{
    extract_error_message, read_bounded_body_bytes, send_chunks,
};

/// Applies validated, non-forbidden custom headers onto an outbound provider request,
/// defensively skipping any forbidden auth/host/framing or malformed header.
pub(crate) fn apply_safe_extra_headers(
    mut req: RequestBuilder,
    headers: &BTreeMap<String, String>,
) -> RequestBuilder {
    for (name, value) in sanitize_extra_headers(headers) {
        req = req.header(name.as_str(), value.as_str());
    }
    req
}
