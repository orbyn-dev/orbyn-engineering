#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used)]

pub mod bridge;
pub mod client;
pub mod config;
pub mod dto;
mod dto_project;
#[cfg(test)]
mod dto_tests;
pub mod error;
pub mod sse;

pub use bridge::MobileBridge;
pub use client::MobileClient;
pub use config::{
    DEFAULT_REQUEST_TIMEOUT, DEFAULT_STREAM_CONNECT_TIMEOUT, MAX_REQUEST_TIMEOUT,
    MAX_STREAM_CONNECT_TIMEOUT, MobileConfig, validate_endpoint_url,
};
pub use dto::{
    MobileActionKind, MobileApprovalCard, MobileApprovalState, MobileBotBadge, MobileBotRole,
    MobileBotState, MobileDiffSummary, MobileFileDiffRow, MobileFollowUpTarget, MobileHandoffEdge,
    MobilePlanStepView, MobilePlanView, MobileTeamStrip, MobileThreadSummary, project_approval,
    project_bot_state, project_diff_summary, project_session_plan, project_team_strip,
    project_team_strip_with_handoff, project_thread_summary,
};
pub use error::MobileError;
pub use sse::{MAX_FRAME_BYTES, MobileEvent, SseParser};
