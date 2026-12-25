//! Monotonic in-memory write revision counter for HTTP cache validation.

use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) struct WriteRevisions(AtomicU64);

impl Default for WriteRevisions {
    fn default() -> Self {
        Self(AtomicU64::new(1))
    }
}

impl WriteRevisions {
    pub(crate) fn current(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
    pub(crate) fn bump(&self) {
        self.0.fetch_add(1, Ordering::Release);
    }
}

impl crate::Store {
    /// Monotonic counter bumped after every store commit or reset.
    pub fn write_revision(&self) -> u64 {
        self.revisions.current()
    }
}
