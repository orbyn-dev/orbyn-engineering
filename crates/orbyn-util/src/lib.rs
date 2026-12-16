//! Shared leaf utilities, error types, primitives, and test helpers for Orbyn crates.

pub mod device_name;
pub mod error;
pub mod link_scan;
pub mod path_patterns;
pub mod text_models;
pub mod util;

#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use error::{CoreError, Result};
pub use util::local_device_name;
