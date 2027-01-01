//! The Planner read does not share service or remote-session authorization.
use crate::http::{ApiFailure, ApiResult, AppState};
use axum::{
    Json, Router,
    extract::{ConnectInfo, Query, Request, State},
    http::{Method, StatusCode, header},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::json;
use std::net::SocketAddr;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub const PROGRESS: &str = "/api/connected/planner/progress";

pub fn routes() -> Router<AppState> {
    Router::new().route(
        "/api/connected/planner",
        get(state).post(issue).delete(revoke),
    )
}

pub fn progress_route(state: AppState) -> Router<AppState> {
    Router::new()
        .route(PROGRESS, get(progress))
        .route_layer(from_fn_with_state(state, require_planner))
}

async fn require_planner(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> ApiResult<Response> {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>();
    let mut headers = request.headers().get_all(header::AUTHORIZATION).iter();
    let bearer = headers
        .next()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if request.method() != Method::GET
        || request.uri().path() != PROGRESS
        || !peer.is_some_and(|p| p.0.ip().is_loopback())
        || headers.next().is_some()
        || !bearer.is_some_and(|token| state.core.planner_matches(token))
    {
        return Err(ApiFailure::unauthorized());
    }
    Ok(next.run(request).await)
}

async fn state(State(state): State<AppState>) -> impl IntoResponse {
    let created_at = state.core.planner_created_at();
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"connected":created_at.is_some(),"created_at":created_at})),
    )
}

async fn issue(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let token = state.core.issue_planner()?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"token":token})),
    ))
}

async fn revoke(State(state): State<AppState>) -> ApiResult<StatusCode> {
    state.core.revoke_planner()?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Filter {
    since: Option<String>,
}

async fn progress(
    State(state): State<AppState>,
    query: Result<Query<Filter>, axum::extract::rejection::QueryRejection>,
) -> ApiResult<impl IntoResponse> {
    let Query(filter) = query
        .map_err(|_| ApiFailure::new(StatusCode::BAD_REQUEST, "invalid_input", "Invalid query."))?;
    let since = filter
        .since
        .map(|text| OffsetDateTime::parse(&text, &Rfc3339))
        .transpose()
        .map_err(|_| {
            ApiFailure::new(
                StatusCode::BAD_REQUEST,
                "invalid_since",
                "Expected an RFC 3339 timestamp.",
            )
        })?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(state.core.planner_progress(since)?),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::fixture::{Server, TempDir, default_access};
    use orbyn_core::{Core, CoreConfig};
    use std::sync::Arc;

    #[tokio::test]
    async fn planner_trusts_only_the_socket_peer() {
        for (ip, status) in [("192.0.2.1:1234", 401), ("[::1]:1234", 200)] {
            let folder = TempDir::new("planner-peer");
            let mut config = CoreConfig::new(folder.path().to_owned(), "http://127.0.0.1:1".into());
            config.engines.lookup_latest = false;
            let core = Arc::new(Core::open(config).unwrap());
            let token = core.issue_planner().unwrap();
            let state = AppState::new(core, Arc::new(default_access()), true, None);
            let app = crate::routes::router(state).layer(axum::Extension(ConnectInfo(
                ip.parse::<SocketAddr>().unwrap(),
            )));
            let server = Server::start(app, folder);
            let response = reqwest::Client::new()
                .get(format!("http://127.0.0.1:{}{PROGRESS}", server.port()))
                .header("x-forwarded-for", "127.0.0.1")
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), status);
        }
    }
}
