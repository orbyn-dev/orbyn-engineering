//! Git through the installed CLI. Worktrees live in the sibling `<repo>-wt`
//! root, never inside the repository. Repository config can name helpers that
//! run code, so every read disables them.

mod diff_parse;
mod exec;
mod snapshot;
mod unstage;
mod worktree;

pub use exec::is_git_repo;
pub use worktree::{RegisteredWorktree, WorktreeOptions};

pub(crate) use diff_parse::{patch_chunk_is_for, per_file_patch_byte_exact, split_git_patch};
pub(crate) use exec::{
    checkout_root, command, git, git_byte_exact, git_byte_exact_capped, git_hardened,
    git_hardened_capped, git_hardened_output_capped, git_raw, git_version, primary_checkout,
    reads_attributes_from_source, text,
};
pub(crate) use snapshot::{
    branch_diff, commit_diff, diff, diff_between, is_revision, recent_commits, restore_worktree,
    same_tree, snapshot, staged_diff,
};
pub(crate) use unstage::{unstage_hunk, validate_unstage_hunk};
#[allow(unused_imports)]
pub(crate) use worktree::worktree_records;
pub(crate) use worktree::{
    MAX_PURPOSE_CHARS, PURPOSE_RULE, WorktreeRecord, clear_missing_worktree, create_worktree,
    linked_worktrees, populate_submodules, reuses_worktree, valid_purpose, worktree_path,
    worktree_records_hardened, worktree_root, worktree_start,
};

#[cfg(test)]
use super::branch_names;
#[cfg(test)]
use diff_parse::{
    MAX_SYNTHESIZED_UNTRACKED_BYTES, count_file_lines, git_untracked_diff, parse_name_status,
    parse_numstat, per_file_patch, synthesized_untracked_patch, tracked_diff,
};
#[cfg(test)]
use exec::ATTR_SOURCE_FROM;
#[cfg(test)]
use orbyn_contracts::FileDiff;
#[cfg(test)]
use std::path::{Path, PathBuf};

#[cfg(test)]
#[path = "../git_tests.rs"]
mod tests;
