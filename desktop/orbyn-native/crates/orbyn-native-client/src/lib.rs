//! Loopback-only `orbynd` supervisor, typed HTTP client backed directly by
//! `orbyn-contracts`, and incremental SSE parser/stream.

pub mod api;
pub mod auth;
pub mod client;
pub mod sse;
pub mod state;
pub mod supervisor;

pub use auth::{AuthCredentials, OriginError, validate_loopback_http_url};
pub use client::{ClientError, OrbyndClient, SseStream};
pub use sse::{SseEvent, SseParser};
pub use supervisor::{
    OrbyndSupervisor, StartupInfo, SupervisorError, parse_startup_line, read_service_file,
};
