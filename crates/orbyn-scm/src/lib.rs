//! Standalone source-control engines: Git, Jujutsu, forge CLI adapters,
//! branch naming, hunk staging, commit-text validation, attribution helpers,
//! and local structural VCS (`sem`) execution/parsing/validation.

pub mod attribution;
pub mod branch_names;
pub mod commit_text;
pub mod forge;
pub mod git;
pub mod hunk_staging;
pub mod jj;
pub mod sem;
