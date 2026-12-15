//! Local-only semantic VCS routes (`sem` status, diff, impact, certify).

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::IntoResponse;
use axum::routing::get;
use serde::Deserialize;

use crate::http::{ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/sem/status", get(sem_status))
        .route("/api/projects/{id}/sem/diff", get(sem_diff))
        .route("/api/projects/{id}/sem/impact", get(sem_impact))
        .route("/api/projects/{id}/sem/certify", get(sem_certify))
}

fn non_empty(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Deserialize)]
struct SemDiffQuery {
    thread_id: Option<String>,
    range: Option<String>,
    #[serde(default)]
    staged: bool,
}

#[derive(Deserialize)]
struct SemImpactQuery {
    thread_id: Option<String>,
    target: Option<String>,
    diff: Option<String>,
    file: Option<String>,
    #[serde(default)]
    tests: bool,
}

#[derive(Deserialize)]
struct SemCertifyQuery {
    thread_id: Option<String>,
    range: Option<String>,
}

async fn sem_status(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.core.sem_status().await)
}

async fn sem_diff(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<SemDiffQuery>,
) -> ApiResult<impl IntoResponse> {
    let response = state
        .core
        .sem_diff(
            &id,
            non_empty(&query.thread_id),
            non_empty(&query.range),
            query.staged,
        )
        .await?;
    Ok(Json(response))
}

async fn sem_impact(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<SemImpactQuery>,
) -> ApiResult<impl IntoResponse> {
    let response = state
        .core
        .sem_impact(
            &id,
            non_empty(&query.thread_id),
            non_empty(&query.target),
            non_empty(&query.diff),
            non_empty(&query.file),
            query.tests,
        )
        .await?;
    Ok(Json(response))
}

async fn sem_certify(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<SemCertifyQuery>,
) -> ApiResult<impl IntoResponse> {
    let response = state
        .core
        .sem_certify(&id, non_empty(&query.thread_id), non_empty(&query.range))
        .await?;
    Ok(Json(response))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbyn_core::crew::fixtures;
    use orbyn_core::{Core, CoreConfig};
    use serde_json::Value;

    use super::super::fixture::{Server, TempDir};
    use super::super::router;
    use crate::http::AppState;
    use crate::http::access::Access;

    struct Served {
        port: u16,
        core: Arc<Core>,
        project_dir: std::path::PathBuf,
        _served: Server,
    }

    fn serve(name: &str) -> Served {
        let folder = TempDir::new(&format!("orbynd-sem-{name}"));
        let dir = folder.path().to_owned();
        let project_dir = dir.join("work");
        std::fs::create_dir_all(&project_dir).unwrap();
        let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
        config.crew_confine_workers = false;
        let core = Arc::new(Core::open(config).unwrap());
        let app = router(AppState {
            core: Arc::clone(&core),
            claude_auth: Arc::new(
                orbyn_core::agents::driver::claude::account::auth::ClaudeAuthManager::new(),
            ),
            access: Arc::new(Access::new("token", vec![], None)),
            remote: false,
            ui_dir: None,
            images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
        });
        let served = Server::start(app, folder);
        let port = served.port();
        Served {
            port,
            core,
            project_dir,
            _served: served,
        }
    }

    async fn get_authed(port: u16, path: &str) -> (u16, Value) {
        let response = reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}{path}"))
            .bearer_auth("token")
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn sem_status_requires_auth_and_reports_local_only() {
        let app = serve("status");
        let unauth = reqwest::get(format!("http://127.0.0.1:{}/api/sem/status", app.port))
            .await
            .unwrap();
        assert_eq!(unauth.status().as_u16(), 401);

        let (status, body) = get_authed(app.port, "/api/sem/status").await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["local_only"], true);
        assert_eq!(body["pinned_version"], "v0.30.1");
    }

    #[tokio::test]
    async fn sem_project_routes_validate_inputs_and_answer_json() {
        let app = serve("projects");
        let (missing_status, _) = get_authed(app.port, "/api/projects/missing/sem/diff").await;
        assert_eq!(missing_status, 404);

        let project_id = fixtures::add_project(&app.core, &app.project_dir.to_string_lossy());

        let (bad_diff, bad_diff_body) = get_authed(
            app.port,
            &format!("/api/projects/{project_id}/sem/diff?range=-rf"),
        )
        .await;
        assert_eq!(bad_diff, 400, "{bad_diff_body}");
        assert_eq!(bad_diff_body["code"], "invalid_input");

        let (bad_impact, bad_impact_body) = get_authed(
            app.port,
            &format!("/api/projects/{project_id}/sem/impact?file=../secret"),
        )
        .await;
        assert_eq!(bad_impact, 400, "{bad_impact_body}");
        assert_eq!(bad_impact_body["code"], "invalid_input");

        let (bad_certify, bad_certify_body) = get_authed(
            app.port,
            &format!("/api/projects/{project_id}/sem/certify?range=-rf"),
        )
        .await;
        assert_eq!(bad_certify, 400, "{bad_certify_body}");
        assert_eq!(bad_certify_body["code"], "invalid_input");

        for path in [
            format!("/api/projects/{project_id}/sem/diff"),
            format!("/api/projects/{project_id}/sem/impact?tests=true"),
            format!("/api/projects/{project_id}/sem/certify"),
        ] {
            let (code, body) = get_authed(app.port, &path).await;
            assert_eq!(code, 200, "{path}: {body}");
            assert_eq!(body["local_only"], true, "{path}: {body}");
        }
    }
}
