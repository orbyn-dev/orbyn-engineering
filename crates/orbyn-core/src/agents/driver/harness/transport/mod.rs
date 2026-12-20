//! Direct HTTP/SSE `ModelTransport` implementations for first-party harness profiles.

pub mod anthropic_messages;
pub mod openai_chat;

#[cfg(test)]
mod anthropic_messages_tests;
#[cfg(test)]
mod deepseek_tests;
#[cfg(test)]
mod openai_chat_tests;

pub use anthropic_messages::AnthropicMessagesTransport;
pub use openai_chat::{OpenAiChatTransport, TransportError};
