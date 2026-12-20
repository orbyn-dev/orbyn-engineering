//! Diagnostics, database repair, the telemetry endpoint check, automatic pull and
//! storage cleanup. Cleanup removes a worktree only through `git worktree remove`
//! with no force, so Git itself keeps anything uncommitted, and it never touches a
//! worktree a live thread uses or a folder Orbyn did not make.

mod cleanup;
mod git_rules;
mod repair;
mod sync;

/// One day in seconds, shared by the cleanup cadence and worktree age rules.
pub(super) const DAY: i64 = 24 * 60 * 60;

#[cfg(test)]
mod tests;
