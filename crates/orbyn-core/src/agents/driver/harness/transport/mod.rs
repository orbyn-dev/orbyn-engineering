//! Direct HTTP/SSE `ModelTransport` implementations for first-party harness profiles.

pub mod openai_chat;

#[cfg(test)]
mod openai_chat_tests;

pub use openai_chat::{OpenAiChatTransport, TransportError};
