//! Plumbing shared by every route: state, errors, JSON bodies, activity and access.

use std::collections::HashMap;

use axum::extract::Query;
use axum::http::{HeaderMap, HeaderValue, header};
use orbyn_core::CoreError;

pub mod access;
mod activity;
pub mod compression;
mod error;
pub mod etag;
mod json;
pub mod mux;
mod state;

pub use activity::note_activity;
pub use error::{ApiFailure, ApiResult};
pub use json::{ApiJson, deserialize_json_value};
pub use state::{AppState, LOCAL_USER};

pub type QueryMap = Query<HashMap<String, String>>;

/// Runs an update to the end even when the client goes away, because stopping an
/// installer partway could leave a half-written engine.
pub async fn to_the_end<T: Send + 'static>(
    work: impl std::future::Future<Output = orbyn_core::Result<T>> + Send + 'static,
) -> orbyn_core::Result<T> {
    tokio::spawn(work)
        .await
        .map_err(|error| CoreError::Internal(format!("The update stopped: {error}")))?
}

/// Ensures `Vary: Accept-Encoding` is present on a response's headers.
pub(super) fn ensure_vary_accept_encoding(headers: &mut HeaderMap) {
    let has_vary = headers
        .get_all(header::VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|v| v == "*" || v.eq_ignore_ascii_case("accept-encoding"));
    if !has_vary {
        headers.append(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    }
}
