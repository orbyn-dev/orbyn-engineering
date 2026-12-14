//! Typed loopback-only `orbynd` HTTP & SSE client backed by `orbyn-contracts`.

use std::fmt;
use std::pin::Pin;
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use orbyn_contracts::{
    CrewDashboard, Project, ProjectCrewProfile, ServerInfo, SessionPlanState, Thread,
};
use reqwest::{Client, RequestBuilder, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;
use url::Url;

use crate::auth::{AuthCredentials, OriginError, PERSON_KEY_HEADER, validate_loopback_http_url};
use crate::sse::{SseEvent, SseParser};

/// Boxed async stream of decoded [`SseEvent`]s from `GET /api/stream`.
pub type SseStream = Pin<Box<dyn Stream<Item = Result<SseEvent, ClientError>> + Send>>;

/// Error returned by [`OrbyndClient`].
#[derive(Debug, Error)]
pub enum ClientError {
    #[error("rejected non-loopback orbynd URL: {0}")]
    InvalidOrigin(#[from] OriginError),
    #[error("invalid endpoint URL: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("HTTP transport error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("failed to decode JSON response: {0}")]
    Decode(#[from] serde_json::Error),
    #[error("orbynd returned HTTP {status}: {body}")]
    UnexpectedStatus { status: u16, body: String },
    #[error("invalid UTF-8 in SSE stream: {0}")]
    Utf8(#[from] std::str::Utf8Error),
}

/// Async loopback-only client for `orbynd`.
#[derive(Clone)]
pub struct OrbyndClient {
    base_url: Url,
    credentials: AuthCredentials,
    http: Client,
    stream_http: Client,
}

impl fmt::Debug for OrbyndClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrbyndClient")
            .field("base_url", &self.base_url.as_str())
            .field("credentials", &self.credentials)
            .finish()
    }
}

impl OrbyndClient {
    /// Creates a new client after validating that `base_url` is a loopback `http` origin.
    pub fn new(base_url: &str, credentials: AuthCredentials) -> Result<Self, ClientError> {
        let _validated = validate_loopback_http_url(base_url)?;
        let normalized = format!("{}/", base_url.trim_end_matches('/'));
        let parsed = Url::parse(&normalized)?;

        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?;

        let stream_http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;

        Ok(Self {
            base_url: parsed,
            credentials,
            http,
            stream_http,
        })
    }

    /// Returns the validated loopback base URL.
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    pub(crate) fn endpoint(&self, path: &str) -> Result<Url, ClientError> {
        let joined = self.base_url.join(path.trim_start_matches('/'))?;
        if joined.origin() != self.base_url.origin()
            || !joined.username().is_empty()
            || joined.password().is_some()
        {
            return Err(ClientError::InvalidOrigin(OriginError::NonLoopbackHost));
        }
        Ok(joined)
    }

    /// Joins `prefix` with arbitrary path `segments`, percent-encoding each segment and
    /// rejecting empty or dot-traversal segments (`"."` / `".."`).
    pub(crate) fn endpoint_segments(
        &self,
        prefix: &str,
        segments: &[&str],
    ) -> Result<Url, ClientError> {
        let mut url = self.endpoint(prefix)?;
        {
            let mut path_segments = url.path_segments_mut().map_err(|()| {
                ClientError::InvalidUrl(url::ParseError::RelativeUrlWithCannotBeABaseBase)
            })?;
            path_segments.pop_if_empty();
            for segment in segments {
                if segment.is_empty() || *segment == "." || *segment == ".." {
                    return Err(ClientError::InvalidUrl(
                        url::ParseError::InvalidDomainCharacter,
                    ));
                }
                path_segments.push(segment);
            }
        }
        Ok(url)
    }

    pub(crate) fn authed(&self, builder: RequestBuilder) -> RequestBuilder {
        let builder = builder.bearer_auth(self.credentials.token());
        if let Some(person_key) = self.credentials.person_key() {
            builder.header(PERSON_KEY_HEADER, person_key)
        } else {
            builder
        }
    }

    pub(crate) async fn send_json<T: DeserializeOwned>(
        &self,
        builder: RequestBuilder,
    ) -> Result<T, ClientError> {
        let resp = self.authed(builder).send().await?;
        parse_json(resp).await
    }

    pub(crate) async fn send_no_content(&self, builder: RequestBuilder) -> Result<(), ClientError> {
        let resp = self.authed(builder).send().await?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            Err(ClientError::UnexpectedStatus { status, body })
        }
    }

    pub(crate) async fn get_json<T: DeserializeOwned>(&self, url: Url) -> Result<T, ClientError> {
        self.send_json(self.http.get(url)).await
    }

    pub(crate) async fn post_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        url: Url,
        body: &B,
    ) -> Result<T, ClientError> {
        self.send_json(self.http.post(url).json(body)).await
    }

    pub(crate) async fn post_empty<T: DeserializeOwned>(&self, url: Url) -> Result<T, ClientError> {
        self.send_json(self.http.post(url)).await
    }

    pub(crate) async fn post_json_no_content<B: Serialize + ?Sized>(
        &self,
        url: Url,
        body: &B,
    ) -> Result<(), ClientError> {
        self.send_no_content(self.http.post(url).json(body)).await
    }

    pub(crate) async fn post_no_content(&self, url: Url) -> Result<(), ClientError> {
        self.send_no_content(self.http.post(url)).await
    }

    pub(crate) async fn put_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        url: Url,
        body: &B,
    ) -> Result<T, ClientError> {
        self.send_json(self.http.put(url).json(body)).await
    }

    pub(crate) async fn patch_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        url: Url,
        body: &B,
    ) -> Result<T, ClientError> {
        self.send_json(self.http.patch(url).json(body)).await
    }

    pub(crate) async fn delete_json<T: DeserializeOwned>(
        &self,
        url: Url,
    ) -> Result<T, ClientError> {
        self.send_json(self.http.delete(url)).await
    }

    pub(crate) async fn delete_no_content(&self, url: Url) -> Result<(), ClientError> {
        self.send_no_content(self.http.delete(url)).await
    }

    pub(crate) async fn get_bytes(
        &self,
        url: Url,
    ) -> Result<(Option<String>, Vec<u8>), ClientError> {
        let resp = self.authed(self.http.get(url)).send().await?;
        if resp.status().is_success() {
            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let bytes = resp.bytes().await?.to_vec();
            Ok((content_type, bytes))
        } else {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            Err(ClientError::UnexpectedStatus { status, body })
        }
    }

    pub(crate) async fn post_bytes_json<T: DeserializeOwned>(
        &self,
        url: Url,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Result<T, ClientError> {
        self.send_json(
            self.http
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, content_type)
                .body(bytes),
        )
        .await
    }

    /// `GET /api/info`
    pub async fn info(&self) -> Result<ServerInfo, ClientError> {
        let url = self.endpoint("/api/info")?;
        self.get_json(url).await
    }

    /// `GET /api/projects`
    pub async fn list_projects(&self) -> Result<Vec<Project>, ClientError> {
        let url = self.endpoint("/api/projects")?;
        self.get_json(url).await
    }

    /// `GET /api/threads`
    pub async fn list_threads(
        &self,
        project_id: Option<&str>,
        archived: bool,
    ) -> Result<Vec<Thread>, ClientError> {
        let mut url = self.endpoint("/api/threads")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(project_id) = project_id {
                pairs.append_pair("project_id", project_id);
            }
            if archived {
                pairs.append_pair("archived", "true");
            }
        }
        self.get_json(url).await
    }

    /// `GET /api/threads/{thread_id}/session-plan`
    pub async fn session_plan(&self, thread_id: &str) -> Result<SessionPlanState, ClientError> {
        let url = self.endpoint_segments("/api/threads", &[thread_id, "session-plan"])?;
        self.get_json(url).await
    }

    /// `GET /api/crew/dashboard?project={project_id}`
    pub async fn crew_home(&self, project_id: &str) -> Result<CrewDashboard, ClientError> {
        let mut url = self.endpoint("/api/crew/dashboard")?;
        url.query_pairs_mut().append_pair("project", project_id);
        self.get_json(url).await
    }

    /// `GET /api/crew/projects/{project_id}/profile`
    pub async fn crew_profile(&self, project_id: &str) -> Result<ProjectCrewProfile, ClientError> {
        let url = self.endpoint_segments("/api/crew/projects", &[project_id, "profile"])?;
        self.get_json(url).await
    }

    /// `GET /api/stream` — opens the live multiplexed SSE stream.
    pub async fn stream_events(&self) -> Result<SseStream, ClientError> {
        self.stream_sse_path("/api/stream", None).await
    }

    pub(crate) async fn stream_sse_path(
        &self,
        path: &str,
        last_event_id: Option<&str>,
    ) -> Result<SseStream, ClientError> {
        let url = self.endpoint(path)?;
        self.stream_sse_url(url, last_event_id).await
    }

    pub(crate) async fn stream_sse_url(
        &self,
        url: Url,
        last_event_id: Option<&str>,
    ) -> Result<SseStream, ClientError> {
        let mut req = self
            .authed(self.stream_http.get(url))
            .header(reqwest::header::ACCEPT, "text/event-stream");
        if let Some(id) = last_event_id {
            req = req.header("Last-Event-ID", id);
        }
        let resp = req.send().await?;

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(ClientError::UnexpectedStatus { status, body });
        }

        let byte_stream = resp.bytes_stream();
        let event_stream = futures_util::stream::unfold(
            (
                byte_stream,
                SseParser::new(),
                Vec::<u8>::new(),
                std::collections::VecDeque::new(),
                false,
            ),
            |(mut bytes, mut parser, mut utf8_buf, mut pending, mut finished)| async move {
                loop {
                    if let Some(evt) = pending.pop_front() {
                        return Some((Ok(evt), (bytes, parser, utf8_buf, pending, finished)));
                    }
                    if finished {
                        return None;
                    }
                    match bytes.next().await {
                        Some(Ok(chunk)) => {
                            utf8_buf.extend_from_slice(&chunk);
                            match std::str::from_utf8(&utf8_buf) {
                                Ok(text) => {
                                    for evt in parser.push_chunk(text) {
                                        pending.push_back(evt);
                                    }
                                    utf8_buf.clear();
                                }
                                Err(err) if err.error_len().is_none() => {
                                    let valid_up_to = err.valid_up_to();
                                    if valid_up_to > 0
                                        && let Ok(prefix) =
                                            std::str::from_utf8(&utf8_buf[..valid_up_to])
                                    {
                                        for evt in parser.push_chunk(prefix) {
                                            pending.push_back(evt);
                                        }
                                    }
                                    utf8_buf.drain(..valid_up_to);
                                }
                                Err(err) => {
                                    finished = true;
                                    return Some((
                                        Err(ClientError::Utf8(err)),
                                        (bytes, parser, utf8_buf, pending, finished),
                                    ));
                                }
                            }
                        }
                        Some(Err(err)) => {
                            finished = true;
                            return Some((
                                Err(ClientError::Http(err)),
                                (bytes, parser, utf8_buf, pending, finished),
                            ));
                        }
                        None => {
                            finished = true;
                            if !utf8_buf.is_empty()
                                && let Err(err) = std::str::from_utf8(&utf8_buf)
                            {
                                return Some((
                                    Err(ClientError::Utf8(err)),
                                    (bytes, parser, utf8_buf, pending, finished),
                                ));
                            }
                            if let Some(evt) = parser.finish() {
                                pending.push_back(evt);
                            }
                        }
                    }
                }
            },
        );

        Ok(Box::pin(event_stream))
    }
}

async fn parse_json<T: DeserializeOwned>(resp: Response) -> Result<T, ClientError> {
    if resp.status().is_success() {
        let bytes = resp.bytes().await?;
        Ok(serde_json::from_slice::<T>(&bytes)?)
    } else {
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        Err(ClientError::UnexpectedStatus { status, body })
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
