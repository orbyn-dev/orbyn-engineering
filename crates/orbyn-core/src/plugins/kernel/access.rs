//! Per-call plugin plumbing. The stacked runtime slice adds typed dependency access, in-flight
//! cancellation bookkeeping and handler failure classification on top of this request marker.

use super::registry::Registry;

/// Identifies the requesting plugin during factory execution.
pub(crate) struct ServiceAccess<'a> {
    pub(super) registry: &'a Registry,
    pub(super) requester: usize,
}
