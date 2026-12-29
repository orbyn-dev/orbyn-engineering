//! Frozen input, limit, and event schema for `orbyn-harness`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::tools::{ToolOutcome, ToolResult};

/// Default finite step bound for a single turn.
pub const DEFAULT_MAX_STEPS: usize = 16;
/// Default finite byte cap for streamed text output in one turn (2 MiB).
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
/// Default finite event cap emitted for a single turn.
pub const DEFAULT_MAX_EVENTS: usize = 16_384;
/// Default bounded internal transport channel capacity.
pub const DEFAULT_STREAM_CHANNEL_CAPACITY: usize = 32;

/// Validation error returned when a turn's finite bounds are invalid.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HarnessError {
    #[error("invalid turn limits: {0} must be greater than zero")]
    InvalidLimits(&'static str),
}

/// Explicit finite bounds enforced by `run_turn`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnLimits {
    /// Maximum model steps per turn, enforced by `run_turn_with_host`.
    pub max_steps: usize,
    pub max_output_bytes: usize,
    pub max_events: usize,
    pub stream_channel_capacity: usize,
}

impl Default for TurnLimits {
    fn default() -> Self {
        Self {
            max_steps: DEFAULT_MAX_STEPS,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            max_events: DEFAULT_MAX_EVENTS,
            stream_channel_capacity: DEFAULT_STREAM_CHANNEL_CAPACITY,
        }
    }
}

impl TurnLimits {
    /// Ensures every configured bound is finite and strictly positive.
    pub fn validate(&self) -> Result<(), HarnessError> {
        if self.max_steps == 0 {
            return Err(HarnessError::InvalidLimits("max_steps"));
        }
        if self.max_output_bytes == 0 {
            return Err(HarnessError::InvalidLimits("max_output_bytes"));
        }
        if self.max_events == 0 {
            return Err(HarnessError::InvalidLimits("max_events"));
        }
        if self.stream_channel_capacity == 0 {
            return Err(HarnessError::InvalidLimits("stream_channel_capacity"));
        }
        Ok(())
    }
}

/// Pure input handed to the harness turn loop.
///
/// Keeps `user_prompt` and `context` separate and never carries internal URLs,
/// environment variables, out-of-scope paths, or credentials.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnInput {
    pub run_id: String,
    pub thread_id: String,
    pub user_prompt: String,
    /// In-memory only. Core must reauthorize attachments on every new turn.
    #[serde(skip)]
    pub images: Vec<TurnImage>,
    pub context: String,
    pub model: Option<String>,
    pub limits: TurnLimits,
    #[serde(default)]
    pub tool_results: Vec<ToolResult>,
}

/// Terminal outcome emitted at most once per turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnOutcome {
    Completed,
    Cancelled,
    Failed(String),
}

/// Frozen event stream emitted by `run_turn`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HarnessEvent {
    TextStart {
        message_id: String,
    },
    TextDelta {
        message_id: String,
        delta: String,
    },
    TextEnd {
        message_id: String,
    },
    ToolCall {
        call_id: String,
        name: String,
        arguments: serde_json::Value,
    },
    ToolResult {
        call_id: String,
        name: String,
        outcome: ToolOutcome,
    },
    Leftover(Box<HarnessEvent>),
    Finished(TurnOutcome),
}

/// An authorized image, never a path or caller-supplied URL. Core owns full
/// decoding and dimensions/size limits before creating these transport inputs.
#[derive(Clone, PartialEq, Eq)]
pub struct TurnImage {
    dimensions: Option<(u32, u32)>,
    pub(crate) media_type: &'static str,
    pub(crate) bytes: std::sync::Arc<[u8]>,
}

impl TurnImage {
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, &'static str> {
        let media_type = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            "image/jpeg"
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            "image/webp"
        } else if bytes.starts_with(b"GIF89a") || bytes.starts_with(b"GIF87a") {
            "image/gif"
        } else {
            return Err("Unsupported image data");
        };
        Ok(Self {
            dimensions: None,
            media_type,
            bytes: bytes.into(),
        })
    }

    /// Carry the dimensions from Core's bounded decoder without decoding again.
    pub fn from_decoded_bytes(
        bytes: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<Self, &'static str> {
        if width == 0 || height == 0 {
            return Err("Missing image dimensions");
        }
        let mut image = Self::from_bytes(bytes)?;
        image.dimensions = Some((width, height));
        Ok(image)
    }

    pub fn dimensions(&self) -> Option<(u32, u32)> {
        self.dimensions
    }

    pub(crate) fn encoded(&self) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(self.bytes.as_ref())
    }

    pub(crate) fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.media_type, self.encoded())
    }

    pub fn media_type(&self) -> &'static str {
        self.media_type
    }

    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }
}

impl std::fmt::Debug for TurnImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnImage")
            .field("media_type", &self.media_type)
            .field("bytes", &"[REDACTED]")
            .finish()
    }
}
