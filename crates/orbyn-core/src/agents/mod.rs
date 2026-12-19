//! Agent engines, drivers, native sessions, usage and the streams they produce.

pub mod acp_registry;
pub mod antigravity;
pub(crate) mod attention;
pub mod context_recovery;
pub(crate) mod cursor_usage;
pub mod deepseek;
pub mod driver;
pub mod earlier;
pub mod engines;
mod history;
pub mod provider_list;
mod providers;

pub(crate) use providers::model_favorites;
mod runtime;
pub mod usage;
#[cfg(test)]
mod usage_multi_pc_tests;

pub use history::{claude_history, history_import, native_sessions, titles};
pub(crate) use providers::adapter;
pub use providers::adapter::KernelProviderSelector;
pub(crate) use providers::defaults;
pub(crate) use providers::instance_store::{refuse_confined_server_url, run_server_url};
pub use providers::{
    capabilities, permission_modes, provider_facts, readiness, selection, text_models,
};
pub use runtime::{acp_mcp_bridge, agent_access, console, sse, triage};
pub(crate) use runtime::{engine_tools, tools_report};
