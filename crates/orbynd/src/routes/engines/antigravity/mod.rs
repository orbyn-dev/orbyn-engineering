//! Antigravity (`agy`) status, 4-method auth configuration, OAuth login flow, and managed runtime routes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Extension, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use orbyn_contracts::{
    AntigravityAuthFlow, AntigravityAuthMethod, AntigravityAuthPhase, AntigravityAuthStart,
    AntigravityAuthSubmit, AntigravityConfigUpdate, AntigravityInstanceBody,
    AntigravityRuntimeSource, AntigravityRuntimeStatus, AntigravityStatus,
};
use orbyn_core::CoreError;
use orbyn_core::agents::antigravity::auth::{
    AntigravityLoginSession, AuthFlowPhase, AuthFlowSnapshot, ConfigureAntigravityAuth,
    GEMINI_KEY_ENGINE, VERTEX_KEY_ENGINE,
};
use orbyn_core::agents::antigravity::profile::{
    AntigravityAuthMethod as CoreAuthMethod, DEFAULT_INSTANCE_ID,
};
use orbyn_core::agents::antigravity::runtime::{ExecutableSource, resolve_managed};
use orbyn_core::credentials::CredentialError;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::error::Category;
use tokio::sync::oneshot;

use crate::http::{ApiFailure, ApiJson, ApiResult, AppState, to_the_end};

const LOGIN_STEP_WAIT: Duration = Duration::from_millis(250);

struct TrackedLogin {
    session: Arc<AntigravityLoginSession>,
    cancel_tx: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
struct AntigravitySessions {
    entries: Mutex<HashMap<String, TrackedLogin>>,
}

impl AntigravitySessions {
    fn snapshot(&self, instance_id: &str) -> Option<AuthFlowSnapshot> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(instance_id)
            .map(|entry| entry.session.snapshot())
    }

    fn get(&self, instance_id: &str) -> Option<Arc<AntigravityLoginSession>> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(instance_id)
            .map(|entry| entry.session.clone())
    }

    fn cancel(&self, instance_id: &str) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = entries.get_mut(instance_id) {
            if let Some(tx) = entry.cancel_tx.take() {
                let _ = tx.send(());
            }
            entry.session.cancel();
        }
    }

    fn remove(&self, instance_id: &str) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(mut entry) = entries.remove(instance_id) {
            if let Some(tx) = entry.cancel_tx.take() {
                let _ = tx.send(());
            }
            entry.session.cancel();
        }
    }

    fn insert(&self, instance_id: &str, session: Arc<AntigravityLoginSession>) {
        self.remove(instance_id);
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                instance_id.to_owned(),
                TrackedLogin {
                    session: session.clone(),
                    cancel_tx: Some(cancel_tx),
                },
            );
        tokio::spawn(async move {
            tokio::select! {
                _ = cancel_rx => session.cancel(),
                _ = session.wait() => {}
            }
        });
    }
}

pub fn routes(state: AppState) -> Router<AppState> {
    let writes = Router::new()
        .route("/api/engines/antigravity/config", put(configure))
        .route("/api/engines/antigravity/auth/start", post(auth_start))
        .route("/api/engines/antigravity/auth/submit", post(auth_submit))
        .route("/api/engines/antigravity/auth/cancel", post(auth_cancel))
        .route("/api/engines/antigravity/auth/logout", post(auth_logout))
        .route(
            "/api/engines/antigravity/runtime/install",
            post(runtime_install),
        )
        .route("/api/engines/antigravity/runtime", delete(runtime_remove))
        .route_layer(from_fn_with_state(
            state.clone(),
            super::engine_credentials::local_only,
        ));
    Router::new()
        .route("/api/engines/antigravity/status", get(status))
        .merge(writes)
        .layer(Extension(Arc::new(AntigravitySessions::default())))
        .route_layer(from_fn_with_state(
            state,
            super::engine_credentials::redact_errors,
        ))
}

#[derive(Deserialize)]
struct InstanceQuery {
    #[serde(default)]
    instance_id: Option<String>,
}

fn normalize_instance_id(raw: Option<&str>) -> String {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_INSTANCE_ID)
        .to_owned()
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn to_core_method(method: AntigravityAuthMethod) -> CoreAuthMethod {
    match method {
        AntigravityAuthMethod::OauthPersonal => CoreAuthMethod::OauthPersonal,
        AntigravityAuthMethod::OauthBusiness => CoreAuthMethod::OauthBusiness,
        AntigravityAuthMethod::GeminiApiKey => CoreAuthMethod::GeminiApiKey,
        AntigravityAuthMethod::AgentPlatform => CoreAuthMethod::AgentPlatform,
    }
}

fn to_wire_method(method: CoreAuthMethod) -> AntigravityAuthMethod {
    match method {
        CoreAuthMethod::OauthPersonal => AntigravityAuthMethod::OauthPersonal,
        CoreAuthMethod::OauthBusiness => AntigravityAuthMethod::OauthBusiness,
        CoreAuthMethod::GeminiApiKey => AntigravityAuthMethod::GeminiApiKey,
        CoreAuthMethod::AgentPlatform => AntigravityAuthMethod::AgentPlatform,
    }
}

fn to_wire_phase(phase: AuthFlowPhase) -> AntigravityAuthPhase {
    match phase {
        AuthFlowPhase::Idle => AntigravityAuthPhase::Idle,
        AuthFlowPhase::Starting => AntigravityAuthPhase::Starting,
        AuthFlowPhase::Waiting => AntigravityAuthPhase::Waiting,
        AuthFlowPhase::Verifying => AntigravityAuthPhase::Verifying,
        AuthFlowPhase::Succeeded => AntigravityAuthPhase::Succeeded,
        AuthFlowPhase::Failed => AntigravityAuthPhase::Failed,
        AuthFlowPhase::Cancelled => AntigravityAuthPhase::Cancelled,
    }
}

fn credential_failure(error: CredentialError) -> ApiFailure {
    let (status, code, msg) = match error {
        CredentialError::UnknownEngine => (
            StatusCode::NOT_FOUND,
            "not_found",
            "This engine does not keep a key.",
        ),
        CredentialError::Off => (
            StatusCode::CONFLICT,
            "opt_in_off",
            "Turn on keeping a key for this engine first.",
        ),
        CredentialError::InvalidKey => (
            StatusCode::BAD_REQUEST,
            "invalid_key",
            "The key is empty, too long or has a space or line break.",
        ),
        CredentialError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "keychain_unavailable",
            "There is no usable keychain on this computer.",
        ),
        CredentialError::Blocked => (
            StatusCode::CONFLICT,
            "keychain_blocked",
            "The keychain refused for now. Unlock it and try again.",
        ),
        CredentialError::AccessDenied => (
            StatusCode::CONFLICT,
            "keychain_access_denied",
            orbyn_core::credentials::KEYCHAIN_ACCESS_DENIED_MESSAGE,
        ),
        CredentialError::Failed => (
            StatusCode::SERVICE_UNAVAILABLE,
            "keychain_failed",
            "The keychain could not be used. Try again.",
        ),
    };
    ApiFailure::new(status, code, msg)
}

fn clear_antigravity_keys(
    core: &orbyn_core::Core,
    method: CoreAuthMethod,
) -> Result<(), ApiFailure> {
    let engines: &[&str] = match method {
        CoreAuthMethod::GeminiApiKey => &[GEMINI_KEY_ENGINE],
        CoreAuthMethod::AgentPlatform => &[VERTEX_KEY_ENGINE],
        CoreAuthMethod::OauthPersonal | CoreAuthMethod::OauthBusiness => {
            &[GEMINI_KEY_ENGINE, VERTEX_KEY_ENGINE]
        }
    };
    for engine in engines {
        match core.remove_engine_credentials_key(engine) {
            Ok(_) | Err(CredentialError::Unavailable | CredentialError::UnknownEngine) => {}
            Err(err) => return Err(credential_failure(err)),
        }
        match core.set_engine_credentials_opt_in(engine, false) {
            Ok(_) | Err(CredentialError::Unavailable | CredentialError::UnknownEngine) => {}
            Err(err) => return Err(credential_failure(err)),
        }
    }
    Ok(())
}

fn optional_body<T: Default + DeserializeOwned>(
    headers: &HeaderMap,
    body: &[u8],
) -> Result<T, ApiFailure> {
    if body.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(T::default());
    }
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(|s| s.trim().to_ascii_lowercase())
        .is_some_and(|e| {
            e == "application/json" || (e.starts_with("application/") && e.ends_with("+json"))
        });
    if !is_json {
        return Err(ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "Expected request with `Content-Type: application/json`",
        ));
    }
    let mut de = serde_json::Deserializer::from_slice(body);
    let parsed: T = serde_path_to_error::deserialize(&mut de).map_err(|err| {
        let msg = match err.inner().classify() {
            Category::Data => match err.path().iter().next() {
                Some(field) => format!("The request body is not valid: the field `{field}` has a value this route does not accept."),
                None => "The request body is not valid: it does not match what this route expects.".to_owned(),
            },
            Category::Syntax | Category::Eof => "The request body is not valid JSON.".to_owned(),
            Category::Io => "The request body could not be read.".to_owned(),
        };
        ApiFailure::new(StatusCode::BAD_REQUEST, "invalid_input", &msg)
    })?;
    de.end().map_err(|_| {
        ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "The request body is not valid JSON.",
        )
    })?;
    Ok(parsed)
}

async fn build_status(
    state: &AppState,
    sessions: &AntigravitySessions,
    instance_id: &str,
) -> AntigravityStatus {
    let auth = state.core.antigravity.auth_status(instance_id);
    let flow = sessions.snapshot(instance_id).unwrap_or(AuthFlowSnapshot {
        phase: auth.phase,
        authorization_url: auth.authorization_url,
        message: auth.message,
    });
    let resolved = state.core.antigravity.resolve_binary(None).await.ok();
    let managed = resolve_managed(state.core.antigravity.data_dir())
        .ok()
        .flatten();
    let runtime = AntigravityRuntimeStatus {
        installed: resolved.is_some(),
        source: match resolved.as_ref().map(|exe| exe.source) {
            Some(ExecutableSource::Managed) => AntigravityRuntimeSource::Managed,
            Some(ExecutableSource::Path | ExecutableSource::Override) => {
                AntigravityRuntimeSource::Path
            }
            None => AntigravityRuntimeSource::None,
        },
        version: resolved.as_ref().and_then(|exe| exe.version.clone()),
        path: resolved
            .as_ref()
            .map(|exe| exe.executable_path.to_string_lossy().into_owned()),
        managed_installed: managed.is_some(),
        managed_version: managed.and_then(|exe| exe.version),
    };
    AntigravityStatus {
        instance_id: auth.instance_id,
        auth_method: to_wire_method(auth.active_method),
        signed_in: auth.signed_in,
        gcp_project: non_empty(auth.gcp_project),
        gcp_location: non_empty(auth.gcp_location),
        gemini_key_saved: auth.gemini_key_saved,
        vertex_key_saved: auth.vertex_key_saved,
        auth_flow: AntigravityAuthFlow {
            phase: to_wire_phase(flow.phase),
            authorization_url: flow.authorization_url,
            message: flow.message,
        },
        runtime,
    }
}

async fn status(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<AntigravitySessions>>,
    Query(query): Query<InstanceQuery>,
) -> ApiResult<impl IntoResponse> {
    let instance_id = normalize_instance_id(query.instance_id.as_deref());
    Ok(Json(build_status(&state, &sessions, &instance_id).await))
}

async fn configure(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<AntigravitySessions>>,
    ApiJson(body): ApiJson<AntigravityConfigUpdate>,
) -> ApiResult<impl IntoResponse> {
    let instance_id = normalize_instance_id(body.instance_id.as_deref());
    let method = to_core_method(body.auth_method);
    let clear_key = body.clear_api_key.unwrap_or(false) && body.api_key.is_none();
    let input = ConfigureAntigravityAuth {
        method,
        gcp_project: body.gcp_project.unwrap_or_default(),
        gcp_location: body.gcp_location.unwrap_or_default(),
        api_key: body.api_key,
    };
    let core = state.core.clone();
    let id_for_task = instance_id.clone();
    tokio::task::spawn_blocking(move || -> Result<(), ApiFailure> {
        if clear_key {
            clear_antigravity_keys(&core, method)?;
        }
        core.antigravity.configure_auth(&id_for_task, &input)?;
        Ok(())
    })
    .await
    .map_err(|_| {
        ApiFailure::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Task failed.",
        )
    })??;
    sessions.remove(&instance_id);
    state.core.engines.invalidate().await;
    Ok(Json(build_status(&state, &sessions, &instance_id).await))
}

async fn auth_start(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<AntigravitySessions>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let body: AntigravityAuthStart = optional_body(&headers, &body)?;
    let instance_id = normalize_instance_id(body.instance_id.as_deref());
    if let Some(method) = body.auth_method {
        let core_method = to_core_method(method);
        if !core_method.uses_browser() {
            return Err(CoreError::Invalid(
                "Only Google account and Gemini Enterprise use browser sign-in.".into(),
            )
            .into());
        }
        let current = state.core.antigravity.auth_status(&instance_id);
        let input = ConfigureAntigravityAuth {
            method: core_method,
            gcp_project: current.gcp_project,
            gcp_location: current.gcp_location,
            api_key: None,
        };
        let core = state.core.clone();
        let id_for_task = instance_id.clone();
        tokio::task::spawn_blocking(move || core.antigravity.configure_auth(&id_for_task, &input))
            .await
            .map_err(|_| {
                ApiFailure::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "Task failed.",
                )
            })??;
    } else if !state
        .core
        .antigravity
        .auth_status(&instance_id)
        .active_method
        .uses_browser()
    {
        return Err(CoreError::Invalid(
            "Switch to Google account or Gemini Enterprise before starting browser sign-in.".into(),
        )
        .into());
    }
    sessions.cancel(&instance_id);
    let session = Arc::new(
        state
            .core
            .antigravity
            .start_login(&instance_id, None)
            .await?,
    );
    sessions.insert(&instance_id, session.clone());
    let mut rx = session.subscribe();
    let _ = tokio::time::timeout(
        LOGIN_STEP_WAIT,
        rx.wait_for(|s| s.phase != AuthFlowPhase::Starting),
    )
    .await;
    Ok(Json(build_status(&state, &sessions, &instance_id).await))
}

async fn auth_submit(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<AntigravitySessions>>,
    ApiJson(body): ApiJson<AntigravityAuthSubmit>,
) -> ApiResult<impl IntoResponse> {
    let instance_id = normalize_instance_id(body.instance_id.as_deref());
    let session = sessions.get(&instance_id).ok_or_else(|| {
        CoreError::Invalid("Start Google sign-in before submitting a code.".into())
    })?;
    session.submit_code(&body.code_or_url).await?;
    let mut rx = session.subscribe();
    let _ = tokio::time::timeout(
        LOGIN_STEP_WAIT,
        rx.wait_for(|s| {
            matches!(
                s.phase,
                AuthFlowPhase::Succeeded | AuthFlowPhase::Failed | AuthFlowPhase::Cancelled
            )
        }),
    )
    .await;
    if session.snapshot().phase == AuthFlowPhase::Succeeded {
        state.core.engines.invalidate().await;
    }
    Ok(Json(build_status(&state, &sessions, &instance_id).await))
}

async fn auth_cancel(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<AntigravitySessions>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let body: AntigravityInstanceBody = optional_body(&headers, &body)?;
    let instance_id = normalize_instance_id(body.instance_id.as_deref());
    sessions.cancel(&instance_id);
    Ok(Json(build_status(&state, &sessions, &instance_id).await))
}

async fn auth_logout(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<AntigravitySessions>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let body: AntigravityInstanceBody = optional_body(&headers, &body)?;
    let instance_id = normalize_instance_id(body.instance_id.as_deref());
    sessions.remove(&instance_id);
    state.core.antigravity.logout(&instance_id, None).await?;
    state.core.engines.invalidate().await;
    Ok(Json(build_status(&state, &sessions, &instance_id).await))
}

async fn runtime_install(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<AntigravitySessions>>,
    Query(query): Query<InstanceQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let body: AntigravityInstanceBody = optional_body(&headers, &body)?;
    let instance_id =
        normalize_instance_id(query.instance_id.as_deref().or(body.instance_id.as_deref()));
    let antigravity = state.core.antigravity.clone();
    to_the_end(async move { antigravity.install_managed().await.map(|_| ()) }).await?;
    state.core.engines.invalidate().await;
    Ok(Json(build_status(&state, &sessions, &instance_id).await))
}

async fn runtime_remove(
    State(state): State<AppState>,
    Extension(sessions): Extension<Arc<AntigravitySessions>>,
    Query(query): Query<InstanceQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let body: AntigravityInstanceBody = optional_body(&headers, &body)?;
    let instance_id =
        normalize_instance_id(query.instance_id.as_deref().or(body.instance_id.as_deref()));
    let antigravity = state.core.antigravity.clone();
    tokio::task::spawn_blocking(move || antigravity.remove_managed())
        .await
        .map_err(|_| {
            ApiFailure::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "Task failed.",
            )
        })??;
    state.core.engines.invalidate().await;
    Ok(Json(build_status(&state, &sessions, &instance_id).await))
}

#[cfg(test)]
mod tests;
