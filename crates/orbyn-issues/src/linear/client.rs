use super::parse::*;
use crate::host::tracker_origin_override;
use orbyn_contracts::{IssueActivity, IssueReactionCount};
use orbyn_util::error::{CoreError, Result};
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Client, StatusCode, Url, redirect};
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::time::Duration;
use zeroize::Zeroizing;

pub(super) const TIMEOUT: Duration = Duration::from_secs(10);
/// The most one answer may hold. A longer one is refused, not cut.
pub(super) const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;
pub struct Linear {
    /// `https://api.linear.app`, validated, no trailing slash.
    host: String,
    token: Zeroizing<String>,
    client: Client,
    timeout: Duration,
}

impl std::fmt::Debug for Linear {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Linear")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

pub(super) fn unavailable() -> CoreError {
    CoreError::TrackerUnavailable("Linear did not answer.".into())
}

pub(super) fn unreadable() -> CoreError {
    CoreError::TrackerUnavailable("Linear answered something unreadable.".into())
}

pub(super) fn too_big() -> CoreError {
    CoreError::TrackerUnavailable("Linear answered more than we read.".into())
}

pub(super) fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

/// No proxy, no referer and no redirect to another origin: the token header would follow it.
pub(super) fn build_client(https_only: bool) -> Result<Client> {
    Client::builder()
        .https_only(https_only)
        .no_proxy()
        .referer(false)
        .redirect(redirect::Policy::custom(|attempt| {
            let same = attempt
                .previous()
                .first()
                .is_some_and(|first| same_origin(first, attempt.url()));
            if same && attempt.previous().len() <= MAX_REDIRECTS {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| unavailable())
}

pub(super) fn shared_client() -> Result<Client> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let client = build_client(true)?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

pub(super) struct Fetched {
    pub(super) headers: HeaderMap,
    pub(super) body: Vec<u8>,
}

/// A failed status in the service's own words. The tracker's body is never passed on.
pub(super) fn rate_limited(headers: &HeaderMap) -> CoreError {
    CoreError::TrackerRateLimited(format!(
        "Linear asked us to slow down. Try again {}.",
        wait_words(wait_seconds(headers))
    ))
}

pub(super) fn failure(status: StatusCode, headers: &HeaderMap) -> CoreError {
    match status.as_u16() {
        401 => CoreError::TrackerNotConnected(
            "Linear did not accept the saved token. Connect again with a new one.".into(),
        ),
        403 => CoreError::TrackerForbidden("Linear refused access to this team.".into()),
        404 => CoreError::NotFound("issue".into()),
        429 => rate_limited(headers),
        _ => unavailable(),
    }
}

/// Seconds to wait, from an integer `Retry-After`, then from Linear's `X-RateLimit-Requests-Reset` (UTC epoch
/// milliseconds). An HTTP-date `Retry-After` and anything else are unknown.
pub(super) fn wait_seconds(headers: &HeaderMap) -> Option<u64> {
    if let Some(seconds) = headers
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
    {
        return Some(seconds);
    }
    let reset = headers
        .get("x-ratelimit-requests-reset")?
        .to_str()
        .ok()?
        .trim()
        .parse::<i64>()
        .ok()?;
    let millis = reset.saturating_sub(orbyn_util::util::unix_now_ms()).max(0);
    Some(u64::try_from(millis / 1000).unwrap_or(u64::MAX))
}

pub(super) fn wait_words(seconds: Option<u64>) -> String {
    match seconds.map(|s| s.min(24 * 60 * 60)) {
        None => "in a minute".to_owned(),
        Some(0 | 1) => "in a second".to_owned(),
        Some(s) if s < 120 => format!("in {s} seconds"),
        Some(s) => format!("in {} minutes", s.div_ceil(60)),
    }
}

/// Case, spaces, underscores and hyphens do not change an error kind: `AUTHENTICATION_ERROR`,
/// `authentication error` and `AuthenticationError` are the same.
pub(super) fn error_kind(text: &str) -> String {
    text.chars()
        .filter(|ch| !matches!(ch, ' ' | '_' | '-'))
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

/// The first error kind in an `errors` array, normalised: `extensions.type` is read before `extensions.code`.
pub(super) fn first_kind(rows: &[Value]) -> Option<String> {
    rows.iter().find_map(|error| {
        let extensions = error.get("extensions")?;
        ["type", "code"].iter().find_map(|key| {
            extensions
                .get(*key)
                .and_then(Value::as_str)
                .filter(|kind| !kind.is_empty())
                .map(error_kind)
        })
    })
}

/// The failure of a WRITE: Linear answered (HTTP 200) that it did not accept the input, so nothing was stored and the person
/// sees a refusal (`invalid_input`), not the "did not answer, possibly created" of a lost reply. Every other kind keeps the
/// read mapping (rate limit, authentication, forbidden, and the fixed generic failure for timeouts, 5xx-like and unknown kinds).
pub(super) fn write_failure(headers: &HeaderMap, value: &Value) -> Option<CoreError> {
    let refused = value
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|rows| first_kind(rows))
        .is_some_and(|kind| kind == "invalidinput");
    if refused {
        return Some(CoreError::Invalid(NOT_ACCEPTED.into()));
    }
    graphql_failure(headers, value, false)
}

/// What a write Linear refused as invalid says; Linear's own text is never shown.
pub(super) const NOT_ACCEPTED: &str = "Linear did not accept the issue.";

/// Linear answers HTTP 200 with an `errors` array on failure. `extensions.type` is read before `extensions.code`;
/// the tracker's `message` is never used, and any kind this reader does not know is the fixed generic failure.
pub(super) fn graphql_failure(
    headers: &HeaderMap,
    value: &Value,
    detail: bool,
) -> Option<CoreError> {
    let errors = value.get("errors")?;
    let Some(rows) = errors.as_array() else {
        return Some(unreadable());
    };
    if rows.is_empty() {
        return None;
    }
    let kind = first_kind(rows);
    Some(match kind.as_deref() {
        Some("authenticationerror" | "authentication") => CoreError::TrackerNotConnected(
            "Linear did not accept the saved token. Connect again with a new one.".into(),
        ),
        Some("forbidden") => {
            CoreError::TrackerForbidden("Linear refused access to this team.".into())
        }
        Some("ratelimited" | "ratelimit") => rate_limited(headers),
        Some("invalidinput" | "notfound" | "entitynotfound") if detail => {
            CoreError::NotFound("issue".into())
        }
        _ => unavailable(),
    })
}

impl Linear {
    /// A reader of the one Linear endpoint. A stored host that is not `https://api.linear.app` is refused here,
    /// before any request.
    pub fn new(host: &str, token: Zeroizing<String>) -> Result<Self> {
        if let Some(origin) = tracker_origin_override("linear") {
            return Ok(Self {
                host: origin,
                token,
                client: build_client(false)?,
                timeout: TIMEOUT,
            });
        }
        Ok(Self {
            host: validate_linear_host(host)?,
            token,
            client: shared_client()?,
            timeout: TIMEOUT,
        })
    }

    /// A reader of a local fake server over plain http, which only tests may build.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(base: &str, token: &str, timeout: Duration) -> Self {
        Self {
            host: base.trim_end_matches('/').to_owned(),
            token: Zeroizing::new(token.to_owned()),
            client: build_client(false).unwrap(),
            timeout,
        }
    }

    /// One GraphQL call: a fixed document and its variable values, so no text is ever spliced into the query.
    pub(super) async fn fetch(&self, body: &Value) -> Result<Fetched> {
        let mut token = HeaderValue::from_str(self.token.as_str()).map_err(|_| {
            CoreError::TrackerNotConnected(
                "The saved Linear token cannot be used. Connect again with a new one.".into(),
            )
        })?;
        token.set_sensitive(true);
        let mut response = self
            .client
            .post(format!("{}/graphql", self.host))
            .header(reqwest::header::AUTHORIZATION, token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "application/json")
            .body(body.to_string())
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|_| unavailable())?;
        let status = response.status();
        if !status.is_success() {
            return Err(failure(status, response.headers()));
        }
        if response
            .content_length()
            .is_some_and(|n| n > MAX_RESPONSE as u64)
        {
            return Err(too_big());
        }
        let headers = response.headers().clone();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
            if body.len() + chunk.len() > MAX_RESPONSE {
                return Err(too_big());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Fetched { headers, body })
    }

    /// The `data` of a read whose `errors` array is empty. `detail` decides whether a not-found error is the
    /// contract's `not_found` (for a single issue) or the generic failure (for a listing).
    pub(super) fn answer(got: &Fetched, detail: bool) -> Result<Value> {
        let value: Value = serde_json::from_slice(&got.body).map_err(|_| unreadable())?;
        if let Some(error) = graphql_failure(&got.headers, &value, detail) {
            return Err(error);
        }
        Ok(value)
    }

    /// One GraphQL call whose fixed document and variable values are the whole request.
    pub(super) async fn graph(&self, query: &str, variables: Value, detail: bool) -> Result<Value> {
        let got = self
            .fetch(&json!({ "query": query, "variables": variables }))
            .await?;
        Self::answer(&got, detail)
    }

    /// One GraphQL WRITE: like `graph`, but an input Linear says is invalid is a refusal (`write_failure`).
    pub(super) async fn graph_write(&self, query: &str, variables: Value) -> Result<Value> {
        let got = self
            .fetch(&json!({ "query": query, "variables": variables }))
            .await?;
        let value: Value = serde_json::from_slice(&got.body).map_err(|_| unreadable())?;
        if let Some(error) = write_failure(&got.headers, &value) {
            return Err(error);
        }
        Ok(value)
    }

    /// The team's own id, which every write names.
    pub(super) async fn team_id(&self, scope: &str) -> Result<String> {
        let value = self
            .graph(TEAM_ID_QUERY, json!({ "key": scope }), false)
            .await?;
        value
            .pointer("/data/teams/nodes/0/id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| CoreError::TrackerUnavailable("Linear has no team by that key.".into()))
    }

    /// The label ids for these names: Linear writes labels by id, so a name the workspace lacks refuses the write
    /// rather than being dropped. A workspace label (one with no team) is offered in every team.
    /// The labels this team and the workspace offer, as `(id, name)` pairs. Read once for a create's labels and
    /// for a template's label names.
    pub(super) async fn label_names(&self, scope: &str) -> Result<Vec<(String, String)>> {
        let value = self.graph(LABELS_QUERY, json!({}), false).await?;
        let rows = value
            .pointer("/data/issueLabels/nodes")
            .and_then(Value::as_array)
            .ok_or_else(unreadable)?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                let name = row.get("name").and_then(Value::as_str)?;
                let id = row.get("id").and_then(Value::as_str)?;
                let team = row.pointer("/team/key").and_then(Value::as_str);
                team.is_none_or(|key| key.eq_ignore_ascii_case(scope))
                    .then(|| (id.to_owned(), name.to_owned()))
            })
            .collect())
    }

    pub(super) async fn label_ids(&self, scope: &str, names: &[String]) -> Result<Vec<String>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let labels = self.label_names(scope).await?;
        names
            .iter()
            .map(|name| {
                labels
                    .iter()
                    .find(|(_, seen)| seen.eq_ignore_ascii_case(name))
                    .map(|(id, _)| id.clone())
                    .ok_or_else(|| {
                        CoreError::Invalid("Linear has no label by one of the names given.".into())
                    })
            })
            .collect()
    }

    /// The issue's internal id, refused unless it sits in the bound team.
    pub(super) async fn issue_internal_id(&self, scope: &str, key: &str) -> Result<String> {
        issue_key(key)?;
        let value = self
            .graph(ISSUE_REF_QUERY, json!({ "id": key }), true)
            .await?;
        let node = value
            .pointer("/data/issue")
            .filter(|node| !node.is_null())
            .ok_or_else(|| CoreError::NotFound("issue".into()))?;
        let team = node.pointer("/team/key").and_then(Value::as_str);
        if !team.is_some_and(|team| team.eq_ignore_ascii_case(scope)) {
            return Err(CoreError::NotFound("issue".into()));
        }
        node.get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| CoreError::NotFound("issue".into()))
    }

    /// Proves a comment id belongs to one issue before a reaction is written to it: comment ids are workspace-wide,
    /// so a Person-authorized caller must not have a reaction written outside the scope the guard checked.
    pub(super) async fn comment_belongs(&self, issue: &str, comment: &str) -> Result<()> {
        let value = self
            .graph(COMMENT_REF_QUERY, json!({ "id": comment }), true)
            .await?;
        let node = value
            .pointer("/data/comment")
            .filter(|node| !node.is_null())
            .ok_or_else(|| CoreError::NotFound("issue".into()))?;
        if node.pointer("/issue/id").and_then(Value::as_str) != Some(issue) {
            return Err(CoreError::NotFound("issue".into()));
        }
        Ok(())
    }

    /// The rows of the subject's reactions: the issue by identifier, or the comment by its id.
    pub(super) async fn reaction_rows(
        &self,
        key: &str,
        comment: Option<&str>,
    ) -> Result<Vec<Value>> {
        let query = if comment.is_some() {
            COMMENT_REACTIONS_QUERY
        } else {
            ISSUE_REACTIONS_QUERY
        };
        let id = comment.unwrap_or(key);
        let value = self.graph(query, json!({ "id": id }), false).await?;
        let path = if comment.is_some() {
            "/data/comment/reactions"
        } else {
            "/data/issue/reactions"
        };
        Ok(value
            .pointer(path)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    /// The signed-in account's id: a reaction is found among the others by its owner.
    pub(super) async fn viewer_id(&self) -> Result<String> {
        let value = self.graph(VIEWER_QUERY, json!({}), false).await?;
        value
            .pointer("/data/viewer/id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                CoreError::TrackerUnavailable("Linear did not say who this key belongs to.".into())
            })
    }

    /// The reader's own reaction id of one emoji on the subject, if it is there: what a removal deletes.
    pub(super) async fn own_reaction(
        &self,
        key: &str,
        comment: Option<&str>,
        emoji: &str,
    ) -> Result<Option<String>> {
        let rows = self.reaction_rows(key, comment).await?;
        let viewer = self.viewer_id().await?;
        for row in rows {
            if row.get("emoji").and_then(Value::as_str) == Some(emoji)
                && row.pointer("/user/id").and_then(Value::as_str) == Some(viewer.as_str())
            {
                return Ok(row.get("id").and_then(Value::as_str).map(str::to_owned));
            }
        }
        Ok(None)
    }

    /// The issue's reactions as Linear reports them. `None` when the read fails: the reaction is already written, so
    /// its answer is the issue without counts rather than an error.
    pub(super) async fn issue_reactions(&self, key: &str) -> Option<Vec<IssueReactionCount>> {
        let value = self
            .graph(ISSUE_REACTIONS_QUERY, json!({ "id": key }), false)
            .await
            .ok()?;
        let rows = value
            .pointer("/data/issue/reactions")
            .and_then(Value::as_array)?;
        reaction_counts(rows)
    }

    /// The issue's close and reopen events, best effort. Linear's order for `history` is not relied on (UNVERIFIED:
    /// no real workspace was read), so every page is followed, at most `MAX_HISTORY_PAGES`; a history that is not
    /// read to its end, an answer that is unreadable or a page Linear will not give leaves no event known
    /// (docs/issues.md), never a window that may hold the oldest changes instead of the newest.
    pub(super) async fn issue_activity(&self, key: &str) -> Vec<IssueActivity> {
        let mut rows: Vec<Value> = Vec::new();
        let mut after = Value::Null;
        for _ in 0..MAX_HISTORY_PAGES {
            let Ok(value) = self
                .graph(
                    ISSUE_HISTORY_QUERY,
                    json!({ "id": key, "after": after }),
                    false,
                )
                .await
            else {
                return Vec::new();
            };
            let Some(page) = value.pointer("/data/issue/history") else {
                return Vec::new();
            };
            let Some(nodes) = page.get("nodes").and_then(Value::as_array) else {
                return Vec::new();
            };
            rows.extend(nodes.iter().cloned());
            match page
                .pointer("/pageInfo/hasNextPage")
                .and_then(Value::as_bool)
            {
                Some(false) => return activity(&rows),
                Some(true) => match page.pointer("/pageInfo/endCursor").and_then(Value::as_str) {
                    // A cursor that does not advance would read the same page again.
                    Some(end)
                        if !end.is_empty()
                            && end.len() <= MAX_CURSOR_BYTES
                            && after.as_str() != Some(end) =>
                    {
                        after = json!(end);
                    }
                    _ => return Vec::new(),
                },
                None => return Vec::new(),
            }
        }
        Vec::new()
    }
}
