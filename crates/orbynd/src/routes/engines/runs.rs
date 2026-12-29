//! Runs: start, cancel and force-stop a run, and a thread's workflows.

use axum::Json;
use axum::Router;
use axum::extract::{MatchedPath, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts::ModelSelection;
use orbyn_contracts::{PermissionMode, StartRun, UpdateThread, WorkflowStop};
use orbyn_core::CoreError;
use orbyn_core::agents::selection;

use crate::http::{ApiJson, ApiResult, AppState, LOCAL_USER};

pub fn routes(state: AppState) -> Router<AppState> {
    // The one-turn override is the person's, at this computer (docs/cursor-thread-contract.md).
    let person = Router::new()
        .route(
            "/api/threads/{id}/send-without-approvals",
            post(send_without_approvals),
        )
        .route_layer(from_fn_with_state(
            state,
            super::engine_credentials::local_only,
        ));
    Router::new()
        .merge(person)
        .route("/api/threads/{id}/runs", post(start_run))
        .route("/api/runs/{id}/cancel", post(cancel_run))
        .route("/api/threads/{id}/force-stop", post(force_stop))
        .route(
            "/api/threads/{id}/workflows/{item}/script",
            get(workflow_script),
        )
        .route(
            "/api/threads/{id}/workflows/{item}/stop",
            post(stop_workflow),
        )
}

pub(super) fn send_attempt(
    state: &AppState,
    thread: &str,
    headers: &HeaderMap,
    operation: &str,
    body: &impl serde::Serialize,
    expected: Option<&orbyn_contracts::ExpectedHarness>,
) -> ApiResult<Option<orbyn_core::SendAttempt>> {
    let mut modes = headers.get_all("x-orbyn-expected-mode").iter();
    let mode = match modes.next().map(|value| value.as_bytes()) {
        None => None,
        Some(b"solo") => Some(orbyn_contracts::CrewThreadMode::Solo),
        Some(b"team") => Some(orbyn_contracts::CrewThreadMode::Team),
        _ => return Err(CoreError::Invalid("Invalid X-Orbyn-Expected-Mode.".into()).into()),
    };
    if modes.next().is_some() || (mode.is_some() && !headers.contains_key("idempotency-key")) {
        return Err(
            CoreError::Invalid("Expected one conversation mode and one send key.".into()).into(),
        );
    }
    let mut keys = headers.get_all("idempotency-key").iter();
    let Some(value) = keys.next() else {
        if expected.is_some() {
            return Err(
                CoreError::Invalid("A reviewed image send requires a send key.".into()).into(),
            );
        }
        return Ok(None);
    };
    if keys.next().is_some() {
        return Err(CoreError::Invalid("Expected one Idempotency-Key.".into()).into());
    }
    let key = value
        .to_str()
        .map_err(|_| CoreError::Invalid("Invalid Idempotency-Key.".into()))?;
    let mut attempt = orbyn_core::SendAttempt::new(key, operation, body)?;
    if let Some(expected) = mode {
        attempt = attempt.expecting(expected, state.core.runs.channel_mode(thread))?;
    }
    Ok(Some(attempt.expecting_harness(expected)?))
}

async fn start_run(
    State(state): State<AppState>,
    matched: MatchedPath,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<StartRun>,
) -> ApiResult<impl IntoResponse> {
    let result = orbyn_core::conversation::runs::result::ResultRequest::from_body(
        body.result_schema.clone(),
        body.purpose,
    )?;
    // A run may ask for a looser permission mode. Raising it grants an engine more, so it needs the person key (#441,
    // docs/worker-token-isolation.md); keeping or lowering the mode stays `Local`.
    let thread = state.core.thread(&id)?;
    let needs_key = |wanted: PermissionMode, current: PermissionMode| -> ApiResult<()> {
        if wanted.looser_than(current) {
            state.access.person_check_field(
                &headers,
                "POST",
                matched.as_str(),
                "permission_mode",
            )?;
        }
        Ok(())
    };
    if let Some(wanted) = body.permission_mode {
        let current = thread
            .lifecycle
            .as_ref()
            .map_or(PermissionMode::Supervised, |lifecycle| {
                lifecycle.permission_mode
            });
        needs_key(wanted, current)?;
    }
    let attempt = send_attempt(
        &state,
        &id,
        &headers,
        "runs",
        &body,
        body.expected_harness.as_ref(),
    )?;
    if let Some(key) = &attempt
        && let Some(run) = state.core.runs.replay_run(&id, key)?
    {
        return Ok((StatusCode::ACCEPTED, Json(run)));
    }
    let wanted = ModelSelection {
        model: body.model.clone(),
        effort: body.effort.clone(),
        options: body.options.clone(),
    };
    state
        .core
        .check_turn_with_uploads(
            &thread,
            &wanted,
            &body.attachment_ids,
            body.expected_harness.as_ref(),
        )
        .await?;
    if body.permission_mode.is_some() || !selection::is_empty(&wanted) {
        // Reauthorize after the await and bind that decision to the writer transaction.
        let expected = if let Some(mode) = body.permission_mode {
            let current = state.core.thread_permission_mode(&id)?;
            needs_key(mode, current)?;
            Some(current)
        } else {
            None
        };
        let patch = UpdateThread {
            permission_mode: body.permission_mode,
            model: wanted.model,
            effort: wanted.effort,
            options: Some(wanted.options),
            ..UpdateThread::default()
        };
        state
            .core
            .update_thread_if_mode(&id, &patch, LOCAL_USER, expected)?;
    }
    let run = state.core.runs.admit_once(
        &id,
        &body.prompt,
        &body.attachment_ids,
        LOCAL_USER,
        result,
        attempt.as_ref(),
    )?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

/// Runs ONE turn with No approvals on an engine that never asks, and stores nothing: the thread's saved mode stays, so the next
/// send is refused again. The body is a send's, minus the mode it would have saved. It does not skip the notice.
async fn send_without_approvals(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<StartRun>,
) -> ApiResult<impl IntoResponse> {
    if body.result_schema.is_some() || body.purpose.is_some() {
        return Err(CoreError::Invalid(
            "A typed result is not available when sending once without approvals.".into(),
        )
        .into());
    }
    if body.expected_harness.is_some() {
        return Err(
            CoreError::Invalid("Send a reviewed image with approvals enabled.".into()).into(),
        );
    }
    if body.permission_mode.is_some() {
        return Err(CoreError::Invalid(
            "This sends once without approvals and saves no mode. Leave the permission mode out."
                .into(),
        )
        .into());
    }
    let wanted = ModelSelection {
        model: body.model.clone(),
        effort: body.effort.clone(),
        options: body.options.clone(),
    };
    let thread = state.core.thread(&id)?;
    state
        .core
        .check_turn_with_uploads(
            &thread,
            &wanted,
            &body.attachment_ids,
            body.expected_harness.as_ref(),
        )
        .await?;
    if !selection::is_empty(&wanted) {
        let patch = UpdateThread {
            model: wanted.model,
            effort: wanted.effort,
            options: Some(wanted.options),
            ..UpdateThread::default()
        };
        state.core.update_thread(&id, &patch, LOCAL_USER)?;
    }
    let run = state.core.runs.admit_without_approvals(
        &id,
        &body.prompt,
        &body.attachment_ids,
        LOCAL_USER,
    )?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

async fn cancel_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state.core.runs.cancel(&id)?;
    Ok(StatusCode::ACCEPTED)
}

async fn force_stop(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.runs.force_stop(&id, LOCAL_USER).await?))
}

async fn workflow_script(
    State(state): State<AppState>,
    Path((id, item)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.workflow_script(&id, &item)?))
}

async fn stop_workflow(
    State(state): State<AppState>,
    Path((id, item)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    state.core.runs.stop_workflow(&id, &item, LOCAL_USER)?;
    Ok((StatusCode::ACCEPTED, Json(WorkflowStop { requested: true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_looser_mode_counts_as_raising_it() {
        use PermissionMode::*;
        assert!(AutoEdits.looser_than(Supervised));
        assert!(FullAccess.looser_than(Auto));
        assert!(FullAccess.looser_than(Supervised));
        assert!(!Auto.looser_than(Auto));
        assert!(!Supervised.looser_than(FullAccess));
        assert!(!AutoEdits.looser_than(Auto));
    }
}
