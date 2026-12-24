//! Reading and editing a thread's checkout. Every path passes the same write
//! scope engines do, so `..` and symlinks cannot leave the checkout, and Git's
//! own folder is out of reach. An edit names the revision it started from; a file
//! that moved on since then is reported, never overwritten.

mod editors;
mod ops;
mod scope_guard;

#[cfg(test)]
mod tests;

pub use editors::installed_editors;
pub(crate) use editors::{FILE_MANAGER, resolve_editor_launch, spawn_external};
pub(crate) use ops::atomic_write;
pub(crate) use scope_guard::{inside, names_git, open_inside, opened_path};

/// What a plain read returns; a larger file is `truncated` until asked for in full.
pub(super) const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;
/// What a `full` read returns at most. Past it the read is refused, never cut.
pub(super) const MAX_FULL_READ_BYTES: u64 = 32 * 1024 * 1024;
pub(super) const MAX_HITS: usize = 200;
