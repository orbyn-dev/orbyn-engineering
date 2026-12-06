//! The reviewer backtest over HTTP (Preview, slice 4n PR 3): the estimate, the start input and the report read, the start
//! and the stop are a person's. Transport only: `orbyn_core::crew::backtest` owns every rule.
//!
//! Both routers are merged by [`super::crew::routes`]: the reads under the Preview gate, the writes under the gate and
//! `local_only`, so a remote viewer reads and is refused the start and the stop. The writes are in
//! `orbyn_core::crew::changes::STATE_CHANGING`, so Autopilot refuses an agent's request to them by path. No route starts a run
//! by itself and nothing schedules one. No live engine is connected: a start is refused until one is.
//!
//! The estimate takes the lanes as ordered `lane`, `engine` and `model` triples (`lane=correctness&engine=a&model=m`, repeated).
//! Every lane in an estimate is a review lane. The start input (`start-view`) takes the project only and reads back the lanes
//! and per-engine budgets of the project's most recent run: nothing is defaulted, so a project that never ran one gets none.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts as wire;
use orbyn_core::CoreError;

use crate::http::{ApiJson, ApiResult, AppState, QueryMap};

type Pairs =
    Result<axum::extract::Query<Vec<(String, String)>>, axum::extract::rejection::QueryRejection>;

pub fn reads() -> Router<AppState> {
    Router::new()
        .route("/api/crew/backtest/estimate", get(estimate))
        .route("/api/crew/backtest/settings", get(settings))
        .route("/api/crew/backtest/start-view", get(start_view))
        .route("/api/crew/backtest/{id}/report", get(report))
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/backtest/settings", post(save_settings))
        .route("/api/crew/backtest/start", post(start))
        .route("/api/crew/backtest/{id}/stop", post(stop))
}

/// How many replays a backtest of these lanes would make. Reads only; the counts are information and never change the
/// router's choice.
async fn estimate(State(state): State<AppState>, pairs: Pairs) -> ApiResult<impl IntoResponse> {
    // The flag comes before the query is read, so with it off every request is the absent route.
    state.core.crew_preview_state()?;
    let pairs = pairs
        .map(|axum::extract::Query(pairs)| pairs)
        .map_err(|_| CoreError::Invalid("the query is not valid".into()))?;
    let (project, lanes, history_days) = read_query(&pairs)?;
    Ok(Json(state.core.crew_backtest_estimate_for_days(
        &project,
        &lanes,
        history_days,
    )?))
}

struct PendingLane {
    lane: String,
    engine: Option<String>,
    model: Option<String>,
    kind: Option<wire::BacktestLaneKind>,
}

/// The lanes of the query in order: each `lane` opens one, and `engine`, `model`, and optional `kind` after it
/// (once each) fill it. Omitted `kind` defaults to `review`.
fn read_query(
    pairs: &[(String, String)],
) -> Result<(String, Vec<wire::BacktestLaneInput>, Option<u32>), CoreError> {
    let mut project = None;
    let mut history_days = None;
    let mut open: Vec<PendingLane> = Vec::new();
    for (name, value) in pairs {
        match name.as_str() {
            "project" if project.is_none() => project = Some(value.clone()),
            "project" => return Err(CoreError::Invalid("give project once".into())),
            "history_days" if history_days.is_none() => {
                let parsed = value.parse::<u32>().map_err(|_| {
                    CoreError::Invalid("history_days must be a whole number from 1 to 365".into())
                })?;
                history_days = Some(parsed);
            }
            "history_days" => return Err(CoreError::Invalid("give history_days once".into())),
            "lane" => open.push(PendingLane {
                lane: value.clone(),
                engine: None,
                model: None,
                kind: None,
            }),
            "engine" | "model" => {
                let Some(last) = open.last_mut() else {
                    return Err(CoreError::Invalid(format!("give a lane before its {name}")));
                };
                let slot = if name == "engine" {
                    &mut last.engine
                } else {
                    &mut last.model
                };
                if slot.replace(value.clone()).is_some() {
                    return Err(CoreError::Invalid(format!("give {name} once for a lane")));
                }
            }
            "kind" => {
                let Some(last) = open.last_mut() else {
                    return Err(CoreError::Invalid("give a lane before its kind".into()));
                };
                let kind = match value.as_str() {
                    "review" => wire::BacktestLaneKind::Review,
                    "check" => wire::BacktestLaneKind::Check,
                    _ => return Err(CoreError::Invalid("a lane kind is review or check".into())),
                };
                if last.kind.replace(kind).is_some() {
                    return Err(CoreError::Invalid("give kind once for a lane".into()));
                }
            }
            other => {
                return Err(CoreError::Invalid(format!(
                    "{other} is not a backtest estimate field"
                )));
            }
        }
    }
    let lanes = open
        .into_iter()
        .map(|pending| {
            Ok(wire::BacktestLaneInput {
                lane: pending.lane,
                engine: pending
                    .engine
                    .ok_or_else(|| CoreError::Invalid("every lane has an engine".into()))?,
                model: pending
                    .model
                    .ok_or_else(|| CoreError::Invalid("every lane has a model".into()))?,
                kind: pending.kind.unwrap_or(wire::BacktestLaneKind::Review),
            })
        })
        .collect::<Result<Vec<_>, CoreError>>()?;
    let project = project.ok_or_else(|| CoreError::Invalid("project is required".into()))?;
    Ok((project, lanes, history_days))
}

/// Reads the project's saved opt-in reviewer backtest settings from `project_preferences`.
async fn settings(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    let project = query
        .0
        .get("project")
        .cloned()
        .ok_or_else(|| CoreError::Invalid("project is required".into()))?;
    Ok(Json(state.core.crew_backtest_settings(&project)?))
}

/// Saves a project's opt-in reviewer backtest settings (`project_preferences`), audited as `crew.backtest.settings`.
async fn save_settings(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::UpdateBacktestSettingsBody>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_backtest_save_settings(&body)?))
}

/// The input a start request needs, read back from the project's most recent run: its lanes (with the kind each was
/// started as) and its per-engine token budgets. Reads only, and nothing is defaulted: a project that never ran a
/// backtest gets no lane and no budget, and a budget the run did not record reads unset.
async fn start_view(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    let project = query
        .0
        .get("project")
        .cloned()
        .ok_or_else(|| CoreError::Invalid("project is required".into()))?;
    Ok(Json(state.core.crew_backtest_start_view(&project)?))
}

/// A run and each lane's score, or "Not measured" where the escape log cannot say. Reads only.
async fn report(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_backtest_report(&id)?))
}

/// A person starts a backtest with a token budget for each engine. One at a time; refused while another runs.
async fn start(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::BacktestStartInput>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_backtest_start(&body).await?))
}

/// A person asks a running backtest to stop before its next replay.
async fn stop(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_backtest_stop(&id)?))
}
