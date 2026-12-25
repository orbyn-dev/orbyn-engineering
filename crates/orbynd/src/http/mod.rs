//! Plumbing shared by every route: state, errors, JSON bodies, activity and access.

pub mod access;
mod activity;
pub mod compression;
mod detached;
mod error;
pub mod etag;
mod json;
pub mod mux;
mod query;
mod state;

pub use activity::note_activity;
pub use detached::to_the_end;
pub use error::{ApiFailure, ApiResult};
pub use json::{ApiJson, deserialize_json_value};
pub use query::QueryMap;
pub use state::{AppState, LOCAL_USER};

/// Keep synchronous SQLite work off the async request executor.
pub(crate) async fn blocking_read<T: Send + 'static>(
    read: impl FnOnce() -> T + Send + 'static,
) -> Result<T, orbyn_core::CoreError> {
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|error| orbyn_core::CoreError::Internal(error.to_string()))
}
