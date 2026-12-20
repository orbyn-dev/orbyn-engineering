//! The host's half of an MCP App page: the web asks here for what the page asked
//! the host for. These routes need the service token like any other; the page
//! itself only ever holds its render's frame token, which cannot reach them.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::{ApiJson, ApiResult, AppState, LOCAL_USER};
use axum::Router;
use axum::routing::{get, post, put};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/threads/{id}/mcp-apps/{render_id}/tool-call",
            post(tool_call),
        )
        .route(
            "/api/threads/{id}/mcp-apps/{render_id}/message",
            post(message),
        )
        .route(
            "/api/threads/{id}/mcp-apps/{render_id}/context",
            put(context),
        )
        .route(
            "/api/threads/{id}/mcp-apps/{render_id}/tool-info",
            get(tool_info),
        )
        .route(
            "/api/threads/{id}/mcp-app-context",
            get(pending_context).delete(clear_context),
        )
}

#[derive(Deserialize)]
pub struct ToolCall {
    name: String,
    #[serde(default)]
    arguments: Option<Value>,
    /// The person confirmed this call in the host's own dialog.
    #[serde(default)]
    confirmed: bool,
}

pub async fn tool_call(
    State(state): State<AppState>,
    Path((id, render_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<ToolCall>,
) -> ApiResult<impl IntoResponse> {
    let arguments = body.arguments.unwrap_or_else(|| json!({}));
    let result = state
        .core
        .mcp_app_tool_call(
            &id,
            &render_id,
            &body.name,
            &arguments,
            body.confirmed,
            LOCAL_USER,
        )
        .await?;
    Ok(Json(result))
}

#[derive(Deserialize)]
pub struct Message {
    text: String,
    #[serde(default)]
    confirmed: bool,
}

pub async fn message(
    State(state): State<AppState>,
    Path((id, render_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<Message>,
) -> ApiResult<impl IntoResponse> {
    let queued =
        state
            .core
            .mcp_app_message(&id, &render_id, &body.text, body.confirmed, LOCAL_USER)?;
    Ok(Json(queued))
}

/// The app's own tool as its MCP server advertises it. The page names nothing here:
/// the server and tool come from the render's own record, so no request payload can
/// choose or override what the host is told.
pub async fn tool_info(
    State(state): State<AppState>,
    Path((id, render_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    let info = state
        .core
        .mcp_app_tool_info(&id, &render_id, LOCAL_USER)
        .await?;
    Ok(Json(info))
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Context {
    Legacy {
        text: String,
    },
    Scoped {
        receipt_text: String,
        note_id: Option<String>,
    },
}

pub async fn pending_context(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let pending = state.core.pending_mcp_app_context(&id)?;
    Ok(Json(json!({ "pending": pending })))
}

/// The page's latest note for the model, sent with the thread's next turn.
pub async fn context(
    State(state): State<AppState>,
    Path((id, render_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<Context>,
) -> ApiResult<impl IntoResponse> {
    let (text, receipt, expected) = match body {
        Context::Legacy { text } => (text, false, None),
        Context::Scoped {
            receipt_text,
            note_id,
        } => (receipt_text, true, note_id),
    };
    let note_id = state.core.mcp_app_context(
        &id,
        &render_id,
        &text,
        receipt,
        expected.as_deref(),
        LOCAL_USER,
    )?;
    Ok(match note_id {
        Some(note_id) => {
            Json(json!({ "render_id": render_id, "note_id": note_id })).into_response()
        }
        None => axum::http::StatusCode::NO_CONTENT.into_response(),
    })
}

#[derive(Deserialize)]
pub struct ClearContext {
    render_id: Option<String>,
    note_id: Option<String>,
}

/// Drops only the note the card saw.
pub async fn clear_context(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ClearContext>,
) -> ApiResult<impl IntoResponse> {
    state
        .core
        .clear_mcp_app_context(&id, query.render_id.as_deref(), query.note_id.as_deref())?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}
