use axum::Json;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use orbyn_contracts as wire;
use orbyn_core::crew::Answering;
use orbyn_core::util::unix_now;

use crate::http::{ApiJson, ApiResult, AppState, QueryMap};

use super::{number, offset_minutes, page, required};

async fn run_blocking<T: Send + 'static>(
    f: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<Json<T>> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| orbyn_core::CoreError::Internal(format!("blocking task failed: {e}")))?
        .map(Json)
}

pub(in crate::routes::crew) async fn preview(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_preview_state()?))
}

pub(in crate::routes::crew) async fn modes(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_modes()?))
}

pub(in crate::routes::crew) async fn set_mode(
    State(state): State<AppState>,
    ApiJson(change): ApiJson<wire::AutopilotModeChange>,
) -> ApiResult<impl IntoResponse> {
    state.core.autopilot_set_mode(&change)?;
    Ok(Json(state.core.autopilot_modes()?))
}

/// Applies an execution profile to a crew (docs/execution-profiles-and-library.md): `Person`, a copy, never a link.
pub(in crate::routes::crew) async fn apply_profile(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<orbyn_contracts::ApplyCrewProfile>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.apply_profile_to_crew(&body).await?))
}

pub(in crate::routes::crew) async fn confirm(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    state.core.autopilot_confirm()?;
    Ok(Json(state.core.autopilot_modes()?))
}

pub(in crate::routes::crew) async fn guards(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_guards()?))
}

/// Revert rates; `project` limits them to one repository's merges.
pub(in crate::routes::crew) async fn trust(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    let project = query.0.get("project").cloned();
    run_blocking(move || Ok(state.core.autopilot_trust(unix_now(), project.as_deref())?)).await
}

/// One repository's dashboard figures over a window: `project`, `days` (30, 60 or 90, 60 by default) and the person's
/// `utc_offset_minutes`, which the weekly bars count their local Mondays from. Read-only.
pub(in crate::routes::crew) async fn dashboard(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    let (project, days, offset) = (
        required(&query, "project")?.to_owned(),
        number(&query, "days")?,
        offset_minutes(&query)?,
    );
    run_blocking(move || {
        Ok(state
            .core
            .crew_dashboard(&project, days, offset, unix_now())?)
    })
    .await
}

/// Every repository's merges in a window, one row each: the count the dashboard's project menu draws beside a name
/// without one request per repository. `days` is the dashboard's own (30, 60 or 90, 60 by default), and there is no
/// UTC offset because no week is counted here. Read-only.
pub(in crate::routes::crew) async fn dashboard_projects(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    let days = number(&query, "days")?;
    run_blocking(move || Ok(state.core.crew_dashboard_projects(days, unix_now())?)).await
}

/// The areas of a project under the circuit breaker (shadow): `project`, `limit`, `offset`. Read-only.
pub(in crate::routes::crew) async fn areas(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    let (project, p) = (required(&query, "project")?.to_owned(), page(&query)?);
    run_blocking(move || Ok(state.core.autopilot_areas(&project, p, unix_now())?)).await
}

/// The trail of one area: `project` and `area` (in the query, as it contains `/`). Read-only.
pub(in crate::routes::crew) async fn area_history(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_area_history(
        &required(&query, "project")?,
        &required(&query, "area")?,
    )?))
}

/// The breaker's constants, proposed.
pub(in crate::routes::crew) async fn thresholds(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_thresholds()?))
}

pub(in crate::routes::crew) async fn risk(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_risk(&task_id)?))
}

pub(in crate::routes::crew) async fn review_queue(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    let p = page(&query)?;
    run_blocking(move || Ok(state.core.autopilot_review_queue(unix_now(), p)?)).await
}

pub(in crate::routes::crew) async fn revert_check(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_revert_check(&task_id).await?))
}

async fn answer(
    state: AppState,
    task_id: String,
    body: wire::AutopilotAnswerBody,
    answering: Answering,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .autopilot_answer(&task_id, &body, answering, unix_now())
            .await?,
    ))
}

/// A person's answer for a forge merge that needs one: `{ "action": "reject" | "retry", "seen_revision": n }`.
pub(in crate::routes::crew) async fn forge_resolve(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    ApiJson(body): ApiJson<wire::CrewForgeResolve>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_forge_resolve(&task_id, &body).await?))
}

pub(in crate::routes::crew) async fn looks_good(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    ApiJson(body): ApiJson<wire::AutopilotAnswerBody>,
) -> ApiResult<impl IntoResponse> {
    answer(state, task_id, body, Answering::LooksGood).await
}

pub(in crate::routes::crew) async fn comment(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    ApiJson(body): ApiJson<wire::AutopilotAnswerBody>,
) -> ApiResult<impl IntoResponse> {
    answer(state, task_id, body, Answering::Comment).await
}

/// The brief a comment would create, read only. Class Local: it grants and changes nothing.
pub(in crate::routes::crew) async fn comment_preview(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    ApiJson(body): ApiJson<wire::AutopilotCommentPreviewBody>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_comment_preview(&task_id, &body)?))
}

pub(in crate::routes::crew) async fn revert(
    State(state): State<AppState>,
    Path(task_id): Path<String>,
    ApiJson(body): ApiJson<wire::AutopilotAnswerBody>,
) -> ApiResult<impl IntoResponse> {
    answer(state, task_id, body, Answering::Revert).await
}

pub(in crate::routes::crew) async fn merge_queue(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_merge_queue(page(&query)?).await?))
}

pub(in crate::routes::crew) async fn watch(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_watch(page(&query)?)?))
}

pub(in crate::routes::crew) async fn digest(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .autopilot_digest(unix_now(), number(&query, "hours")?)?,
    ))
}

/// A window asks for today's digest notification: given once per local day, after the stored send time, when there is
/// something to say.
pub(in crate::routes::crew) async fn digest_claim(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_digest_claim()?))
}

pub(in crate::routes::crew) async fn digest_schedule(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_digest_schedule()?))
}

pub(in crate::routes::crew) async fn set_digest_schedule(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::AutopilotDigestScheduleInput>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_set_digest_schedule(&body)?))
}
