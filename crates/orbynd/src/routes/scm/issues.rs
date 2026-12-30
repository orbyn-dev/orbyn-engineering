//! Issue trackers (docs/issues.md). Beta, behind `CoreConfig::issues`: with it off every route here answers 404.
//! Reads are `Local`; connecting, disconnecting, binding a project's tracker, creating, commenting, reacting, editing,
//! moving an issue's state, linking and starting a thread are `Person` routes (docs/issues.md).

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts::{
    CommentIssue, ConnectTracker, CreateIssue, DismissIssueMatch, IssueKey, IssueSetStateInput,
    IssueUpdateInput, ReactIssue, StartIssueThread, TrackerKind,
};
use orbyn_core::CoreError;
use orbyn_core::issues::IssueQuery;
use serde::Deserialize;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/issues/trackers", get(trackers))
        .route("/api/issues/trackers/{tracker}/scopes", get(scopes))
        .route("/api/issues/trackers/{tracker}/connect", post(connect))
        .route(
            "/api/issues/trackers/{tracker}/disconnect",
            post(disconnect),
        )
        .route("/api/issues", get(list))
        .route("/api/issues/item", get(item))
        .route("/api/issues/templates", get(templates))
        .route("/api/issues/links", get(links))
        .route("/api/issues/find", get(find))
        .route("/api/issues/matches", get(matches))
        .route("/api/issues/matches/dismiss", post(dismiss_match))
        .route("/api/issues/matches/undismiss", post(undismiss_match))
        .route("/api/issues/draft", get(draft))
        .route("/api/issues/item/create", post(create))
        .route("/api/issues/item/comment", post(comment))
        .route("/api/issues/item/react", post(react))
        .route("/api/issues/item/update", post(update))
        .route("/api/issues/item/state", post(set_state))
        .route("/api/issues/candidates", get(candidates))
        .route("/api/issues/start-thread", post(start_thread))
        .route("/api/threads/{id}/issue-links", post(link))
        .route("/api/threads/{id}/issue-links/remove", post(unlink))
        .route("/api/threads/{id}/issue-watches", get(watches).post(watch))
        .route("/api/threads/{id}/issue-watches/remove", post(unwatch))
        .route("/api/issue-watches/check", post(check_watches))
}

pub(crate) fn on(state: &AppState) -> Result<(), CoreError> {
    if state.core.config.issues {
        Ok(())
    } else {
        Err(CoreError::NotFound("issues".into()))
    }
}

pub(crate) fn matching_on(state: &AppState) -> Result<(), CoreError> {
    on(state)?;
    if state.core.config.issue_matching {
        Ok(())
    } else {
        Err(CoreError::NotFound("issue_matching".into()))
    }
}

async fn trackers(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.issue_trackers().await?))
}

#[derive(Deserialize)]
struct ScopesQuery {
    search: Option<String>,
}

/// The scopes a binding to this tracker may name (docs/issues.md, "Choosing a project's tracker and scope").
async fn scopes(
    State(state): State<AppState>,
    Path(tracker): Path<TrackerKind>,
    Query(q): Query<ScopesQuery>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(
        state
            .core
            .tracker_scopes(tracker, q.search.as_deref())
            .await?,
    ))
}

async fn connect(
    State(state): State<AppState>,
    Path(tracker): Path<TrackerKind>,
    ApiJson(body): ApiJson<ConnectTracker>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.connect_issue_tracker(tracker, body).await?))
}

async fn disconnect(
    State(state): State<AppState>,
    Path(tracker): Path<TrackerKind>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.disconnect_issue_tracker(tracker).await?))
}

type Pairs = Result<Query<Vec<(String, String)>>, axum::extract::rejection::QueryRejection>;

fn pairs(query: Pairs) -> Result<Vec<(String, String)>, CoreError> {
    query
        .map(|Query(p)| p)
        .map_err(|_| CoreError::Invalid("the query is not valid".into()))
}

async fn list(State(state): State<AppState>, query: Pairs) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    let query = IssueQuery::from_pairs(&pairs(query)?)?;
    Ok(Json(state.core.list_issues(&query).await?))
}

#[derive(Deserialize)]
struct KeyQuery {
    tracker: TrackerKind,
    scope: String,
    key: String,
}

impl From<KeyQuery> for IssueKey {
    fn from(q: KeyQuery) -> Self {
        Self {
            tracker: q.tracker,
            scope: q.scope,
            key: q.key,
        }
    }
}

async fn item(
    State(state): State<AppState>,
    Query(q): Query<KeyQuery>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.issue(&q.into()).await?))
}

#[derive(Deserialize)]
struct TemplatesQuery {
    tracker: TrackerKind,
    scope: String,
}

async fn templates(
    State(state): State<AppState>,
    Query(q): Query<TemplatesQuery>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.issue_templates(q.tracker, &q.scope).await?))
}

async fn links(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.issue_links()?))
}

#[derive(Deserialize)]
struct FindQuery {
    q: String,
    /// `1` or `true`: answer `IssueFind` (the issues and the trackers that did not answer) instead of the plain list.
    detail: Option<String>,
}

async fn find(
    State(state): State<AppState>,
    Query(q): Query<FindQuery>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    if matches!(q.detail.as_deref(), Some("1" | "true")) {
        return Ok(Json(state.core.find_issues_detailed(&q.q).await?).into_response());
    }
    Ok(Json(state.core.find_issues(&q.q).await?).into_response())
}

async fn draft(
    State(state): State<AppState>,
    Query(q): Query<KeyQuery>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.issue_draft(&q.into()).await?))
}

async fn start_thread(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<StartIssueThread>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.start_issue_thread(body).await?))
}

async fn create(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<CreateIssue>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.create_issue(body).await?))
}

async fn comment(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<CommentIssue>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.comment_issue(body).await?))
}

async fn react(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<ReactIssue>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.react_issue(body).await?))
}

async fn update(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<IssueUpdateInput>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.update_issue(body).await?))
}

async fn set_state(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<IssueSetStateInput>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.set_state_issue(body).await?))
}

/// What a picker may offer for one scope (docs/issues.md, "Issue writes and list controls"). Both names are
/// required: the client's not-offered probe sends neither, and `400 invalid_input` is a read that changes nothing.
#[derive(Deserialize)]
struct CandidatesQuery {
    tracker: Option<TrackerKind>,
    scope: Option<String>,
}

async fn candidates(
    State(state): State<AppState>,
    Query(q): Query<CandidatesQuery>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    let tracker = q
        .tracker
        .ok_or_else(|| CoreError::Invalid("candidates needs a tracker and a scope.".into()))?;
    let scope = q
        .scope
        .filter(|scope| !scope.trim().is_empty())
        .ok_or_else(|| CoreError::Invalid("candidates needs a tracker and a scope.".into()))?;
    Ok(Json(state.core.issue_candidates(tracker, &scope).await?))
}

async fn link(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<IssueKey>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    state.core.link_issue(&id, &body).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unlink(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<IssueKey>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    state.core.unlink_issue(&id, &body)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn watches(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok(Json(state.core.thread_issue_watches(&id)?))
}

async fn watch(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<IssueKey>,
) -> ApiResult<impl IntoResponse> {
    on(&state)?;
    Ok((
        StatusCode::CREATED,
        Json(state.core.watch_issue(&id, &body).await?),
    ))
}

async fn unwatch(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<IssueKey>,
) -> ApiResult<StatusCode> {
    on(&state)?;
    state.core.unwatch_issue(&id, &body)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn check_watches(State(state): State<AppState>) -> ApiResult<StatusCode> {
    on(&state)?;
    state.core.watch_issues().await;
    Ok(StatusCode::NO_CONTENT)
}

async fn matches(
    State(state): State<AppState>,
    Query(q): Query<KeyQuery>,
) -> ApiResult<impl IntoResponse> {
    matching_on(&state)?;
    Ok(Json(state.core.match_issues(&q.into()).await?))
}

async fn dismiss_match(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<DismissIssueMatch>,
) -> ApiResult<StatusCode> {
    matching_on(&state)?;
    state.core.dismiss_issue_match(&body)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn undismiss_match(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<DismissIssueMatch>,
) -> ApiResult<StatusCode> {
    matching_on(&state)?;
    state.core.undismiss_issue_match(&body)?;
    Ok(StatusCode::NO_CONTENT)
}
