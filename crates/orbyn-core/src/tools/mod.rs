//! MCP, skills and workflow scripts.

pub mod antigravity_skills;
pub mod claude_skills;
pub mod fx_skills;
pub mod inspect_artifact;
pub mod local_skills;
pub mod mcp;
pub mod output_reduction;
pub mod pi_skills;
pub mod security_review;
pub mod skills;
pub mod skills_index;
pub mod skills_pin;
pub mod skills_refresh;
pub mod workflow_scripts;

pub use mcp::apps as mcp_apps;
pub use mcp::tools as mcp_tools;
