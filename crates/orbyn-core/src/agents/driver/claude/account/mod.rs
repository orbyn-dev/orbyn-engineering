//! Claude account management: per-instance environment, in-app sign-in (`claude auth login`),
//! `cedar_ember` reset credits, and MCP OAuth helpers.

pub mod auth;
pub mod credits;
pub mod env;
pub mod mcp_oauth;
