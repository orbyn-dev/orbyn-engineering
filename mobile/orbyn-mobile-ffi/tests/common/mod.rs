use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream;
use orbyn_contracts::{
    ActionKind, Approval, ApprovalState, BotFaceShape, BotSessionState, CrewBotRole,
    DecideApproval, DelegatedBotSummary, EnqueueMessage, FileDiff, Run, RunState, SessionPlan,
    SessionPlanState, SessionPlanStep, Thread, ThreadBotsResponse, ThreadChannelState,
    ThreadPostDecision, ThreadPostRequest, ThreadRouteTarget,
};
use orbyn_mobile_ffi::MAX_FRAME_BYTES;
use serde_json::json;
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
pub struct RecordedRequest {
    pub method: String,
    pub raw_uri: String,
    pub auth: Option<String>,
    pub person_key: Option<String>,
}

#[derive(Clone, Default)]
pub struct MockState {
    pub requests: Arc<Mutex<Vec<RecordedRequest>>>,
    pub error_mode: Arc<Mutex<Option<(u16, String)>>>,
    pub sse_mode: Arc<Mutex<SseMode>>,
}

#[derive(Clone, Copy, Default)]
pub enum SseMode {
    #[default]
    Normal,
    Oversized,
}

async fn record_middleware(
    State(state): State<MockState>,
    request: Request,
    next: Next,
) -> Response {
    let auth = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let person_key = request
        .headers()
        .get("x-orbyn-person")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    state
        .requests
        .lock()
        .expect("lock requests")
        .push(RecordedRequest {
            method: request.method().to_string(),
            raw_uri: request.uri().to_string(),
            auth,
            person_key,
        });

    if let Some((status, body)) = state.error_mode.lock().expect("lock error_mode").clone() {
        let code = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        return (code, body).into_response();
    }
    next.run(request).await
}

fn sample_approval(id: &str, state: ApprovalState) -> Approval {
    Approval {
        id: id.to_owned(),
        thread_id: "thread-1".to_owned(),
        run_id: "run-1".to_owned(),
        kind: ActionKind::Command,
        summary: "cargo test".to_owned(),
        detail: json!({ "cmd": "cargo test" }),
        state,
        decided_by: (state != ApprovalState::Pending).then(|| "local".to_owned()),
        decided_at: (state != ApprovalState::Pending).then(|| "2026-12-14T10:00:00Z".to_owned()),
        created_at: "2026-12-14T09:59:00Z".to_owned(),
        via: None,
    }
}

fn sample_thread(id: &str) -> Thread {
    Thread {
        id: id.to_owned(),
        project_id: "proj-1".to_owned(),
        title: "Mobile Bridge".to_owned(),
        engine: "codex".to_owned(),
        model: Some("gpt-5".to_owned()),
        cwd: "/tmp/repo".to_owned(),
        worktree: None,
        skill_profile: None,
        active_run: Some(Run {
            id: "run-1".to_owned(),
            thread_id: id.to_owned(),
            state: RunState::Running,
            error: None,
            started_at: "2026-12-14T09:00:00Z".to_owned(),
            ended_at: None,
        }),
        last_run_state: Some(RunState::Running),
        created_at: "2026-12-14T09:00:00Z".to_owned(),
        updated_at: "2026-12-14T09:05:00Z".to_owned(),
        lifecycle: None,
        effort: None,
        options: BTreeMap::new(),
        goal: None,
        scratch: false,
        project_removed: false,
        removed_project_name: None,
        source: None,
        imported_at: None,
        profile_application: None,
    }
}

async fn list_approvals(Query(q): Query<BTreeMap<String, String>>) -> impl IntoResponse {
    assert_eq!(q.get("state").map(String::as_str), Some("pending"));
    Json(vec![sample_approval("app-1", ApprovalState::Pending)])
}

async fn decide_approval(
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<DecideApproval>,
) -> Response {
    if headers.get("x-orbyn-person").is_none() {
        return (
            StatusCode::FORBIDDEN,
            r#"{"code":"person_required","message":"Missing x-orbyn-person"}"#,
        )
            .into_response();
    }
    let next_state = if body.allow {
        ApprovalState::Allowed
    } else {
        ApprovalState::Denied
    };
    let mut approval = sample_approval(&id, next_state);
    approval.detail = json!({ "feedback": body.feedback, "remember": body.remember });
    Json(approval).into_response()
}

async fn list_threads() -> impl IntoResponse {
    Json(vec![sample_thread("thread-1")])
}

async fn get_thread(Path(id): Path<String>) -> impl IntoResponse {
    Json(sample_thread(&id))
}

async fn post_crew_channel(
    Path(id): Path<String>,
    Json(body): Json<ThreadPostRequest>,
) -> impl IntoResponse {
    Json(ThreadPostDecision {
        thread_id: id,
        state: ThreadChannelState::Dispatched,
        target: ThreadRouteTarget::DirectBot {
            bot_id: body.target_bot_id.unwrap_or_else(|| "chief".to_owned()),
        },
        llm_routing_calls: 0,
        stale_reasons: Vec::new(),
        delegated_bots: Vec::new(),
    })
}

async fn enqueue_thread_queue(
    Path(_id): Path<String>,
    Json(body): Json<EnqueueMessage>,
) -> impl IntoResponse {
    assert!(!body.prompt.is_empty());
    (
        StatusCode::CREATED,
        Json(json!({ "id": "q-1", "prompt": body.prompt })),
    )
}

async fn get_team_strip(Path(id): Path<String>) -> impl IntoResponse {
    Json(ThreadBotsResponse {
        thread_id: id.clone(),
        state: ThreadChannelState::Dispatched,
        bots: vec![DelegatedBotSummary {
            thread_id: id,
            bot_id: "rev-1".to_owned(),
            bot_name: "Reviewer".to_owned(),
            role: CrewBotRole::Reviewer,
            face_shape: BotFaceShape::Hex,
            face_color: "#3366ff".to_owned(),
            state: BotSessionState::Executing,
            status_label: "Reviewing diff".to_owned(),
            active_task_id: Some("t-9".to_owned()),
            queue_depth: 1,
            worker_thread_id: None,
            worktree: None,
            owned_paths: vec!["src/".to_owned()],
            context_percent: Some(55),
            active_tool_calls: Vec::new(),
            last_error: None,
            last_summary: None,
            subagents: None,
            helpers: Vec::new(),
        }],
        goal: None,
    })
}

async fn get_session_plan(Path(_id): Path<String>) -> impl IntoResponse {
    Json(SessionPlanState {
        revision: 4,
        plan: Some(SessionPlan {
            id: "plan-9".to_owned(),
            title: "Verify FFI".to_owned(),
            markdown: String::new(),
            constraints: "keep <= 450 lines".to_owned(),
            steps: vec![
                SessionPlanStep {
                    id: "1".to_owned(),
                    title: "Build".to_owned(),
                    completed: true,
                    ..SessionPlanStep::default()
                },
                SessionPlanStep {
                    id: "2".to_owned(),
                    title: "Test".to_owned(),
                    completed: false,
                    ..SessionPlanStep::default()
                },
            ],
        }),
    })
}

async fn get_diff(Path(_id): Path<String>) -> impl IntoResponse {
    Json(vec![FileDiff {
        path: "src/client.rs".to_owned(),
        status: "modified".to_owned(),
        additions: 15,
        deletions: 4,
        patch: "@@".to_owned(),
        hunk_staging: Vec::new(),
        repo_id: None,
    }])
}

async fn stream_events(State(state): State<MockState>) -> Response {
    let mode = *state.sse_mode.lock().expect("lock sse_mode");
    let chunks: Vec<Bytes> = match mode {
        SseMode::Normal => vec![
            Bytes::from_static(b": keep-alive\r\n"),
            Bytes::from_static(b"\r\ndata: {\"type\":\"changed\"}\r\n"),
            Bytes::from_static(b"\r\nid: 7\nevent: custom.ping\ndata: hel"),
            Bytes::from_static(b"lo\ndata: world\n\n"),
        ],
        SseMode::Oversized => vec![Bytes::from(vec![b'x'; MAX_FRAME_BYTES + 16])],
    };
    let body_stream = stream::iter(chunks.into_iter().map(Ok::<Bytes, Infallible>));
    (
        StatusCode::OK,
        [("content-type", "text/event-stream")],
        axum::body::Body::from_stream(body_stream),
    )
        .into_response()
}

pub async fn spawn_mock_server() -> (String, MockState) {
    let state = MockState::default();
    let app = Router::new()
        .route("/api/approvals", get(list_approvals))
        .route("/api/approvals/{id}/decide", post(decide_approval))
        .route("/api/threads", get(list_threads))
        .route("/api/threads/{id}", get(get_thread))
        .route(
            "/api/crew/threads/{id}/channel/post",
            post(post_crew_channel),
        )
        .route("/api/threads/{id}/queue", post(enqueue_thread_queue))
        .route("/api/crew/threads/{id}/bots", get(get_team_strip))
        .route("/api/threads/{id}/session-plan", get(get_session_plan))
        .route("/api/threads/{id}/diff", get(get_diff))
        .route("/api/shell/events", get(stream_events))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            record_middleware,
        ))
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), state)
}
