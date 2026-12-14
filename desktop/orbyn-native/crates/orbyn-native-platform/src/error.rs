//! Error types for native OS platform shell operations.

use thiserror::Error;

/// Recoverable error returned by native OS platform operations.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PlatformError {
    /// The operation requires execution on the OS UI main thread.
    #[error("this operation must run on the OS main thread")]
    MainThreadRequired,
    /// The operation is not supported on the current operating system.
    #[error("unsupported platform operation: {0}")]
    UnsupportedPlatform(&'static str),
    /// The underlying native OS API reported a failure.
    #[error("native platform API error: {0}")]
    NativeApi(String),
}
