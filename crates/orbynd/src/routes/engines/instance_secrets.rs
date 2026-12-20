//! Settings › per-instance secret environment variables.
//!
//! Secret values live exclusively in the OS keychain through `orbyn_core::credentials::InstanceSecrets`.
//! `GET` returns `{ available, keys }` (key names only, NEVER values). `PUT` and `DELETE` are
//! `local_only` + `Person` routes with redacted error responses so no secret value ever leaves.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, put};
use orbyn_core::credentials::{InstanceSecretError, InstanceSecretStatus};
use serde::Deserialize;

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiFailure, ApiJson, ApiResult, AppState};

#[derive(Deserialize)]
struct SecretValueInput {
    value: String,
}

pub fn routes(state: AppState) -> Router<AppState> {
    let writes = Router::new()
        .route(
            "/api/settings/provider-instances/{id}/secrets/{key}",
            put(save_secret).delete(remove_secret),
        )
        .route_layer(from_fn_with_state(state.clone(), local_only));
    Router::new()
        .route(
            "/api/settings/provider-instances/{id}/secrets",
            get(list_secrets),
        )
        .merge(writes)
        .route_layer(from_fn_with_state(state, redact_errors))
}

/// Fixed error messages with zero secret text.
fn refuse(error: InstanceSecretError) -> ApiFailure {
    let (status, code, message) = match error {
        InstanceSecretError::InvalidInstanceId => (
            StatusCode::BAD_REQUEST,
            "invalid_instance_id",
            "Invalid provider instance id.",
        ),
        InstanceSecretError::InvalidKey => (
            StatusCode::BAD_REQUEST,
            "invalid_key",
            "Invalid environment variable name.",
        ),
        InstanceSecretError::RefusedKey => (
            StatusCode::BAD_REQUEST,
            "refused_key",
            "This environment variable name is not allowed.",
        ),
        InstanceSecretError::InvalidValue => (
            StatusCode::BAD_REQUEST,
            "invalid_value",
            "The secret value is empty, too long, or contains a NUL byte.",
        ),
        InstanceSecretError::TooManyKeys => (
            StatusCode::BAD_REQUEST,
            "too_many_keys",
            "Too many secrets are saved for this instance.",
        ),
        InstanceSecretError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "keychain_unavailable",
            "There is no usable keychain on this computer.",
        ),
        InstanceSecretError::Blocked => (
            StatusCode::CONFLICT,
            "keychain_blocked",
            "The keychain refused for now. Unlock it and try again.",
        ),
        InstanceSecretError::Failed => (
            StatusCode::SERVICE_UNAVAILABLE,
            "keychain_failed",
            "The keychain could not be used. Try again.",
        ),
    };
    ApiFailure::new(status, code, message)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, InstanceSecretError> + Send + 'static,
) -> ApiResult<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result.map_err(refuse),
        Err(_) => Err(refuse(InstanceSecretError::Failed)),
    }
}

/// Runs a keychain-touching Core call off the async thread. A binding refusal is a `CoreError`
/// with its own status and code, so no secret text or internal error leaks.
async fn blocking_core<T: Send + 'static>(
    work: impl FnOnce() -> orbyn_core::Result<T> + Send + 'static,
) -> ApiResult<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => Ok(result?),
        Err(_) => Err(ApiFailure::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "keychain_failed",
            "The keychain could not be used. Try again.",
        )),
    }
}

async fn list_secrets(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    Ok(Json::<InstanceSecretStatus>(
        blocking(move || core.instance_secret_keys(&id)).await?,
    ))
}

async fn save_secret(
    State(state): State<AppState>,
    Path((id, key)): Path<(String, String)>,
    ApiJson(input): ApiJson<SecretValueInput>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let status =
        blocking_core(move || core.save_connection_secret(&id, &key, &input.value)).await?;
    state.core.engines.invalidate().await;
    Ok(Json(status))
}

async fn remove_secret(
    State(state): State<AppState>,
    Path((id, key)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let status = blocking_core(move || core.remove_connection_secret(&id, &key)).await?;
    state.core.engines.invalidate().await;
    Ok(Json(status))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbyn_core::credentials::{Credentials, DEV_SERVICE, Failure, MemoryBackend};
    use orbyn_core::{Core, CoreConfig};
    use serde_json::{Value, json};

    use super::super::fixture::{self, TempDir};

    const SECRET: &str = "sk-live-0123456789abcdef9876543210";

    struct Served {
        inner: fixture::Served,
        memory: Arc<MemoryBackend>,
    }

    async fn serve(name: &str, remote: bool) -> Served {
        let folder = TempDir::new(&format!("orbynd-instsec-{name}"));
        let dir = folder.path().to_owned();
        let memory = Arc::new(MemoryBackend::default());
        let core = Arc::new(
            Core::open(CoreConfig::new(dir, "http://127.0.0.1:1".into()))
                .unwrap()
                .with_credentials(Credentials::new(memory.clone(), DEV_SERVICE)),
        );
        let inner = fixture::serve_with_core(
            core,
            folder,
            fixture::person_access("the-key"),
            remote,
            "token",
        );
        Served { inner, memory }
    }

    impl Served {
        async fn call(
            &self,
            method: &str,
            path: &str,
            body: Option<Value>,
            person: bool,
        ) -> (u16, Value, String) {
            self.inner
                .call_raw(
                    method,
                    path,
                    body,
                    Some("token"),
                    person.then_some("the-key"),
                    None,
                )
                .await
        }
    }

    #[tokio::test]
    async fn save_list_and_delete_never_echo_secret_values() {
        let s = serve("roundtrip", false).await;

        let (code, body, raw) = s
            .call(
                "GET",
                "/api/settings/provider-instances/opencode-work/secrets",
                None,
                false,
            )
            .await;
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body, json!({ "available": true, "keys": [] }));

        let (code, body, raw) = s
            .call(
                "PUT",
                "/api/settings/provider-instances/opencode-work/secrets/OPENAI_API_KEY",
                Some(json!({ "value": SECRET })),
                true,
            )
            .await;
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            body,
            json!({ "available": true, "keys": ["OPENAI_API_KEY"] })
        );
        assert!(!raw.contains(SECRET));

        let (code, body, raw) = s
            .call(
                "GET",
                "/api/settings/provider-instances/opencode-work/secrets",
                None,
                false,
            )
            .await;
        assert_eq!(code, 200, "{raw}");
        assert_eq!(
            body,
            json!({ "available": true, "keys": ["OPENAI_API_KEY"] })
        );
        assert!(!raw.contains(SECRET));

        let (code, body, raw) = s
            .call(
                "DELETE",
                "/api/settings/provider-instances/opencode-work/secrets/OPENAI_API_KEY",
                None,
                true,
            )
            .await;
        assert_eq!(code, 200, "{raw}");
        assert_eq!(body, json!({ "available": true, "keys": [] }));
        assert!(!raw.contains(SECRET));
    }

    #[tokio::test]
    async fn writes_require_local_and_person_key_and_redact_errors() {
        let remote = serve("remote", true).await;
        let (code, body, raw) = remote
            .call(
                "PUT",
                "/api/settings/provider-instances/work/secrets/OPENAI_API_KEY",
                Some(json!({ "value": SECRET })),
                true,
            )
            .await;
        assert_eq!(code, 403, "{raw}");
        assert_eq!(body["code"], "local_only");
        assert!(!raw.contains(SECRET));

        let local = serve("local-guards", false).await;
        // Missing person key is refused on PUT and DELETE.
        let (code, _, raw) = local
            .call(
                "PUT",
                "/api/settings/provider-instances/work/secrets/OPENAI_API_KEY",
                Some(json!({ "value": SECRET })),
                false,
            )
            .await;
        assert_eq!(code, 403, "{raw}");
        assert!(!raw.contains(SECRET));

        // Refused env key returns 400 and never echoes value.
        let (code, body, raw) = local
            .call(
                "PUT",
                "/api/settings/provider-instances/work/secrets/PATH",
                Some(json!({ "value": SECRET })),
                true,
            )
            .await;
        assert_eq!(code, 400, "{raw}");
        assert_eq!(body["code"], "refused_key");
        assert!(!raw.contains(SECRET));

        // Unavailable keychain reports available=false on GET and 503 on PUT.
        local.memory.fail_with(Some(Failure::Unusable));
        let (code, body, _) = local
            .call(
                "GET",
                "/api/settings/provider-instances/work/secrets",
                None,
                false,
            )
            .await;
        assert_eq!(code, 200);
        assert_eq!(body, json!({ "available": false, "keys": [] }));

        let (code, body, raw) = local
            .call(
                "PUT",
                "/api/settings/provider-instances/work/secrets/OPENAI_API_KEY",
                Some(json!({ "value": SECRET })),
                true,
            )
            .await;
        assert_eq!(code, 503, "{raw}");
        assert_eq!(body["code"], "keychain_unavailable");
        assert!(!raw.contains(SECRET));
    }
}
