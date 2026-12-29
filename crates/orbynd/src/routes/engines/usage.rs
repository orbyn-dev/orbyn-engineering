//! Usage and rate limits.

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use futures_util::Stream;
use orbyn_contracts::{ConsumeResetCreditRequest, OrgBillingConnectRequest, UsageScanProgress};
use orbyn_core::agents::driver::claude::account::{credits, env as claude_env};
use orbyn_core::agents::usage::billing::org::OrgBillingError;
use orbyn_core::agents::usage::requests::parse_cursor;

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiFailure, ApiJson, ApiResult, AppState};

pub fn routes(state: AppState) -> Router<AppState> {
    let reset_credit_routes = Router::new()
        .route("/api/engines/{id}/reset-credits", get(reset_credits))
        .route(
            "/api/engines/{id}/reset-credits/redeem",
            post(redeem_reset_credit),
        )
        .route_layer(from_fn_with_state(state.clone(), redact_errors));

    let org_billing_writes = Router::new()
        .route(
            "/api/usage/billing/org/{provider}",
            put(connect_org_billing).delete(disconnect_org_billing),
        )
        .route_layer(from_fn_with_state(state.clone(), local_only));

    let org_billing_routes = Router::new()
        .route("/api/usage/billing/org", get(org_billing_overview))
        .route(
            "/api/usage/billing/org/{provider}/reconcile",
            get(reconcile_org_billing),
        )
        .merge(org_billing_writes)
        .route_layer(from_fn_with_state(state, redact_errors));

    Router::new()
        .route("/api/usage", get(usage).post(usage))
        .route("/api/usage/refresh", post(refresh_usage))
        .route("/api/usage/scan", get(scan_progress))
        .route("/api/usage/requests", get(usage_requests))
        .route("/api/usage/sessions", get(usage_sessions))
        .route("/api/usage/agents", get(usage_agents))
        .route("/api/limits", get(limits_overview))
        .route("/api/threads/{id}/limits", get(thread_limits))
        .route("/api/engines/{id}/limits", get(engine_limits))
        .merge(reset_credit_routes)
        .merge(org_billing_routes)
}

fn period(query: &HashMap<String, String>) -> ApiResult<Option<u32>> {
    query
        .get("days")
        .map(|days| {
            days.parse().map_err(|_| {
                ApiFailure::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_input",
                    "`days` must be a number.",
                )
            })
        })
        .transpose()
}

/// Set once Usage has been read, which is what makes the next launch warm the scan.
pub const USAGE_OPENED: &str = "usage_opened";

fn device_selector(query: &HashMap<String, String>) -> Option<&str> {
    query
        .get("device")
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

async fn usage(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    if state.core.setting(USAGE_OPENED)?.is_none() {
        state.core.set_setting(USAGE_OPENED, "1")?;
    }
    let settings = state.core.settings()?;
    let days = period(&query)?;
    let device = device_selector(&query);
    // Cursor bills to the account: bring its history up to date when the person saved a key. A
    // failure leaves the report as the store holds it.
    let _ = state.core.refresh_cursor_usage(days).await;
    if state.core.account.is_usage_sync_active() {
        let core = state.core.clone();
        tokio::spawn(async move {
            let _ = core.sync_usage_now().await;
        });
    }
    Ok(Json(
        state
            .core
            .usage_report_for_device(&settings, days, device)
            .await?,
    ))
}

/// Reads history and limits again from their sources, and rereads prices.
async fn refresh_usage(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    state.core.usage.forget();
    let settings = state.core.settings()?;
    let days = period(&query)?;
    let device = device_selector(&query);
    // Cursor bills to the account: bring its history up to date when the person saved a key. A
    // failure leaves the report as the store holds it.
    let _ = state.core.refresh_cursor_usage(days).await;
    if state.core.account.is_usage_sync_active() {
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            state.core.sync_usage_now(),
        )
        .await;
    }
    Ok(Json(
        state
            .core
            .usage_report_for_device(&settings, days, device)
            .await?,
    ))
}

/// How far the usage scan has got, while it runs. It never waits on the scan.
async fn scan_progress(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.core.usage.scan_progress())
}

/// The `usage-scan` stream topic: the progress now, then each changed value, the same wire shape as
/// `GET /api/usage/scan`. Core bumps the change watch on a scan start or end and on every file count.
pub(crate) fn scan_progress_stream(
    core: &orbyn_core::Core,
) -> impl Stream<Item = UsageScanProgress> + use<> {
    core.usage.scan_progress_stream()
}

/// Request-level usage rows with identity, canonical counters and cost evidence. Paginated by
/// `before`; kept separate from `/api/usage` totals, `/api/limits` quota and account billing.
async fn usage_requests(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let settings = state.core.settings()?;
    let days = period(&query)?;
    let before = parse_cursor(query.get("before").map(String::as_str)).map_err(|_| {
        ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "`before` must be a number.",
        )
    })?;
    let limit = query
        .get("limit")
        .map(|raw| {
            raw.parse::<u32>().map_err(|_| {
                ApiFailure::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_input",
                    "`limit` must be a number.",
                )
            })
        })
        .transpose()?;
    Ok(Json(
        state
            .core
            .usage_request_page(&settings, days, before, limit)?,
    ))
}

fn forced(query: &HashMap<String, String>) -> bool {
    query.get("force").is_some_and(|value| value == "true")
}

/// Per-session cumulative usage, context occupancy and timing, read from effective request
/// rows. `thread` narrows the page to one session (the composer's strip); kept separate from
/// `/api/usage` totals, `/api/usage/requests` rows and limits.
async fn usage_sessions(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let days = period(&query)?;
    let thread = query
        .get("thread")
        .map(String::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty());
    Ok(Json(state.core.usage_session_page(days, thread)?))
}

/// Per-agent totals over effective local request rows. Local only: a peer snapshot carries no
/// bot attribution. Optional `days` and `engine` narrow the window and one engine family.
async fn usage_agents(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let settings = state.core.settings()?;
    let days = period(&query)?;
    let engine = query
        .get("engine")
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    Ok(Json(
        state.core.usage_agent_page(&settings, days, engine).await?,
    ))
}

async fn limits_overview(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.limits_overview(forced(&query)).await?))
}

async fn thread_limits(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let engine = state.core.thread(&id)?.engine;
    Ok(Json(
        state.core.engine_limits(&engine, forced(&query)).await?,
    ))
}

async fn engine_limits(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.engine_limits(&id, forced(&query)).await?))
}

async fn reset_credits(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let (_, config_dir, _) = state.core.engines.claude_instance_config(&id)?;
    let resolved = claude_env::resolve_config_dir(config_dir.as_deref());
    let result = credits::read_reset_credits(resolved.as_deref(), None).await?;
    Ok(Json(result))
}

async fn redeem_reset_credit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ConsumeResetCreditRequest>,
) -> ApiResult<impl IntoResponse> {
    let (_, config_dir, _) = state.core.engines.claude_instance_config(&id)?;
    let resolved = claude_env::resolve_config_dir(config_dir.as_deref());
    let result = credits::consume_reset_credit(resolved.as_deref(), None, &body).await?;
    state.core.usage.forget();
    Ok(Json(result))
}

fn map_org_billing_error(error: OrgBillingError) -> ApiFailure {
    let message = error.to_string();
    let (status, code) = match error {
        OrgBillingError::UnsupportedProvider(_) => {
            (StatusCode::BAD_REQUEST, "unsupported_provider")
        }
        OrgBillingError::InvalidKey => (StatusCode::BAD_REQUEST, "invalid_key"),
        OrgBillingError::InvalidInput(_)
        | OrgBillingError::InvalidBaseUrl(_)
        | OrgBillingError::InvalidWindow(_) => (StatusCode::BAD_REQUEST, "invalid_input"),
        OrgBillingError::NotConnected(_) => (StatusCode::NOT_FOUND, "not_connected"),
        OrgBillingError::ConnectionChanged => {
            (StatusCode::CONFLICT, "org_billing_connection_changed")
        }
        OrgBillingError::KeyBindingMismatch(_) => (StatusCode::CONFLICT, "key_binding_mismatch"),
        OrgBillingError::KeychainUnavailable => {
            (StatusCode::SERVICE_UNAVAILABLE, "keychain_unavailable")
        }
        OrgBillingError::KeychainBlocked => (StatusCode::CONFLICT, "keychain_blocked"),
        OrgBillingError::KeychainAccessDenied => (StatusCode::CONFLICT, "keychain_access_denied"),
        OrgBillingError::KeychainFailed => (StatusCode::INTERNAL_SERVER_ERROR, "keychain_failed"),
        OrgBillingError::Store(_) => (StatusCode::INTERNAL_SERVER_ERROR, "store_error"),
        // Never return HTTP 401/403 from reconcile: upstream provider auth failures must not
        // trigger Orbyn session sign-out in the web transport.
        OrgBillingError::ProviderAuth { status: 401, .. } => {
            (StatusCode::BAD_GATEWAY, "org_billing_auth_failed")
        }
        OrgBillingError::ProviderAuth { .. } => (StatusCode::BAD_GATEWAY, "org_billing_forbidden"),
        OrgBillingError::ProviderRateLimited { .. } => {
            (StatusCode::TOO_MANY_REQUESTS, "org_billing_rate_limited")
        }
        OrgBillingError::ProviderUpstream { .. } => {
            (StatusCode::BAD_GATEWAY, "org_billing_upstream_error")
        }
    };
    ApiFailure::new(status, code, &message)
}

async fn run_org_blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, OrgBillingError> + Send + 'static,
) -> ApiResult<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| {
            ApiFailure::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "keychain_failed",
                "Organization billing keychain task failed.",
            )
        })?
        .map_err(map_org_billing_error)
}

/// Lists optional organization billing connections (no secrets) and provider capability
/// declarations.
async fn org_billing_overview(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let overview = run_org_blocking(move || core.org_billing_overview()).await?;
    Ok(Json(overview))
}

/// Connects or updates an optional organization billing admin API key for a supported provider.
async fn connect_org_billing(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    ApiJson(body): ApiJson<OrgBillingConnectRequest>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let connection = run_org_blocking(move || core.connect_org_billing(&provider, &body)).await?;
    Ok(Json(connection))
}

/// Disconnects an organization billing provider and removes its admin key from the OS keychain.
async fn disconnect_org_billing(
    State(state): State<AppState>,
    Path(provider): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let response = run_org_blocking(move || core.disconnect_org_billing(&provider)).await?;
    Ok(Json(response))
}

/// Fetches paginated organization billing statements and reconciles them against local measured
/// ledger rows for the UTC window `[since, until)`.
async fn reconcile_org_billing(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let settings = state.core.settings()?;
    let since = query.get("since").map(String::as_str);
    let until = query.get("until").map(String::as_str);
    let report = state
        .core
        .reconcile_org_billing(&settings, &provider, since, until)
        .await
        .map_err(map_org_billing_error)?;
    Ok(Json(report))
}
