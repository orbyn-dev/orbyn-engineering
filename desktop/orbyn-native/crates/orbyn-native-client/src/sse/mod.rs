//! Incremental SSE parser, typed event decoder, and resilient reconnect stream.

pub mod events;
pub mod parser;
pub mod resilient;

pub use events::{
    DecodeEventError, StreamControl, StreamControlKind, StreamEvent, StreamHello, StreamTopic,
    ToolCallUpdate, decode_sse_event,
};
pub use parser::{SseEvent, SseParser};
pub use resilient::{
    BackoffConfig, ResilientEvent, ResilientSseConfig, ResilientSseStream, StreamStatus,
};
