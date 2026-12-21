use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use orbyn_contracts as wire;
use orbyn_core::CoreError;

use crate::http::{ApiJson, ApiResult, AppState};

pub(in crate::routes::crew) async fn merge_request(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<orbyn_core::crew::MergeRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_merge_request(&id, &body).await?))
}

/// Starts a Crew task from the person's brief. The body names the project, the goal, the brief and optionally the terminal block
/// the service reads as evidence; the answer is the task's id and its Taskboard card.
pub(in crate::routes::crew) async fn start_from_brief(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::CrewTaskFromBrief>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_start_from_brief(&body, "user").await?))
}

/// The person's stop button: cancels a task. The body may be empty, or `{ "reason": "..." }`.
pub(in crate::routes::crew) async fn cancel_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    // The flag first: with it off, a malformed body is still "no such route".
    state.core.crew_preview_state()?;
    let body: wire::CrewTaskCancel = if body.iter().all(u8::is_ascii_whitespace) {
        wire::CrewTaskCancel { reason: None }
    } else {
        serde_json::from_slice(&body)
            .map_err(|_| CoreError::Invalid("the body is { \"reason\": text } or empty".into()))?
    };
    Ok(Json(
        state
            .core
            .crew_cancel_task(&id, body.reason.as_deref(), "user")
            .await?,
    ))
}

/// The person's retry of a task that could not start: cancels it and asks its lead to start it again. No body.
pub(in crate::routes::crew) async fn retry_elsewhere(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    // The flag first: with it off nothing here exists.
    if !state.core.config.crew_preview {
        return Err(CoreError::NotFound("route".into()).into());
    }
    Ok(Json(state.core.crew_retry_elsewhere(&id, "user").await?))
}

/// Reassigns a task (either one that could not start, or an active non-final task) to the named engine: cancels it preserving history and asks its lead to start it again on that engine.
pub(in crate::routes::crew) async fn reassign(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<orbyn_contracts::CrewReassignBody>,
) -> ApiResult<impl IntoResponse> {
    if !state.core.config.crew_preview {
        return Err(CoreError::NotFound("route".into()).into());
    }
    Ok(Json(
        state.core.crew_reassign(&id, &body.engine, "user").await?,
    ))
}

/// Everything that waits for the person, across every crew. Read-only.
pub(in crate::routes::crew) async fn needs_you(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_needs_you()?))
}

/// A person answers an open `crew_ask` question directly from the Needs you inbox.
pub(in crate::routes::crew) async fn needs_you_answer(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::NeedsYouAnswerBody>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_answer_bus_question(&body.question_id, &body.answer, "user")
            .await?,
    ))
}

/// A person hides one dismissible inbox item on this device. Nothing behind the item changes.
pub(in crate::routes::crew) async fn needs_you_dismiss(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::NeedsYouDismissBody>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_needs_you_dismiss_versioned(
        body.kind,
        &body.id,
        body.expected_since.as_deref(),
        body.expected_version.as_deref(),
        "user",
    )?))
}

/// A window asks which items it may announce with a desktop notification; the ones it is given are marked announced.
pub(in crate::routes::crew) async fn needs_you_notify(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::NeedsYouNotifyBody>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_needs_you_notify(&body.items)?))
}

/// The live Crew tasks a lead thread leads: exactly what closing or archiving it would cancel. Read-only.
pub(in crate::routes::crew) async fn lead_live(
    State(state): State<AppState>,
    Path(thread_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_lead_live(&thread_id)?))
}

/// Closing a lead thread: cancel the live tasks it leads, one by one, and answer their ids. The thread's own settle or archive
/// is the person's `PATCH /api/threads/{id}` and proceeds whatever this answers.
pub(in crate::routes::crew) async fn lead_close(
    State(state): State<AppState>,
    Path(thread_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_close_lead(&thread_id, "user").await?))
}

/// The person's re-run of a task's key checks. The body may be empty, or `{ "reason": "..." }`. The answer is counts and outcomes.
pub(in crate::routes::crew) async fn rerun_checks(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    // The flag first: with it off nothing here exists, and the body is not even read.
    if !state.core.config.crew_preview {
        return Err(CoreError::NotFound("route".into()).into());
    }
    let body: wire::CrewTaskRerun = if body.iter().all(u8::is_ascii_whitespace) {
        wire::CrewTaskRerun { reason: None }
    } else {
        serde_json::from_slice(&body)
            .map_err(|_| CoreError::Invalid("the body is { \"reason\": text } or empty".into()))?
    };
    Ok(Json(
        state
            .core
            .crew_rerun_checks(&id, body.reason.as_deref(), "user")
            .await?,
    ))
}

/// The person's proof of a task's checks on its pull request's current head. No body. The answer is counts, the head and outcomes.
pub(in crate::routes::crew) async fn prove_head(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    // The flag first: with it off nothing here exists.
    if !state.core.config.crew_preview {
        return Err(CoreError::NotFound("route".into()).into());
    }
    Ok(Json(state.core.crew_prove_head(&id, "user").await?))
}

/// Saves a persistent check definition from a closed task's report without re-running the task.
pub(in crate::routes::crew) async fn add_task_check(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    // The flag first: with it off nothing here exists, and the body is not even read.
    if !state.core.config.crew_preview {
        return Err(CoreError::NotFound("route".into()).into());
    }
    let body: wire::AddTaskCheckBody = serde_json::from_slice(&body)
        .map_err(|_| CoreError::Invalid("the body must be a valid check definition".into()))?;
    Ok(Json(
        state.core.crew_add_task_check(&id, body, "user").await?,
    ))
}

/// A person's answer to one `manual` check of a task: `{ "decision": "pass" | "deny", "note": "..." }`, the note optional. The answer
/// is the checks of that task still waiting for a person, empty when it has carried on.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ManualDecision {
    decision: String,
    #[serde(default)]
    note: Option<String>,
}

/// A person passes or denies a `manual` check that holds a task. The route is classed `Person` (`routes/classes.rs`), so a caller
/// without this launch's person key never reaches it, and the core refuses a reply that would be an instruction to a worker.
pub(in crate::routes::crew) async fn decide_manual_check(
    State(state): State<AppState>,
    Path((id, check)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    // The flag first: with it off nothing here exists, and the body is not even read.
    if !state.core.config.crew_preview {
        return Err(CoreError::NotFound("route".into()).into());
    }
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(CoreError::Invalid(
            "the body names a decision: { \"decision\": \"pass\" | \"deny\" }".into(),
        )
        .into());
    }
    let asked: ManualDecision = serde_json::from_slice(&body).map_err(|_| {
        CoreError::Invalid(
            "the body is { \"decision\": \"pass\" | \"deny\", \"note\": text }".into(),
        )
    })?;
    let pass = match asked.decision.as_str() {
        "pass" => true,
        "deny" => false,
        _ => {
            return Err(CoreError::Invalid("decision: pass or deny".into()).into());
        }
    };
    let waiting = state
        .core
        .crew_decide_manual_check(&id, &check, pass, asked.note.as_deref(), "user")
        .await
        .map_err(|why| CoreError::Invalid(why.to_string()))?;
    Ok(Json(serde_json::json!({ "waiting": waiting })))
}
