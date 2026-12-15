//! Shared issue-tracker primitives, validation, framing, caching, and Core helpers.

pub(in crate::issues) mod desk;
pub(in crate::issues) mod find;
pub(in crate::issues) mod scopes_read;
pub(in crate::issues) mod watch;

pub(in crate::issues) use orbyn_issues::{frame, query, source, validate};
