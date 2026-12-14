//! Shared leaf utilities, error types, primitives, and test helpers for Orbyn crates.

pub mod error;
pub mod util;

#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use error::{CoreError, Result};
