//! The Code workspace is addressed by project, optional repository and checkout.
//! No route here takes a conversation id or starts a thread.
use axum::extract::{Path, Query, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use orbyn_contracts::{
    OpenCheckoutFileOutside, OpenTerminal, RenameTerminal, SetCheckoutStage, TerminalScrollback,
    WriteFile,
};
use orbyn_core::CoreError;
use orbyn_core::project::explorer::CodeCheckout;
use serde::Deserialize;

use crate::http::access::SOCKET_PROTOCOL;
use crate::http::{ApiJson, ApiResult, AppState, LOCAL_USER};
use crate::routes::terminal;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/projects/{id}/worktrees/{worktree}/files/content",
            get(read)
                .put(save)
                .layer(axum::extract::DefaultBodyLimit::max(40 * 1024 * 1024)),
        )
        .route(
            "/api/projects/{id}/worktrees/{worktree}/files/open-outside",
            post(open_outside),
        )
        .route(
            "/api/projects/{id}/worktrees/{worktree}/files/search",
            get(search),
        )
        .route("/api/projects/{id}/worktrees/{worktree}/diff", get(diff))
        .route("/api/projects/{id}/worktrees/{worktree}/stage", post(stage))
        .route(
            "/api/projects/{id}/worktrees/{worktree}/terminals",
            get(list).post(open),
        )
        .route(
            "/api/projects/{id}/worktrees/{worktree}/terminals/{terminal}",
            patch(rename).delete(close),
        )
        .route(
            "/api/projects/{id}/worktrees/{worktree}/terminals/{terminal}/scrollback",
            get(scrollback),
        )
        .route(
            "/ws/projects/{id}/worktrees/{worktree}/terminals/{terminal}",
            get(attach),
        )
}

#[derive(Deserialize)]
struct Params {
    checkout_revision: String,
    repo_id: Option<String>,
    path: Option<String>,
    full: Option<bool>,
    q: Option<String>,
    content: Option<bool>,
    scope: Option<String>,
    observe: Option<bool>,
}

type Root = Path<(String, String)>;
type Shell = Path<(String, String, String)>;

impl Params {
    async fn checkout(
        &self,
        state: &AppState,
        project: &str,
        worktree: &str,
    ) -> ApiResult<CodeCheckout> {
        Ok(state
            .core
            .code_checkout(
                project,
                worktree,
                self.repo_id.clone(),
                &self.checkout_revision,
            )
            .await?)
    }
}

async fn read(
    State(state): State<AppState>,
    Path((id, wt)): Root,
    Query(params): Query<Params>,
) -> ApiResult<impl IntoResponse> {
    let checkout = params.checkout(&state, &id, &wt).await?;
    Ok(Json(
        checkout
            .read(
                params.path.unwrap_or_default(),
                params.full.unwrap_or(false),
            )
            .await?,
    ))
}

async fn save(
    State(state): State<AppState>,
    Path((id, wt)): Root,
    Query(params): Query<Params>,
    ApiJson(request): ApiJson<WriteFile>,
) -> ApiResult<impl IntoResponse> {
    let checkout = params.checkout(&state, &id, &wt).await?;
    Ok(Json(checkout.save(request, LOCAL_USER).await?))
}

async fn open_outside(
    State(state): State<AppState>,
    Path((id, wt)): Root,
    Query(params): Query<Params>,
    ApiJson(request): ApiJson<OpenCheckoutFileOutside>,
) -> ApiResult<StatusCode> {
    params
        .checkout(&state, &id, &wt)
        .await?
        .open_outside(request, LOCAL_USER)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

async fn search(
    State(state): State<AppState>,
    Path((id, wt)): Root,
    Query(params): Query<Params>,
) -> ApiResult<impl IntoResponse> {
    let checkout = params.checkout(&state, &id, &wt).await?;
    Ok(Json(
        checkout
            .search(
                params.q.unwrap_or_default(),
                params.content.unwrap_or(false),
            )
            .await?,
    ))
}

async fn diff(
    State(state): State<AppState>,
    Path((id, wt)): Root,
    Query(params): Query<Params>,
) -> ApiResult<impl IntoResponse> {
    let checkout = params.checkout(&state, &id, &wt).await?;
    let staged = match params.scope.as_deref() {
        None | Some("worktree") => false,
        Some("staged") => true,
        _ => return Err(CoreError::Invalid("Unknown checkout diff scope.".into()).into()),
    };
    Ok(Json(checkout.diff(staged).await?))
}

async fn stage(
    State(state): State<AppState>,
    Path((id, wt)): Root,
    Query(params): Query<Params>,
    ApiJson(request): ApiJson<SetCheckoutStage>,
) -> ApiResult<StatusCode> {
    params
        .checkout(&state, &id, &wt)
        .await?
        .stage(request, LOCAL_USER)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list(
    State(state): State<AppState>,
    Path((id, wt)): Root,
    Query(params): Query<Params>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        params.checkout(&state, &id, &wt).await?.list_terminals(),
    ))
}

async fn open(
    State(state): State<AppState>,
    Path((id, wt)): Root,
    Query(params): Query<Params>,
    ApiJson(request): ApiJson<OpenTerminal>,
) -> ApiResult<impl IntoResponse> {
    let checkout = params.checkout(&state, &id, &wt).await?;
    Ok((
        StatusCode::CREATED,
        Json(checkout.open_terminal(request, LOCAL_USER).await?),
    ))
}

async fn rename(
    State(state): State<AppState>,
    Path((id, wt, shell)): Shell,
    Query(params): Query<Params>,
    ApiJson(request): ApiJson<RenameTerminal>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        params
            .checkout(&state, &id, &wt)
            .await?
            .rename_terminal(&shell, &request.title)?,
    ))
}

async fn close(
    State(state): State<AppState>,
    Path((id, wt, shell)): Shell,
    Query(params): Query<Params>,
) -> ApiResult<StatusCode> {
    params
        .checkout(&state, &id, &wt)
        .await?
        .close_terminal(&shell)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn scrollback(
    State(state): State<AppState>,
    Path((id, wt, shell)): Shell,
    Query(params): Query<Params>,
) -> ApiResult<impl IntoResponse> {
    let session = params.checkout(&state, &id, &wt).await?.terminal(&shell)?;
    Ok(Json(TerminalScrollback {
        text: String::from_utf8_lossy(&session.scrollback()).into_owned(),
    }))
}

async fn attach(
    State(state): State<AppState>,
    Path((id, wt, shell)): Shell,
    Query(params): Query<Params>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    let checkout = params.checkout(&state, &id, &wt).await?;
    let session = checkout.terminal(&shell)?;
    let observe = params.observe.unwrap_or(false);
    if !observe {
        checkout.allow_terminal_input()?;
    }
    let options = (observe, false);
    Ok(upgrade
        .protocols([SOCKET_PROTOCOL])
        .on_upgrade(move |socket| {
            terminal::serve(state, wt, shell, session, socket, options, Some(checkout))
        }))
}
