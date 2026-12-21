//! Context handoff routes: pinning constraints for future handoffs.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::post;
use orbyn_core::CoreError;
use serde::Deserialize;

use crate::http::{ApiJson, ApiResult, AppState};

pub(super) fn routes() -> Router<AppState> {
    Router::new().route(
        "/api/threads/{id}/handoff-pin",
        post(pin_handoff_constraint),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinHandoffConstraint {
    text: String,
}

async fn pin_handoff_constraint(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<PinHandoffConstraint>,
) -> ApiResult<impl IntoResponse> {
    let pinned_at = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|err| CoreError::Invalid(format!("Failed to format timestamp: {err}")))?;
    let appended = state
        .core
        .pin_handoff_constraint(&id, &body.text, &pinned_at)?;
    Ok((StatusCode::CREATED, Json(appended)))
}

#[cfg(test)]
mod handoff_pin_tests {
    use std::sync::Arc;

    use super::*;
    use crate::routes::fixture::TempDir;
    use orbyn_contracts::AgUiEvent;
    use orbyn_core::Core;
    use orbyn_core::store::{NewProject, NewThread};

    fn test_state(dir: &std::path::Path) -> AppState {
        let mut config = orbyn_core::CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Arc::new(Core::open(config).unwrap());
        AppState {
            core,
            claude_auth: Arc::new(
                orbyn_core::agents::driver::claude::account::auth::ClaudeAuthManager::new(),
            ),
            access: Arc::new(crate::Access::new("token", vec![], None)),
            remote: false,
            ui_dir: None,
            images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
        }
    }

    #[tokio::test]
    async fn pin_handoff_constraint_appends_context_pin_event() {
        let folder = TempDir::new("orbynd-handoff-pin");
        let state = test_state(folder.path());
        let repo = folder.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let project = state
            .core
            .store
            .add_project(NewProject {
                path: repo.to_str().unwrap(),
                name: "repo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let thread = state
            .core
            .store
            .create_thread(NewThread {
                project_id: project.id,
                title: "t".into(),
                engine: "codex".into(),
                model: None,
                cwd: repo.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let response = pin_handoff_constraint(
            State(state.clone()),
            Path(thread.id.clone()),
            ApiJson(PinHandoffConstraint {
                text: "  Always preserve migration order  ".into(),
            }),
        )
        .await
        .ok()
        .expect("pin_handoff_constraint should succeed")
        .into_response();
        assert_eq!(response.status(), StatusCode::CREATED);

        let events = state.core.thread_events_after(&thread.id, 0, 10).unwrap();
        assert_eq!(events.len(), 1);
        match &events[0].event {
            AgUiEvent::Custom { name, value } => {
                assert_eq!(name, "context.pin");
                assert_eq!(value["text"], "Always preserve migration order");
                assert!(value["pinned_at"].as_str().is_some_and(|s| !s.is_empty()));
            }
            other => panic!("unexpected event: {other:?}"),
        }

        let empty = pin_handoff_constraint(
            State(state.clone()),
            Path(thread.id.clone()),
            ApiJson(PinHandoffConstraint { text: "   ".into() }),
        )
        .await;
        assert!(empty.is_err());

        let oversized = pin_handoff_constraint(
            State(state.clone()),
            Path(thread.id.clone()),
            ApiJson(PinHandoffConstraint {
                text: "x".repeat(4001),
            }),
        )
        .await;
        assert!(oversized.is_err());

        let missing = pin_handoff_constraint(
            State(state),
            Path("missing-thread".into()),
            ApiJson(PinHandoffConstraint {
                text: "Keep tests green".into(),
            }),
        )
        .await;
        assert!(missing.is_err());
    }
}
