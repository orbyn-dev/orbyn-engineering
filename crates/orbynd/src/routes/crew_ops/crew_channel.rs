//! Crew settings, per-project profile, SetupProber, thread channel routing, and delegated bot
//! summaries / SSE stream over HTTP (Crew Redesign Phase 2).
//!
//! Reads (`GET`, `Local`):
//! - `GET /api/crew/settings`
//! - `GET /api/crew/projects/{id}/profile`
//! - `GET /api/crew/threads/bots-summary`
//! - `GET /api/crew/threads/{id}/bots`
//! - `GET /api/crew/threads/{id}/bots/{bot_id}/messages`
//! - `GET /api/crew/threads/{id}/channel/stream`
//! - `GET /api/crew/threads/{id}/jobs/{job_id}/log`
//! - `GET /api/crew/threads/{id}/session`
//!
//! Writes (`PUT`/`POST`/`PATCH`/`DELETE`, `Person` + `local_only` + `STATE_CHANGING`):
//! - `PUT /api/crew/settings`
//! - `PUT /api/crew/projects/{id}/profile`
//! - `DELETE /api/crew/projects/{id}/profile`
//! - `POST /api/crew/projects/{id}/profile/probe`
//! - `POST /api/crew/threads/{id}/channel/post`
//! - `POST /api/crew/threads/{id}/bots/{bot_id}/messages`
//! - `PATCH /api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}`
//! - `DELETE /api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}`
//! - `POST /api/crew/threads/{id}/bots/{bot_id}/stop`
//! - `POST /api/crew/threads/{id}/goal`
//! - `POST /api/crew/threads/{id}/goal/start`
//! - `POST /api/crew/threads/{id}/session/deliverables`
//! - `POST /api/crew/threads/{id}/session/deliverables/remove`
//! - `POST /api/crew/threads/{id}/stop-all`
//! - `PUT /api/crew/threads/{id}/comms-mode`

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::IntoResponse;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, patch, post, put};
use futures_util::{Stream, stream};
use orbyn_contracts as wire;
use tokio::sync::broadcast::error::RecvError;

use crate::http::{ApiJson, ApiResult, AppState};

const KEEP_ALIVE: Duration = Duration::from_secs(15);

pub fn reads() -> Router<AppState> {
    Router::new()
        .route("/api/crew/settings", get(get_settings))
        .route("/api/crew/projects/{id}/profile", get(get_project_profile))
        .route(
            "/api/crew/threads/bots-summary",
            get(get_thread_bots_summary),
        )
        .route("/api/crew/threads/{id}/bots", get(get_thread_bots))
        .route(
            "/api/crew/threads/{id}/bots/{bot_id}/messages",
            get(get_thread_bot_messages),
        )
        .route(
            "/api/crew/threads/{id}/channel/stream",
            get(stream_thread_channel),
        )
        .route(
            "/api/crew/threads/{id}/jobs/{job_id}/log",
            get(get_thread_job_log),
        )
        .route("/api/crew/threads/{id}/session", get(get_thread_session))
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/settings", put(put_settings))
        .route(
            "/api/crew/projects/{id}/profile",
            put(put_project_profile).delete(delete_project_profile),
        )
        .route(
            "/api/crew/projects/{id}/profile/probe",
            post(probe_project_profile),
        )
        .route(
            "/api/crew/threads/{id}/channel/post",
            post(post_thread_channel),
        )
        .route(
            "/api/crew/threads/{id}/bots/{bot_id}/messages",
            post(post_thread_bot_message),
        )
        .route(
            "/api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}",
            patch(edit_thread_bot_message).delete(remove_thread_bot_message),
        )
        .route(
            "/api/crew/threads/{id}/bots/{bot_id}/stop",
            post(stop_thread_bot),
        )
        .route("/api/crew/threads/{id}/goal", post(control_goal))
        .route("/api/crew/threads/{id}/goal/start", post(start_goal))
        .route(
            "/api/crew/threads/{id}/session/deliverables",
            post(present_thread_deliverable),
        )
        .route(
            "/api/crew/threads/{id}/session/deliverables/remove",
            post(remove_thread_deliverable),
        )
        .route(
            "/api/crew/threads/{id}/stop-all",
            post(stop_all_thread_bots),
        )
        .route(
            "/api/crew/threads/{id}/comms-mode",
            put(put_thread_chief_comms_mode),
        )
}

async fn get_settings(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_global_settings()?))
}

async fn put_settings(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::CrewGlobalSettings>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_save_global_settings(&body)?))
}

async fn get_project_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_project_profile(&id).await?))
}

async fn put_project_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<wire::ProjectCrewProfile>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_save_project_profile(&id, body).await?))
}

async fn delete_project_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_reset_project_profile(&id).await?))
}

async fn probe_project_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_probe_project_profile(&id).await?))
}

const MAX_BOTS_SUMMARY_IDS: usize = 50;
const MAX_BOTS_SUMMARY_QUERY_BYTES: usize = 8192;

#[derive(serde::Deserialize)]
struct BotsSummaryQuery {
    ids: Option<String>,
}

#[derive(serde::Serialize)]
struct ThreadBotsSummaryResponse {
    threads: HashMap<String, wire::ThreadBotsResponse>,
}

async fn get_thread_bots_summary(
    State(state): State<AppState>,
    Query(query): Query<BotsSummaryQuery>,
) -> ApiResult<impl IntoResponse> {
    let raw = query.ids.as_deref().unwrap_or("");
    if raw.len() > MAX_BOTS_SUMMARY_QUERY_BYTES {
        return Err(orbyn_core::CoreError::Invalid("ids query is too large".into()).into());
    }
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for segment in raw.split(',') {
        let trimmed = segment.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed) {
            ids.push(trimmed.to_owned());
            if ids.len() > MAX_BOTS_SUMMARY_IDS {
                return Err(orbyn_core::CoreError::Invalid(format!(
                    "at most {MAX_BOTS_SUMMARY_IDS} thread ids are allowed"
                ))
                .into());
            }
        }
    }
    let core = state.core.clone();
    let threads = tokio::task::spawn_blocking(move || -> ApiResult<_> {
        let mut threads = HashMap::with_capacity(ids.len());
        for id in ids {
            match core.crew_thread_bots(&id) {
                Ok(snapshot) => {
                    threads.insert(id, snapshot);
                }
                Err(orbyn_core::CoreError::NotFound(_)) => {}
                Err(err) => return Err(err.into()),
            }
        }
        Ok(threads)
    })
    .await
    .map_err(|err| orbyn_core::CoreError::Internal(format!("bots summary failed: {err}")))??;
    Ok(Json(ThreadBotsSummaryResponse { threads }))
}

async fn get_thread_bots(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_thread_bots(&id)?))
}

async fn get_thread_bot_messages(
    State(state): State<AppState>,
    Path((id, bot_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_direct_bot_messages(&id, &bot_id)?))
}

async fn get_thread_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_thread_session(&id).await?))
}

/// A bounded poll of a recorded background job's log. A missing, negative, non-numeric or
/// overflowing `cursor` is a first poll, never an error: the read returns the tail window and
/// says whether earlier bytes were skipped.
async fn get_thread_job_log(
    State(state): State<AppState>,
    Path((id, job_id)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let cursor = query.get("cursor").and_then(|raw| raw.parse::<u64>().ok());
    Ok(Json(state.core.crew_thread_job_log(&id, &job_id, cursor)?))
}

async fn post_thread_bot_message(
    State(state): State<AppState>,
    Path((id, bot_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<wire::DirectBotMessageRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_send_direct_bot_message(&id, &bot_id, &body)
            .await?,
    ))
}

async fn edit_thread_bot_message(
    State(state): State<AppState>,
    Path((id, bot_id, message_id)): Path<(String, String, String)>,
    ApiJson(body): ApiJson<wire::DirectBotMessageEditRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_edit_direct_bot_message(
        &id,
        &bot_id,
        &message_id,
        &body,
    )?))
}

async fn remove_thread_bot_message(
    State(state): State<AppState>,
    Path((id, bot_id, message_id)): Path<(String, String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_remove_direct_bot_message(
        &id,
        &bot_id,
        &message_id,
    )?))
}

async fn present_thread_deliverable(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<wire::PresentDeliverableRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_present_deliverable(&id, &body)?))
}

async fn remove_thread_deliverable(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<wire::RemoveDeliverableRequest>,
) -> ApiResult<impl IntoResponse> {
    state.core.crew_remove_deliverable(&id, &body)?;
    Ok(Json(()))
}

async fn post_thread_channel(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<wire::ThreadPostRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_post_thread_channel(&id, &body).await?))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GoalStart {
    prompt: String,
    expected_goal_id: Option<String>,
}

async fn start_goal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<GoalStart>,
) -> ApiResult<impl IntoResponse> {
    state.core.validate_crew_goal_start(&id, &body.prompt)?;
    state
        .core
        .check_turn(&id, &wire::ModelSelection::default())
        .await?;
    // A normal user message, automation or imported transcript cannot authorize a goal.
    let goal = state.core.prepare_crew_goal(&id, &body.prompt).await?;
    let run = state.core.runs.admit_crew_goal(
        &id,
        &body.prompt,
        &goal,
        body.expected_goal_id.as_deref(),
    )?;
    Ok((axum::http::StatusCode::ACCEPTED, Json(run)))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GoalControl {
    goal_id: String,
    action: String,
}

async fn control_goal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<GoalControl>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_control_goal(&id, &body.goal_id, &body.action)
            .await?,
    ))
}

async fn stop_thread_bot(
    State(state): State<AppState>,
    Path((id, bot_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_stop_thread_bot(&id, &bot_id)?))
}

async fn stop_all_thread_bots(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_stop_all_thread_bots(&id)?))
}

async fn put_thread_chief_comms_mode(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<wire::SetThreadChiefCommsMode>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.set_thread_chief_comms_mode(&id, body.mode)?,
    ))
}

async fn stream_thread_channel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    // Subscribe BEFORE reading the initial snapshot to eliminate the subscribe/snapshot race.
    let rx = state.core.crew_subscribe_thread_channel_for(&id)?;
    let initial_event = state.core.crew_thread_channel_snapshot(&id)?;
    let initial_frame = Event::default()
        .event("snapshot")
        .json_data(&initial_event)
        .ok()
        .map(Ok);

    let core = state.core.clone();
    let thread_id = id;
    let live = stream::unfold(
        (rx, core, thread_id),
        |(mut rx, core, thread_id)| async move {
            loop {
                match rx.recv().await {
                    Ok(event) if event.thread_id == thread_id => {
                        if let Ok(frame) = Event::default().event("update").json_data(&event) {
                            return Some((Ok(frame), (rx, core, thread_id)));
                        }
                    }
                    Ok(_) => continue,
                    Err(RecvError::Lagged(_)) => {
                        if let Ok(snapshot) = core.crew_thread_channel_snapshot(&thread_id)
                            && let Ok(frame) =
                                Event::default().event("snapshot").json_data(&snapshot)
                        {
                            return Some((Ok(frame), (rx, core, thread_id)));
                        }
                    }
                    Err(RecvError::Closed) => return None,
                }
            }
        },
    );

    let combined = futures_util::StreamExt::chain(stream::iter(initial_frame), live);
    Ok(Sse::new(combined).keep_alive(KeepAlive::new().interval(KEEP_ALIVE)))
}
