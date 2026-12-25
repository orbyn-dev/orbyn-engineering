//! Pull request routes: a project's forge read and written through its own CLI.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{MatchedPath, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use orbyn_contracts::{
    AddPullComment, AskAboutStop, BranchAction, BulkClosePulls, CheckoutPull,
    DismissLinkSuggestion, EditPullComment, GeneratePullGuide, MergePull, PullAction, PullCheckLog,
    PullDetailsRequest, ReactPullComment, RerunPullCheck, ResolvePullThread, SetFilesViewed,
    SetPullPeople, SetPullWorkItem, SetRepositoryForge, StackAction, SubmitReview, UpdatePull,
    WorkOnPull,
};
use orbyn_core::CoreError;
use orbyn_core::source_control::forge::PullFilter;

use crate::http::{ApiJson, ApiResult, AppState, LOCAL_USER};
use axum::Router;
use axum::routing::{get, patch, post};
use orbyn_contracts::{LinkPull, ReviewStepWatch, StartStepWatch};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/threads/{id}/pulls", get(linked_pulls).post(link_pull))
        .route("/api/threads/{id}/pulls/refresh", post(refresh_pulls))
        .route(
            "/api/threads/{id}/pulls/{number}",
            get(pull_detail).delete(unlink_pull),
        )
        .route("/api/threads/{id}/pulls/{number}/review", post(review_pull))
        .route("/api/threads/{id}/pulls/{number}/merge", post(merge_pull))
        .route("/api/forges", get(forges))
        .route(
            "/api/projects/{id}/forge-access",
            get(forge_access).put(set_repository_forge),
        )
        .route("/api/pulls", get(all))
        .route("/api/pulls/details", post(details))
        .route("/api/projects/{id}/branches/detail", get(branch_detail))
        .route("/api/projects/{id}/branches/action", post(branch_action))
        .route("/api/projects/{id}/pulls/close", post(close_many))
        .route("/api/threads/{id}/watches", get(watches))
        .route("/api/threads/{id}/step-watches", get(step_watches))
        .route("/api/projects/{id}/step-watches", get(project_step_watches))
        .route("/api/step-watches/needs-you", get(step_needs_you))
        .route(
            "/api/threads/{id}/pulls/{number}/step-watch",
            post(start_step_watch).delete(stop_step_watch),
        )
        .route(
            "/api/threads/{id}/pulls/{number}/step-watch/review",
            post(review_step_watch),
        )
        .route("/api/watches/check", post(check_watches))
        .route(
            "/api/threads/{id}/pulls/{number}/watch",
            post(watch).delete(unwatch),
        )
        .route("/api/threads/{id}/link-suggestions", get(link_suggestions))
        .route(
            "/api/threads/{id}/link-suggestions/dismiss",
            post(dismiss_link_suggestion),
        )
        .merge(repo_scoped_routes())
}

/// The pull request routes of one project that name a repository of it with `?repo_id=`: absent is the project's own
/// repository, so a single-repository project and every older link are unchanged. A pull request number belongs to
/// one repository, so the reads and writes of the pull request and the commits it shows all take the same scope.
fn repo_scoped_routes() -> Router<AppState> {
    Router::new()
        .route("/api/projects/{id}/pulls", get(list))
        .route(
            "/api/projects/{id}/workflows/{run}/approve",
            post(approve_workflow),
        )
        .route(
            "/api/projects/{id}/pulls/reviewers",
            get(reviewer_candidates),
        )
        .route("/api/projects/{id}/pulls/labels", get(label_candidates))
        .route(
            "/api/projects/{id}/pulls/{number}",
            get(detail).patch(update),
        )
        .route("/api/projects/{id}/pulls/{number}/checks", get(checks))
        .route(
            "/api/projects/{id}/pulls/{number}/checks/log",
            get(check_log),
        )
        .route(
            "/api/projects/{id}/pulls/{number}/checks/rerun",
            post(rerun_check),
        )
        .route(
            "/api/projects/{id}/pulls/{number}/comments",
            get(conversation).post(comment),
        )
        .route(
            "/api/projects/{id}/pulls/{number}/comments/{comment}",
            patch(edit_comment),
        )
        .route(
            "/api/projects/{id}/pulls/{number}/comments/{comment}/react",
            post(react),
        )
        .route(
            "/api/projects/{id}/pulls/{number}/threads/{thread}/resolve",
            post(resolve_thread),
        )
        .route("/api/projects/{id}/pulls/{number}/timeline", get(timeline))
        .route(
            "/api/projects/{id}/pulls/{number}/work-items",
            get(work_items).post(set_work_item),
        )
        .route("/api/projects/{id}/pulls/{number}/files", get(files))
        .route(
            "/api/projects/{id}/pulls/{number}/breakdown",
            get(breakdown),
        )
        .route(
            "/api/projects/{id}/pulls/{number}/linked-threads",
            get(linked_threads),
        )
        .route(
            "/api/projects/{id}/pulls/{number}/revisions",
            get(revisions),
        )
        .route(
            "/api/projects/{id}/commits/{sha}/files",
            get(revision_files),
        )
        .route("/api/projects/{id}/pulls/{number}/viewed", post(set_viewed))
        .route("/api/projects/{id}/pulls/{number}/review", post(review))
        .route(
            "/api/projects/{id}/pulls/{number}/reviewers",
            post(set_reviewers),
        )
        .route("/api/projects/{id}/pulls/{number}/labels", post(set_labels))
        .route("/api/projects/{id}/pulls/{number}/merge", post(merge))
        .route("/api/projects/{id}/pulls/{number}/action", post(action))
        .route(
            "/api/projects/{id}/pulls/{number}/stack",
            get(stack).post(stack_action),
        )
        .route("/api/projects/{id}/pulls/{number}/checkout", post(checkout))
        .route("/api/projects/{id}/pulls/{number}/work", post(work_on))
        .route(
            "/api/projects/{id}/pulls/{number}/guide",
            get(guide).post(generate_guide),
        )
        .route(
            "/api/projects/{id}/pulls/{number}/guide/ask",
            post(ask_about_stop),
        )
        .route_layer(axum::middleware::from_fn(repo_scope))
}

/// Runs the rest of the call in the repository `?repo_id=` names, so the project's pull request reads resolve its
/// folder. An unreadable query is left to the handler's own extractors to refuse.
async fn repo_scope(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let repo_id = Query::<RepoQuery>::try_from_uri(request.uri())
        .ok()
        .and_then(|Query(query)| query.repo_id);
    orbyn_core::in_repo(repo_id, next.run(request)).await
}

/// `?refresh=1` or `?refresh=true` reads the forge now instead of answering from the
/// last known value.
fn refresh_of(query: &HashMap<String, String>) -> bool {
    matches!(query.get("refresh").map(String::as_str), Some("1" | "true"))
}

fn filter_of(query: HashMap<String, String>) -> PullFilter {
    let mut query = query;
    PullFilter {
        state: query.remove("state").unwrap_or_else(|| "open".to_owned()),
        search: query.remove("q").filter(|text| !text.is_empty()),
        author: query.remove("author").filter(|text| !text.is_empty()),
        label: query.remove("label").filter(|text| !text.is_empty()),
        head: None,
    }
}

pub async fn all(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let refresh = refresh_of(&query);
    Ok(Json(
        state.core.all_pulls(&filter_of(query), refresh).await?,
    ))
}

/// Details the base list leaves out, asked for after the list has been shown.
pub async fn details(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<PullDetailsRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.pull_details(&body).await?))
}

pub async fn list(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let refresh = refresh_of(&query);
    Ok(Json(
        state
            .core
            .project_pulls(&id, &filter_of(query), refresh)
            .await?,
    ))
}

/// One branch of a project's repository: whether its `origin` remote already holds it, and the
/// pull request that already comes from it or none. This is the read a pull request page makes
/// before a pull request exists (issue 506, frame `pr-detail-none`). A branch name holds `/`, so
/// it travels as the query `branch`, and `repo_id` names a repository of a multi-repository project.
#[derive(serde::Deserialize)]
struct BranchQuery {
    branch: String,
    #[serde(default)]
    repo_id: Option<String>,
}

async fn branch_detail(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<BranchQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .branch_detail(&id, query.repo_id.as_deref(), &query.branch)
            .await?,
    ))
}

/// Pushes a branch and opens a pull request from it with no thread involved (issue 2751, frame `pr-detail-none`).
async fn branch_action(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<BranchAction>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.branch_action(&id, &body, LOCAL_USER).await?,
    ))
}

pub async fn detail(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .project_pull(&id, number, refresh_of(&query))
            .await?,
    ))
}

pub async fn update(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<UpdatePull>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .update_pull(&id, number, &body, LOCAL_USER)
            .await?,
    ))
}

pub async fn checks(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .pull_checks_at(
                &id,
                number,
                refresh_of(&query),
                query.get("expected_head").map(String::as_str),
            )
            .await?,
    ))
}

#[derive(serde::Deserialize)]
pub struct CheckLogQuery {
    #[serde(default)]
    pub check: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    pub repo_id: Option<String>,
}

pub async fn check_log(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<CheckLogQuery>,
) -> ApiResult<impl IntoResponse> {
    let check = query
        .check
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| CoreError::Invalid("check name is required".into()))?;
    let log = state.core.pull_check_log(&id, number, check).await?;
    Ok(Json(PullCheckLog {
        check: check.to_owned(),
        log,
    }))
}

pub async fn approve_workflow(
    State(state): State<AppState>,
    Path((id, run)): Path<(String, u64)>,
) -> ApiResult<StatusCode> {
    state.core.approve_workflow(&id, run, LOCAL_USER).await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn rerun_check(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<RerunPullCheck>,
) -> ApiResult<StatusCode> {
    state
        .core
        .rerun_pull_checks(&id, number, &body.check, LOCAL_USER)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn conversation(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .pull_conversation(&id, number, refresh_of(&query))
            .await?,
    ))
}

pub async fn timeline(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .pull_timeline(&id, number, refresh_of(&query))
            .await?,
    ))
}

// repo_scope installs the selection, but leaves malformed queries for the handler to reject.
async fn work_items(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(_): Query<RepoQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.pull_work_items(&id, number).await?))
}

async fn set_work_item(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(_): Query<RepoQuery>,
    ApiJson(body): ApiJson<SetPullWorkItem>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .set_pull_work_item(&id, number, &body, LOCAL_USER)
            .await?,
    ))
}

pub async fn files(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .pull_files_at(
                &id,
                number,
                refresh_of(&query),
                query.get("expected_head").map(String::as_str),
            )
            .await?,
    ))
}

/// Counts by change kind over this pull request's changed files.
pub async fn breakdown(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .pull_change_breakdown(&id, number, refresh_of(&query))
            .await?,
    ))
}

/// The project's threads that linked this pull request.
pub async fn linked_threads(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.linked_threads(&id, number)?))
}

pub async fn revisions(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .pull_revisions(&id, number, refresh_of(&query))
            .await?,
    ))
}

pub async fn revision_files(
    State(state): State<AppState>,
    Path((id, sha)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.revision_files(&id, &sha).await?))
}

pub async fn set_viewed(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<SetFilesViewed>,
) -> ApiResult<StatusCode> {
    state
        .core
        .set_files_viewed_at(&id, number, &body, LOCAL_USER)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn comment(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<AddPullComment>,
) -> ApiResult<StatusCode> {
    state
        .core
        .comment_pull(&id, number, &body, LOCAL_USER)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn edit_comment(
    State(state): State<AppState>,
    Path((id, number, comment)): Path<(String, u64, String)>,
    ApiJson(body): ApiJson<EditPullComment>,
) -> ApiResult<StatusCode> {
    state
        .core
        .edit_pull_comment(&id, number, &comment, &body, LOCAL_USER)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn react(
    State(state): State<AppState>,
    Path((id, number, comment)): Path<(String, u64, String)>,
    ApiJson(body): ApiJson<ReactPullComment>,
) -> ApiResult<StatusCode> {
    state
        .core
        .react_pull_comment(&id, number, &comment, &body)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn resolve_thread(
    State(state): State<AppState>,
    Path((id, number, thread)): Path<(String, u64, String)>,
    ApiJson(body): ApiJson<ResolvePullThread>,
) -> ApiResult<StatusCode> {
    state
        .core
        .resolve_pull_thread(&id, number, &thread, body.resolved, LOCAL_USER)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn review(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<SubmitReview>,
) -> ApiResult<StatusCode> {
    state
        .core
        .submit_pull_review(&id, number, &body, LOCAL_USER)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn reviewer_candidates(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.pull_reviewers(&id, refresh_of(&query)).await?,
    ))
}

pub async fn label_candidates(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.pull_labels(&id, refresh_of(&query)).await?))
}

pub async fn set_reviewers(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<SetPullPeople>,
) -> ApiResult<StatusCode> {
    state
        .core
        .set_pull_reviewers(&id, number, &body, LOCAL_USER)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn set_labels(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<SetPullPeople>,
) -> ApiResult<StatusCode> {
    state
        .core
        .set_pull_labels(&id, number, &body, LOCAL_USER)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn merge(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<MergePull>,
) -> ApiResult<StatusCode> {
    state
        .core
        .merge_project_pull(&id, number, &body, LOCAL_USER)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn action(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<PullAction>,
) -> ApiResult<StatusCode> {
    state
        .core
        .pull_action(&id, number, &body.action, LOCAL_USER)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn close_many(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<BulkClosePulls>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .close_pulls(&id, &body.numbers, LOCAL_USER)
            .await?,
    ))
}

pub async fn stack(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .pull_stack(&id, number, refresh_of(&query))
            .await?,
    ))
}

pub async fn stack_action(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<StackAction>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .stack_action(&id, number, &body, LOCAL_USER)
            .await?,
    ))
}

pub async fn checkout(
    State(state): State<AppState>,
    matched: MatchedPath,
    Path((id, number)): Path<(String, u64)>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<CheckoutPull>,
) -> ApiResult<impl IntoResponse> {
    // `worktree: false` runs `git switch` in the project's own checkout, which moves it under the person (ruling F3, as
    // the branch routes), so it needs the person key, and it is refused before the fetch. `worktree: true` adds a worktree
    // and leaves that checkout alone, so it stays `Local`.
    if !body.worktree {
        state
            .access
            .person_check_field(&headers, "POST", matched.as_str(), "worktree")?;
    }
    Ok(Json(
        state
            .core
            .checkout_pull(&id, number, &body, LOCAL_USER)
            .await?,
    ))
}

pub async fn work_on(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<WorkOnPull>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(
            state
                .core
                .work_on_pull(&id, number, &body, LOCAL_USER)
                .await?,
        ),
    ))
}

pub async fn guide(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.pull_guide_state(&id, number)?))
}

/// Starts the thread that writes the guide; the guide arrives when its agent
/// calls the write tool.
pub async fn generate_guide(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<GeneratePullGuide>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(state.core.generate_pull_guide(&id, number, &body).await?),
    ))
}

/// A new thread about one guide stop; the stop comes back as its draft.
pub async fn ask_about_stop(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    ApiJson(body): ApiJson<AskAboutStop>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(state.core.ask_about_stop(&id, number, &body).await?),
    ))
}

/// The watches of one repository of the thread, the primary one when none is named.
pub async fn watches(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        orbyn_core::in_repo(query.repo_id, async { state.core.thread_watches(&id) }).await?,
    ))
}

pub async fn watch(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(
            orbyn_core::in_repo(query.repo_id, async { state.core.watch_pull(&id, number) })
                .await?,
        ),
    ))
}

pub async fn unwatch(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<StatusCode> {
    orbyn_core::in_repo(query.repo_id, async {
        state.core.unwatch_pull(&id, number)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// One pass of the watch now, rather than at the next two-minute tick.
pub async fn check_watches(State(state): State<AppState>) -> StatusCode {
    state.core.watch_pulls().await;
    StatusCode::NO_CONTENT
}

async fn link_suggestions(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.list_link_suggestions(&id)?))
}

async fn dismiss_link_suggestion(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DismissLinkSuggestion>,
) -> ApiResult<StatusCode> {
    state
        .core
        .dismiss_link_suggestion(&id, body.kind, &body.target_key)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn forges(
    State(state): State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> impl IntoResponse {
    let rescan = query.get("rescan").is_some_and(|value| value == "true");
    Json(state.core.forges(rescan).await)
}

async fn forge_access(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<impl IntoResponse> {
    let access = orbyn_core::in_repo(
        query.repo_id,
        state.core.source_control_repository_access(&id),
    )
    .await?;
    Ok(Json(access))
}

async fn set_repository_forge(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoQuery>,
    ApiJson(body): ApiJson<SetRepositoryForge>,
) -> ApiResult<impl IntoResponse> {
    let access = orbyn_core::in_repo(
        query.repo_id,
        state.core.set_repository_forge(&id, body, LOCAL_USER),
    )
    .await?;
    Ok(Json(access))
}

/// The repository named by `?repo_id=` (or `?repo=`); absent is the primary one.
#[derive(serde::Deserialize)]
pub(super) struct RepoQuery {
    #[serde(default, alias = "repo")]
    pub(super) repo_id: Option<String>,
}

async fn linked_pulls(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<impl IntoResponse> {
    state.core.thread(&id)?;
    let reply = orbyn_core::in_repo(query.repo_id, async {
        let repo = state.core.pull_repo(&id)?;
        state.core.linked_pulls(&id, &repo)
    })
    .await?;
    Ok(Json(reply))
}

async fn link_pull(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoQuery>,
    ApiJson(body): ApiJson<LinkPull>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(orbyn_core::in_repo(query.repo_id, state.core.link_pull(&id, body.number)).await?),
    ))
}

async fn unlink_pull(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<StatusCode> {
    orbyn_core::in_repo(query.repo_id, async { state.core.unlink_pull(&id, number) }).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn refresh_pulls(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        orbyn_core::in_repo(query.repo_id, state.core.refresh_pulls(&id)).await?,
    ))
}

async fn pull_detail(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        orbyn_core::in_repo(query.repo_id, state.core.pull_detail(&id, number)).await?,
    ))
}

async fn review_pull(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<RepoQuery>,
    ApiJson(body): ApiJson<SubmitReview>,
) -> ApiResult<StatusCode> {
    orbyn_core::in_repo(
        query.repo_id,
        state.core.review_pull(&id, number, &body, LOCAL_USER),
    )
    .await?;
    Ok(StatusCode::ACCEPTED)
}

async fn merge_pull(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u64)>,
    Query(query): Query<RepoQuery>,
    ApiJson(body): ApiJson<MergePull>,
) -> ApiResult<StatusCode> {
    orbyn_core::in_repo(
        query.repo_id,
        state.core.merge_pull(&id, number, &body, LOCAL_USER),
    )
    .await?;
    Ok(StatusCode::ACCEPTED)
}

async fn step_watches(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        orbyn_core::in_repo(query.repo_id, async { state.core.thread_step_watches(&id) }).await?,
    ))
}

async fn project_step_watches(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.project_step_watches(&id)?))
}

async fn step_needs_you(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.step_needs_you()?))
}

async fn start_step_watch(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u32)>,
    Query(query): Query<RepoQuery>,
    ApiJson(body): ApiJson<StartStepWatch>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(
            orbyn_core::in_repo(
                query.repo_id,
                state.core.start_step_watch(&id, number, body),
            )
            .await?,
        ),
    ))
}

async fn stop_step_watch(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u32)>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<StatusCode> {
    orbyn_core::in_repo(query.repo_id, async {
        state.core.stop_step_watch(&id, number)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn review_step_watch(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, u32)>,
    Query(query): Query<RepoQuery>,
    ApiJson(body): ApiJson<ReviewStepWatch>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        orbyn_core::in_repo(
            query.repo_id,
            state.core.review_step_watch(&id, number, body),
        )
        .await?,
    ))
}
