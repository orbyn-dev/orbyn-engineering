use super::MAX_AWARD_PAGES;
use super::parse::{
    ACTIVITY_PAGE, MAX_ACTIVITY, MAX_ASSIGNEES, MAX_AWARDS_PER_PAGE, MAX_BODY_BYTES, MAX_LABELS,
    MAX_TITLE, StoredClipped, activity, clip, parse_json, reaction_counts, text,
};
use crate::error::{CoreError, Result};
use crate::issues::MAX_TEMPLATE_BODY_BYTES;
use crate::issues::frame::cut;
use crate::issues::host::{tracker_origin_override, validate_host};
use orbyn_contracts::{IssueActivity, IssueCounts, IssueReactionCount, IssueTemplate};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, StatusCode, Url, redirect};
use serde_json::Value;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

pub(super) const TIMEOUT: Duration = Duration::from_secs(10);
/// The most one answer may hold. A longer one is refused, not cut.
pub(super) const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;
pub(crate) struct GitLab {
    /// `https://host[/prefix]`, validated, no trailing slash.
    pub(super) host: String,
    pub(super) token: Zeroizing<String>,
    pub(super) client: Client,
    pub(super) timeout: Duration,
}

impl std::fmt::Debug for GitLab {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitLab")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

/// The header GitLab reads a personal or project token from. Names are case-insensitive on the wire.
pub(super) fn token_header() -> HeaderName {
    HeaderName::from_static("private-token")
}

pub(super) fn unavailable() -> CoreError {
    CoreError::TrackerUnavailable("GitLab did not answer.".into())
}

pub(super) fn unreadable() -> CoreError {
    CoreError::TrackerUnavailable("GitLab answered something unreadable.".into())
}

pub(super) fn too_big() -> CoreError {
    CoreError::TrackerUnavailable("GitLab answered more than we read.".into())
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

impl GitLab {
    /// A reader of one connection. A host that is not `https://` is refused here, before any request. A debug build may instead send every request to the loopback origin in `ORBYN_E2E_TRACKER_ORIGIN_<KIND>`.
    pub(crate) fn new(host: &str, token: Zeroizing<String>) -> Result<Self> {
        Self::with_origin(host, token, tracker_origin_override("gitlab"))
    }

    /// `new` with the loopback origin already read (None in a release build), so a test needs no environment variable.
    pub(super) fn with_origin(
        host: &str,
        token: Zeroizing<String>,
        origin: Option<String>,
    ) -> Result<Self> {
        if let Some(origin) = origin {
            return Ok(Self {
                host: origin,
                token,
                client: build_client(false)?,
                timeout: TIMEOUT,
            });
        }
        Ok(Self {
            host: validate_host(host)?,
            token,
            client: shared_client()?,
            timeout: TIMEOUT,
        })
    }

    /// A reader of a local fake server over plain http, which only tests may build.
    #[cfg(test)]
    pub(crate) fn for_test(base: &str, token: &str, timeout: Duration) -> Self {
        Self {
            host: base.trim_end_matches('/').to_owned(),
            token: Zeroizing::new(token.to_owned()),
            client: build_client(false).unwrap(),
            timeout,
        }
    }

    /// One read of the API. `what` names the thing a 404 means is missing.
    pub(super) async fn fetch(
        &self,
        path: &str,
        query: &[(&str, String)],
        what: &str,
    ) -> Result<Fetched> {
        self.send(Method::GET, path, query, None, what).await
    }

    /// One request of the API, read or write. The token, host, redirect, timeout and size rules are the read's; a
    /// JSON body travels in the body, never in the address, and never as an argument.
    pub(super) async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
        what: &str,
    ) -> Result<Fetched> {
        let mut token = HeaderValue::from_str(self.token.as_str()).map_err(|_| {
            CoreError::TrackerNotConnected(
                "The saved GitLab token cannot be used. Connect again with a new one.".into(),
            )
        })?;
        token.set_sensitive(true);
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.host))
            .query(query)
            .header(token_header(), token)
            .header(reqwest::header::ACCEPT, "application/json")
            .timeout(self.timeout);
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.to_string());
        }
        let mut response = request.send().await.map_err(|_| unavailable())?;
        let status = response.status();
        if !status.is_success() {
            return Err(failure(status, response.headers(), what));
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

    /// One page of the issue's `resource_state_events`, with the page count GitLab says there are.
    pub(super) async fn state_events_page(
        &self,
        issue_path: &str,
        page: u32,
    ) -> Option<(Vec<Value>, Option<u32>)> {
        let fetched = self
            .fetch(
                &format!("{issue_path}/resource_state_events"),
                &[
                    ("per_page", ACTIVITY_PAGE.to_string()),
                    ("page", page.to_string()),
                ],
                "issue",
            )
            .await
            .ok()?;
        let Value::Array(rows) = parse_json(&fetched.body).ok()? else {
            return None;
        };
        let pages = fetched
            .headers
            .get("x-total-pages")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u32>().ok());
        Some((rows, pages))
    }

    /// The issue's close and reopen events, oldest first and at most 50 (the newest when more), best effort.
    pub(super) async fn timeline(&self, issue_path: &str) -> Vec<IssueActivity> {
        let Some((first, pages)) = self.state_events_page(issue_path, 1).await else {
            return Vec::new();
        };
        let Some(pages) = pages else {
            // No page count: a full first page may be followed by more, so the newest events are unknown.
            if first.len() >= ACTIVITY_PAGE {
                return Vec::new();
            }
            let mut events = activity(&first);
            let skip = events.len().saturating_sub(MAX_ACTIVITY);
            return events.split_off(skip);
        };
        let mut found = Vec::new();
        let mut page = pages.max(1);
        // At most the last two pages: each holds up to 100 events, and the cap is 50.
        for _ in 0..2 {
            let rows = if page == 1 {
                first.clone()
            } else {
                match self.state_events_page(issue_path, page).await {
                    Some((rows, _)) => rows,
                    None => return Vec::new(),
                }
            };
            let mut events = activity(&rows);
            events.extend(found);
            found = events;
            if found.len() >= MAX_ACTIVITY || page == 1 {
                break;
            }
            page -= 1;
        }
        let skip = found.len().saturating_sub(MAX_ACTIVITY);
        found.split_off(skip)
    }

    /// One `PUT` of the issue's own fields, the person's text in the body's field values and never in the address.
    /// The answer is not read here: the caller reads the issue back for the shape a detail read has.
    pub(super) async fn put_issue(&self, project: &str, key: &str, payload: &Value) -> Result<()> {
        let path = format!("/api/v4/projects/{project}/issues/{key}");
        self.send(Method::PUT, &path, &[], Some(payload), "issue")
            .await?;
        Ok(())
    }

    /// The sets of the issue GitLab holds that are longer than one read returns, which is what makes every copy of it
    /// the app can hold the cut form (docs/issues.md, "Issue writes and list controls"). A detail read carries the
    /// description but not these answers, so a write that would replace the description, the labels or the assignees
    /// reads the stored issue first.
    pub(super) async fn stored_clipped(&self, project: &str, key: &str) -> Result<StoredClipped> {
        let path = format!("/api/v4/projects/{project}/issues/{key}");
        let got = self.fetch(&path, &[], "issue").await?;
        let value = parse_json(&got.body)?;
        let count = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        };
        Ok(StoredClipped {
            description: text(&value, "description").len() > MAX_BODY_BYTES,
            labels: count("labels") > MAX_LABELS,
            assignees: count("assignees") > MAX_ASSIGNEES,
        })
    }

    /// The tracker's totals, before any filter. Best effort: no answer means no totals, never a failed list.
    pub(super) async fn counts(&self, project: &str) -> Option<IssueCounts> {
        let path = format!("/api/v4/projects/{project}/issues_statistics");
        let got = self
            .fetch(&path, &[("scope", "all".to_owned())], "project")
            .await
            .ok()?;
        let value: Value = serde_json::from_slice(&got.body).ok()?;
        let counts = value.get("statistics")?.get("counts")?;
        let n = |key: &str| {
            counts
                .get(key)?
                .as_u64()
                .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
        };
        Some(IssueCounts {
            open: n("opened")?,
            closed: n("closed")?,
        })
    }

    /// The username the saved token belongs to: GitLab removes an award by its id, so the reader must know which
    /// award is its own.
    pub(super) async fn signed_in_login(&self) -> Result<String> {
        let got = self.fetch("/api/v4/user", &[], "user").await?;
        let value = parse_json(&got.body)?;
        value
            .get("username")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .ok_or_else(unreadable)
    }

    /// The reader's own award of one name on a subject, if there is one: its id is what a removal takes.
    pub(super) async fn own_award(
        &self,
        subject: &str,
        name: &str,
        login: &str,
    ) -> Result<Option<u64>> {
        for page in 1..=MAX_AWARD_PAGES {
            let got = self
                .fetch(
                    subject,
                    &[
                        ("per_page", MAX_AWARDS_PER_PAGE.to_string()),
                        ("page", page.to_string()),
                    ],
                    "issue",
                )
                .await?;
            let rows = parse_json(&got.body)?;
            let rows = rows.as_array().ok_or_else(unreadable)?;
            for row in rows {
                if row.get("name").and_then(Value::as_str) == Some(name)
                    && row
                        .pointer("/user/username")
                        .and_then(Value::as_str)
                        .is_some_and(|user| user.eq_ignore_ascii_case(login))
                    && let Some(id) = row.get("id").and_then(Value::as_u64)
                {
                    return Ok(Some(id));
                }
            }
            if rows.len() < MAX_AWARDS_PER_PAGE {
                return Ok(None);
            }
            if page == MAX_AWARD_PAGES {
                // The reader's own award may be on a page this reader does not read: a removal must not answer
                // success while it could not see it.
                return Err(CoreError::TrackerUnavailable(
                    "GitLab's award list is longer than Orbyn reads.".into(),
                ));
            }
        }
        Ok(None)
    }

    /// The issue's reactions as GitLab reports them, each under its own award name. `None` when the read fails:
    /// the reaction is already written, so its answer is the issue without counts rather than an error.
    pub(super) async fn issue_reactions(
        &self,
        project: &str,
        key: &str,
    ) -> Option<Vec<IssueReactionCount>> {
        let path = format!("/api/v4/projects/{project}/issues/{key}/award_emoji");
        let got = self
            .fetch(&path, &[("per_page", "100".to_owned())], "issue")
            .await
            .ok()?;
        let rows = parse_json(&got.body).ok()?;
        // A full first page may have more behind it: the answer is no counts, never a partial list presented as
        // the totals.
        if rows.as_array()?.len() >= MAX_AWARDS_PER_PAGE {
            return None;
        }
        reaction_counts(&rows)
    }
}

pub(super) struct Fetched {
    pub(super) headers: HeaderMap,
    pub(super) body: Vec<u8>,
}

/// A failed status in the service's own words. The tracker's body is never passed on.
pub(super) fn failure(status: StatusCode, headers: &HeaderMap, what: &str) -> CoreError {
    match status.as_u16() {
        401 => CoreError::TrackerNotConnected(
            "GitLab did not accept the saved token. Connect again with a new one.".into(),
        ),
        403 => CoreError::TrackerForbidden("GitLab refused access to this project.".into()),
        404 => CoreError::NotFound(what.to_owned()),
        429 => CoreError::TrackerRateLimited(format!(
            "GitLab asked us to slow down. Try again {}.",
            wait_words(retry_after(headers))
        )),
        _ => unavailable(),
    }
}

/// Seconds to wait, from `Retry-After` (seconds) or `RateLimit-Reset` (a Unix time). Anything else is unknown.
pub(super) fn retry_after(headers: &HeaderMap) -> Option<u64> {
    let number = |name: &str| headers.get(name)?.to_str().ok()?.trim().parse::<u64>().ok();
    number("retry-after").or_else(|| {
        let reset = number("ratelimit-reset")?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        Some(reset.saturating_sub(now))
    })
}

pub(super) fn wait_words(seconds: Option<u64>) -> String {
    match seconds.map(|s| s.min(24 * 60 * 60)) {
        None => "in a minute".to_owned(),
        Some(0 | 1) => "in a second".to_owned(),
        Some(s) if s < 120 => format!("in {s} seconds"),
        Some(s) => format!("in {} minutes", s.div_ceil(60)),
    }
}

impl GitLab {
    /// One project template with its body. GitLab's project templates carry one markdown body and no labels or
    /// description of their own.
    pub(super) async fn template_body(
        &self,
        project: &str,
        key: String,
        listed: Option<String>,
    ) -> Result<IssueTemplate> {
        let content = self
            .fetch(
                &format!("/api/v4/projects/{project}/templates/issues/{key}"),
                &[],
                "template",
            )
            .await?;
        let value = parse_json(&content.body)?;
        // The list's name when the read came from the list, else the body read's own.
        let name = listed.unwrap_or_else(|| {
            let own = text(&value, "name");
            clip(if own.is_empty() { &key } else { &own }, MAX_TITLE)
        });
        Ok(IssueTemplate {
            id: key,
            name,
            description: None,
            body: cut(&text(&value, "content"), MAX_TEMPLATE_BODY_BYTES).to_owned(),
            labels: Vec::new(),
        })
    }
}
