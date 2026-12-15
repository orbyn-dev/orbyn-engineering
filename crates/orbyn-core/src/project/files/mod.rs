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
pub(crate) use scope_guard::{inside, names_git, open_inside, opened_path};
