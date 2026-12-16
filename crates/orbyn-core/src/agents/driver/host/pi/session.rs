//! Ephemeral Pi host-session helper for idle `revert_session` (`rollback`) and
//! `fork_session` (`fork`). Acquires the pooled host, resumes the saved session file
//! without an MCP extension, runs the request, and always closes the host session.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::agents::driver::host::connection::{Connection, RequestError};
use crate::agents::driver::host::frames::ErrorKind;
use crate::agents::driver::host::options;
use crate::agents::driver::host::outcome::HOST_STOPPED;
use crate::agents::driver::host::pool::Pool;
use crate::error::{CoreError, Result};

fn map_error(error: RequestError) -> CoreError {
    match error {
        RequestError::Closed => CoreError::EngineUnavailable(HOST_STOPPED.to_owned()),
        RequestError::Unsupported(kind) => {
            CoreError::Unsupported(format!("The engine host does not offer {kind}."))
        }
        RequestError::Failed(error) => match error.effective_kind() {
            ErrorKind::SessionLost => CoreError::SessionLost,
            ErrorKind::Unsupported => CoreError::Unsupported(
                error
                    .message_text()
                    .unwrap_or("The engine host does not support this request.")
                    .to_owned(),
            ),
            ErrorKind::InvalidRequest => CoreError::Invalid(
                error
                    .message_text()
                    .unwrap_or("The engine host refused the request.")
                    .to_owned(),
            ),
            _ => CoreError::EngineUnavailable(
                error
                    .message_text()
                    .unwrap_or("The engine host refused the request.")
                    .to_owned(),
            ),
        },
    }
}

async fn open_resumed(
    pool: &Arc<Pool>,
    program: &str,
    args: &[String],
    cwd: &Path,
    session: &str,
) -> Result<(Arc<Connection>, String)> {
    let options = options::pi_launch(program, args)?;
    let connection = pool
        .acquire()
        .await
        .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
    let session_id = format!("pi-session-{}", crate::util::new_id());
    let open = json!({
        "operation": "resume",
        "sessionId": session_id,
        "engineSessionId": session,
        "cwd": cwd,
        "options": options,
    });
    if let Err(error) = connection.request("open", open).await {
        close_session(&connection, &session_id).await;
        return Err(map_error(error));
    }
    Ok((connection, session_id))
}

async fn close_session(connection: &Connection, session_id: &str) {
    let _ = connection
        .request("closeSession", json!({ "sessionId": session_id }))
        .await;
}

/// Rolls back an idle Pi session before `before_turn` by opening it briefly on the host,
/// running `rollback`, and closing the ephemeral session.
pub(in crate::agents::driver::host) async fn revert(
    pool: &Arc<Pool>,
    program: &str,
    args: &[String],
    cwd: &Path,
    session: &str,
    before_turn: &str,
) -> Result<Option<String>> {
    let (connection, session_id) = open_resumed(pool, program, args, cwd, session).await?;
    let reply = connection
        .request(
            "rollback",
            json!({ "sessionId": session_id, "beforeTurn": before_turn }),
        )
        .await;
    close_session(&connection, &session_id).await;
    let reply = reply.map_err(map_error)?;
    if !reply.get("ok").and_then(Value::as_bool).unwrap_or(false) {
        return Err(CoreError::EngineUnavailable(
            "Pi refused to roll back the session.".into(),
        ));
    }
    Ok(reply
        .get("engineSessionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && *id != session)
        .map(str::to_owned))
}

/// Forks an idle Pi session up to `at_turn` (or the whole session when `None`) by opening
/// it briefly on the host, running `fork`, and closing the ephemeral session.
pub(in crate::agents::driver::host) async fn fork(
    pool: &Arc<Pool>,
    program: &str,
    args: &[String],
    cwd: &Path,
    session: &str,
    at_turn: Option<&str>,
) -> Result<Option<String>> {
    let (connection, session_id) = open_resumed(pool, program, args, cwd, session).await?;
    let mut payload = json!({ "sessionId": session_id });
    if let Some(turn) = at_turn {
        payload["atTurn"] = json!(turn);
    }
    let reply = connection.request("fork", payload).await;
    close_session(&connection, &session_id).await;
    let reply = reply.map_err(map_error)?;
    let forked = reply
        .get("engineSessionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            CoreError::EngineUnavailable("Pi fork did not return a session id.".into())
        })?;
    Ok(Some(forked))
}
