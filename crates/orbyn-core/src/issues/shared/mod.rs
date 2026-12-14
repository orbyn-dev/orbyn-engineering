//! Shared issue-tracker primitives, validation, framing, caching, and Core helpers.

pub(in crate::issues) mod desk;
pub(in crate::issues) mod find;
pub(in crate::issues) mod frame;
pub(in crate::issues) mod host;
pub(in crate::issues) mod query;
pub(in crate::issues) mod scopes_read;
pub(in crate::issues) mod source;
pub(in crate::issues) mod template;
pub(in crate::issues) mod validate;
pub(in crate::issues) mod watch;
