use std::collections::{BTreeMap, VecDeque};

use futures_util::{Stream, StreamExt, stream};
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue};
use reqwest::{Method, Response, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use url::Url;

use crate::config::MobileConfig;
use crate::dto::{
    MobileApprovalCard, MobileDiffSummary, MobilePlanView, MobileTeamStrip, MobileThreadSummary,
    project_approval, project_diff_summary, project_session_plan, project_team_strip,
    project_thread_summary,
};
use crate::error::MobileError;
use crate::sse::{MobileEvent, SseParser};
use orbyn_contracts::{
    Approval, DecideApproval, EnqueueMessage, FileDiff, SessionPlanState, Thread,
    ThreadBotsResponse, ThreadPostDecision, ThreadPostRequest,
};

const PERSON_HEADER: &str = "x-orbyn-person";
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;

/// Async HTTP/SSE client for the Orbyn service (`orbynd`).
#[derive(Clone, Debug)]
pub struct MobileClient {
    config: MobileConfig,
    http: reqwest::Client,
}

impl MobileClient {
    /// Builds a client from a validated [`MobileConfig`] with redirects disabled.
    pub fn new(config: MobileConfig) -> Result<Self, MobileError> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(config.stream_connect_timeout())
            .build()?;
        Ok(Self { config, http })
    }

    /// Returns a reference to the client configuration.
    pub fn config(&self) -> &MobileConfig {
        &self.config
    }

    /// Lists pending approvals via `GET /api/approvals?state=pending`.
    pub async fn list_pending_approvals(&self) -> Result<Vec<MobileApprovalCard>, MobileError> {
        let mut url = self.build_url(&["api", "approvals"])?;
        url.query_pairs_mut().append_pair("state", "pending");
        let approvals: Vec<Approval> = self.send_json(Method::GET, url, None::<&()>, false).await?;
        Ok(approvals.iter().map(project_approval).collect())
    }

    /// Decides an approval request via `POST /api/approvals/{id}/decide` (person-gated).
    pub async fn decide_approval(
        &self,
        approval_id: &str,
        allow: bool,
        remember: bool,
        feedback: Option<&str>,
    ) -> Result<MobileApprovalCard, MobileError> {
        let id = validate_path_segment(approval_id, "approval_id")?;
        let url = self.build_url(&["api", "approvals", id, "decide"])?;
        let body = DecideApproval {
            allow,
            remember,
            feedback: feedback.map(str::to_owned),
        };
        let approval: Approval = self.send_json(Method::POST, url, Some(&body), true).await?;
        Ok(project_approval(&approval))
    }

    /// Lists active threads via `GET /api/threads`.
    pub async fn list_threads(&self) -> Result<Vec<MobileThreadSummary>, MobileError> {
        let url = self.build_url(&["api", "threads"])?;
        let threads: Vec<Thread> = self.send_json(Method::GET, url, None::<&()>, false).await?;
        Ok(threads.iter().map(project_thread_summary).collect())
    }

    /// Fetches a single thread via `GET /api/threads/{id}`.
    pub async fn get_thread(&self, thread_id: &str) -> Result<MobileThreadSummary, MobileError> {
        let id = validate_path_segment(thread_id, "thread_id")?;
        let url = self.build_url(&["api", "threads", id])?;
        let thread: Thread = self.send_json(Method::GET, url, None::<&()>, false).await?;
        Ok(project_thread_summary(&thread))
    }

    /// Sends a follow-up message through the Crew thread channel via
    /// `POST /api/crew/threads/{id}/channel/post` (person-gated).
    pub async fn send_crew_followup(
        &self,
        thread_id: &str,
        project_id: &str,
        text: &str,
        target_bot_id: Option<&str>,
    ) -> Result<ThreadPostDecision, MobileError> {
        let id = validate_path_segment(thread_id, "thread_id")?;
        let project = validate_non_blank(project_id, "project_id")?;
        let message = validate_non_blank(text, "text")?;
        let target = target_bot_id
            .map(|bot| validate_non_blank(bot, "target_bot_id").map(str::to_owned))
            .transpose()?;

        let url = self.build_url(&["api", "crew", "threads", id, "channel", "post"])?;
        let body = ThreadPostRequest {
            project_id: project.to_owned(),
            text: message.to_owned(),
            mode: None,
            reply_to_task_id: None,
            run_solo_once: false,
            estimated_files: None,
            requires_new_test: false,
            target_bot_id: target,
        };
        self.send_json(Method::POST, url, Some(&body), true).await
    }

    /// Enqueues a follow-up prompt on a thread via `POST /api/threads/{id}/queue`.
    ///
    /// This is a `"local"` route in `orbynd` and does not send `x-orbyn-person`.
    pub async fn enqueue_followup(&self, thread_id: &str, prompt: &str) -> Result<(), MobileError> {
        let id = validate_path_segment(thread_id, "thread_id")?;
        let prompt = validate_non_blank(prompt, "prompt")?;
        let url = self.build_url(&["api", "threads", id, "queue"])?;
        let body = EnqueueMessage {
            prompt: prompt.to_owned(),
            attachment_ids: Vec::new(),
            model: None,
            effort: None,
            options: BTreeMap::new(),
        };
        self.send_empty_or_ignored_json(Method::POST, url, &body, false)
            .await
    }

    /// Fetches the Crew team strip for a thread via `GET /api/crew/threads/{id}/bots`.
    pub async fn get_team_strip(&self, thread_id: &str) -> Result<MobileTeamStrip, MobileError> {
        let id = validate_path_segment(thread_id, "thread_id")?;
        let url = self.build_url(&["api", "crew", "threads", id, "bots"])?;
        let bots: ThreadBotsResponse = self.send_json(Method::GET, url, None::<&()>, false).await?;
        Ok(project_team_strip(&bots))
    }

    /// Fetches a thread's session plan via `GET /api/threads/{id}/session-plan`.
    pub async fn get_session_plan(&self, thread_id: &str) -> Result<MobilePlanView, MobileError> {
        let id = validate_path_segment(thread_id, "thread_id")?;
        let url = self.build_url(&["api", "threads", id, "session-plan"])?;
        let state: SessionPlanState = self.send_json(Method::GET, url, None::<&()>, false).await?;
        Ok(project_session_plan(&state))
    }

    /// Fetches and summarizes a thread's working diff via `GET /api/threads/{id}/diff`.
    pub async fn get_diff_summary(
        &self,
        thread_id: &str,
    ) -> Result<MobileDiffSummary, MobileError> {
        let id = validate_path_segment(thread_id, "thread_id")?;
        let url = self.build_url(&["api", "threads", id, "diff"])?;
        let diffs: Vec<FileDiff> = self.send_json(Method::GET, url, None::<&()>, false).await?;
        Ok(project_diff_summary(&diffs))
    }

    /// Opens the live SSE event stream via `GET /api/shell/events` (never sends `x-orbyn-person`).
    pub async fn stream_events(
        &self,
    ) -> Result<impl Stream<Item = Result<MobileEvent, MobileError>> + Send, MobileError> {
        let url = self.build_url(&["api", "shell", "events"])?;
        let mut headers = self.auth_headers(false)?;
        headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));

        let response = tokio::time::timeout(
            self.config.stream_connect_timeout(),
            self.http.get(url).headers(headers).send(),
        )
        .await
        .map_err(|_| MobileError::Transport("SSE connection timed out".to_owned()))??;

        let response = ensure_success(response).await?;
        let byte_stream = response.bytes_stream();

        let event_stream = stream::unfold(
            (byte_stream, SseParser::new(), VecDeque::new(), false),
            |(mut byte_stream, mut parser, mut pending, mut terminated)| async move {
                loop {
                    if let Some(next) = pending.pop_front() {
                        return Some((next, (byte_stream, parser, pending, terminated)));
                    }
                    if terminated {
                        return None;
                    }

                    match byte_stream.next().await {
                        Some(Ok(chunk)) => match parser.push_chunk(&chunk) {
                            Ok(events) => {
                                for ev in events {
                                    pending.push_back(Ok(ev));
                                }
                            }
                            Err(err) => {
                                terminated = true;
                                pending.push_back(Err(err));
                            }
                        },
                        Some(Err(err)) => {
                            terminated = true;
                            pending.push_back(Err(MobileError::from(err)));
                        }
                        None => return None,
                    }
                }
            },
        );

        Ok(event_stream)
    }

    fn build_url(&self, segments: &[&str]) -> Result<Url, MobileError> {
        let mut url = self.config.endpoint().clone();
        {
            let mut path_segments = url.path_segments_mut().map_err(|()| {
                MobileError::InvalidEndpoint("endpoint URL cannot be a base".to_owned())
            })?;
            path_segments.pop_if_empty();
            for segment in segments {
                path_segments.push(segment);
            }
        }
        Ok(url)
    }

    fn auth_headers(&self, include_person_key: bool) -> Result<HeaderMap, MobileError> {
        let mut headers = HeaderMap::new();
        let bearer = HeaderValue::from_str(&format!("Bearer {}", self.config.token()))
            .map_err(|_| MobileError::InvalidArgument("invalid bearer token bytes".to_owned()))?;
        headers.insert(AUTHORIZATION, bearer);

        if include_person_key && let Some(key) = self.config.person_key() {
            let value = HeaderValue::from_str(key)
                .map_err(|_| MobileError::InvalidArgument("invalid person key bytes".to_owned()))?;
            headers.insert(PERSON_HEADER, value);
        }

        Ok(headers)
    }

    async fn send_json<B: Serialize + ?Sized, R: DeserializeOwned>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
        include_person_key: bool,
    ) -> Result<R, MobileError> {
        let response = self
            .execute_request(method, url, body, include_person_key)
            .await?;
        let bytes = response.bytes().await?;
        serde_json::from_slice(&bytes)
            .map_err(|err| MobileError::Decode(format!("failed to decode JSON response: {err}")))
    }

    async fn send_empty_or_ignored_json<B: Serialize + ?Sized>(
        &self,
        method: Method,
        url: Url,
        body: &B,
        include_person_key: bool,
    ) -> Result<(), MobileError> {
        let response = self
            .execute_request(method, url, Some(body), include_person_key)
            .await?;
        let _ = response.bytes().await?;
        Ok(())
    }

    async fn execute_request<B: Serialize + ?Sized>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
        include_person_key: bool,
    ) -> Result<Response, MobileError> {
        let headers = self.auth_headers(include_person_key)?;
        let mut req = self
            .http
            .request(method, url)
            .headers(headers)
            .timeout(self.config.request_timeout());

        if let Some(payload) = body {
            req = req.json(payload);
        }

        let response = req.send().await?;
        ensure_success(response).await
    }
}

async fn ensure_success(response: Response) -> Result<Response, MobileError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }

    let status_code = status.as_u16();
    let body = read_bounded_error_body(response, status).await;
    Err(MobileError::from_http_response(status_code, &body))
}

async fn read_bounded_error_body(response: Response, status: StatusCode) -> Vec<u8> {
    let mut out = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(next) = stream.next().await {
        match next {
            Ok(chunk) => {
                let remaining = MAX_ERROR_BODY_BYTES.saturating_sub(out.len());
                if remaining == 0 {
                    break;
                }
                let take = chunk.len().min(remaining);
                out.extend_from_slice(&chunk[..take]);
                if out.len() >= MAX_ERROR_BODY_BYTES {
                    break;
                }
            }
            Err(_) => {
                if out.is_empty() {
                    return status.canonical_reason().unwrap_or("").as_bytes().to_vec();
                }
                break;
            }
        }
    }
    out
}

fn validate_path_segment<'a>(value: &'a str, label: &str) -> Result<&'a str, MobileError> {
    if value.trim().is_empty() {
        return Err(MobileError::InvalidArgument(format!(
            "{label} must not be blank"
        )));
    }
    if value == "." || value == ".." {
        return Err(MobileError::InvalidArgument(format!(
            "{label} must not be '.' or '..'"
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(MobileError::InvalidArgument(format!(
            "{label} must not contain control characters"
        )));
    }
    Ok(value)
}

fn validate_non_blank<'a>(value: &'a str, label: &str) -> Result<&'a str, MobileError> {
    if value.trim().is_empty() {
        return Err(MobileError::InvalidArgument(format!(
            "{label} must not be blank"
        )));
    }
    Ok(value)
}
