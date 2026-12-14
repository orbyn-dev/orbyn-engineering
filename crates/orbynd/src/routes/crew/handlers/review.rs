use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use orbyn_contracts as wire;
use orbyn_core::CoreError;

use crate::http::{ApiJson, ApiResult, AppState};

type ClassQuery =
    Result<axum::extract::Query<Vec<(String, String)>>, axum::extract::rejection::QueryRejection>;

/// The repository's data classes at the commit a task started in this thread would start from, or at the project's own checkout
/// with `project=`. One of the two, never both. Read-only.
pub(in crate::routes::crew) async fn classes(
    State(state): State<AppState>,
    pairs: ClassQuery,
) -> ApiResult<impl IntoResponse> {
    state.core.crew_preview_state()?;
    let pairs = class_pairs(pairs)?;
    let (thread, project) = class_ids(&pairs)?;
    Ok(Json(state.core.crew_classes_view(thread, project).await?))
}

/// Up to 10 paths against those rules. `path` may be repeated, and each value may hold several paths, one per line.
pub(in crate::routes::crew) async fn classes_test(
    State(state): State<AppState>,
    pairs: ClassQuery,
) -> ApiResult<impl IntoResponse> {
    // The flag comes before the query is read, so with it off every request is the absent route.
    state.core.crew_preview_state()?;
    let pairs = class_pairs(pairs)?;
    let (thread, project) = class_ids(&pairs)?;
    let paths: Vec<String> = pairs
        .iter()
        .filter(|(name, _)| name == "path")
        .flat_map(|(_, value)| value.lines())
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    Ok(Json(
        state.core.crew_class_test(thread, project, &paths).await?,
    ))
}

fn class_pairs(pairs: ClassQuery) -> Result<Vec<(String, String)>, CoreError> {
    pairs
        .map(|axum::extract::Query(pairs)| pairs)
        .map_err(|_| CoreError::Invalid("the query is not valid".into()))
}

/// The `thread` and `project` of a class query. Either key given twice is refused, so both routes read one id the same way.
fn class_ids(pairs: &[(String, String)]) -> Result<(Option<&str>, Option<&str>), CoreError> {
    let one = |key: &str| {
        let mut found = pairs.iter().filter(|(name, _)| name == key);
        let first = found.next().map(|(_, value)| value.as_str());
        match found.next() {
            Some(_) => Err(CoreError::Invalid(format!("give {key} once"))),
            None => Ok(first),
        }
    };
    Ok((one("thread")?, one("project")?))
}

/// How one task was routed: the decision or the refusal, and the ledger rows of the routing.
pub(in crate::routes::crew) async fn route_view(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_route_view(&task_id)?))
}

pub(in crate::routes::crew) async fn review_controls(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let mut view = state.core.crew_review_control_view(&task_id).await?;
    if state.remote {
        for lane in &mut view.lanes {
            lane.can_remove = false;
        }
    }
    Ok(Json(view))
}

pub(in crate::routes::crew) async fn engine_tiers(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    let mut view = state.core.crew_engine_tier_view().await?;
    view.writable = !state.remote;
    Ok(Json(view))
}

pub(in crate::routes::crew) async fn set_engine_tiers(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<serde_json::Value>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_set_engine_tiers(&body).await?))
}

pub(in crate::routes::crew) async fn add_review_lane(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<serde_json::Value>,
) -> ApiResult<impl IntoResponse> {
    let answer = state.core.crew_add_review_lane(&id, &body).await?;
    let status = if answer["started"] == true || answer["state"] == "queued" {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(answer)))
}

pub(in crate::routes::crew) async fn cancel_added_lane(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<serde_json::Value>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_cancel_added_lane(&id, &body).await?))
}

pub(in crate::routes::crew) async fn review_consent(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    ApiJson(body): ApiJson<serde_json::Value>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_review_consent(&task_id, &body).await?))
}

pub(in crate::routes::crew) async fn remove_review_lane(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    ApiJson(body): ApiJson<serde_json::Value>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.crew_remove_review_lane(&task_id, &body).await?,
    ))
}

pub(in crate::routes::crew) async fn dismiss_flow_finding(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    state.core.crew_preview_state()?;
    let body: serde_json::Value = if body.iter().all(u8::is_ascii_whitespace) {
        serde_json::json!({})
    } else {
        serde_json::from_slice(&body)
            .map_err(|_| CoreError::Invalid("the body is { \"reason\": text } or empty".into()))?
    };
    Ok(Json(state.core.crew_dismiss_finding(&id, &body).await?))
}

/// The default branch this project remembers, the one the checkout reads now, and whether a start would accept it. Read-only.
pub(in crate::routes::crew) async fn pinned_ref(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_pinned_ref_view(&project_id).await?))
}

/// A person accepts the default branch's new commit, naming the whole commit the view showed.
pub(in crate::routes::crew) async fn pinned_ref_confirm(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<wire::CrewPinnedRefConfirm>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_confirm_pinned_ref(&project_id, &body.commit)
            .await?,
    ))
}

/// A person forgets the remembered default branch; the next start reads the ref the checkout has then.
pub(in crate::routes::crew) async fn pinned_ref_reset(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_reset_pinned_ref(&project_id).await?))
}

/// The project's stored worker-provider choice; `same_as_lead` when none. Read-only.
pub(in crate::routes::crew) async fn worker_provider(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_worker_provider_view(&project_id)?))
}

/// A person chooses where this project's workers are routed when a brief names no engine.
pub(in crate::routes::crew) async fn worker_provider_set(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<wire::CrewWorkerProviderSet>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_set_worker_provider(&project_id, &body)
            .await?,
    ))
}
