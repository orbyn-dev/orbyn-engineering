use super::parse::{
    LABEL_PAGE, MAX_ACTIVITY, MAX_ASSIGNEES, MAX_BODY_BYTES, MAX_LABEL_PAGES, MAX_LABELS,
    MAX_REACTION_PAGES, PAGE_LIMIT, StoredClipped, activity, parse_value, reaction_counts, text,
};
use crate::error::{CoreError, Result};
use crate::issues::host::{tracker_origin_override, validate_host};
use crate::issues::query::AssigneeFilter;
use orbyn_contracts::{IssueActivity, IssueCounts, IssueReactionCount};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, StatusCode, Url, redirect};
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::time::Duration;
use zeroize::Zeroizing;

pub(super) const TIMEOUT: Duration = Duration::from_secs(10);
/// The most one answer may hold. A longer one is refused, not cut.
pub(super) const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;
const ACTIVITY_PAGES: u32 = 4;
pub(crate) struct Forgejo {
    /// `https://host[/prefix]`, validated, no trailing slash.
    pub(super) host: String,
    token: Zeroizing<String>,
    client: Client,
    timeout: Duration,
}

impl std::fmt::Debug for Forgejo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Forgejo")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

/// The header Forgejo reads a personal or OAuth2 token from; the value carries the literal `token ` prefix.
pub(super) fn token_header() -> HeaderName {
    HeaderName::from_static("authorization")
}

pub(super) fn unavailable() -> CoreError {
    CoreError::TrackerUnavailable("Forgejo did not answer.".into())
}

pub(super) fn unreadable() -> CoreError {
    CoreError::TrackerUnavailable("Forgejo answered something unreadable.".into())
}

pub(super) fn too_big() -> CoreError {
    CoreError::TrackerUnavailable("Forgejo answered more than we read.".into())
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

impl Forgejo {
    /// A reader of one connection. A host that is not `https://` is refused here, before any request. A debug build may instead send every request to the loopback origin in `ORBYN_E2E_TRACKER_ORIGIN_<KIND>`.
    pub(crate) fn new(host: &str, token: Zeroizing<String>) -> Result<Self> {
        if let Some(origin) = tracker_origin_override("forgejo") {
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
        let mut token =
            HeaderValue::from_str(&format!("token {}", self.token.as_str())).map_err(|_| {
                CoreError::TrackerNotConnected(
                    "The saved Forgejo token cannot be used. Connect again with a new one.".into(),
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

    /// One `PATCH` of the issue's own fields, the person's text in the body's field values and never in the address.
    /// The answer is not read here: the caller reads the issue back for the shape a detail read has.
    pub(super) async fn patch_issue(
        &self,
        owner: &str,
        repo: &str,
        key: &str,
        payload: &Value,
    ) -> Result<()> {
        let path = format!("/api/v1/repos/{owner}/{repo}/issues/{key}");
        self.send(Method::PATCH, &path, &[], Some(payload), "issue")
            .await?;
        Ok(())
    }

    /// One `PUT` of the issue's whole label set. Forgejo writes labels by id, so the names are resolved first.
    pub(super) async fn replace_labels(
        &self,
        owner: &str,
        repo: &str,
        key: &str,
        labels: &[u64],
    ) -> Result<()> {
        let path = format!("/api/v1/repos/{owner}/{repo}/issues/{key}/labels");
        self.send(
            Method::PUT,
            &path,
            &[],
            Some(&json!({ "labels": labels })),
            "issue",
        )
        .await?;
        Ok(())
    }

    /// The tracker's totals, before any filter, from `X-Total-Count` on one open and one closed read.
    /// Best effort: no answer means no totals, never a failed list.
    pub(super) async fn counts(&self, path: &str) -> Option<IssueCounts> {
        let (open, closed) = tokio::join!(self.count(path, "open"), self.count(path, "closed"));
        Some(IssueCounts {
            open: open.ok()?,
            closed: closed.ok()?,
        })
    }

    pub(super) async fn count(&self, path: &str, state: &str) -> Result<u32> {
        let got = self
            .fetch(
                path,
                &[
                    ("type", "issues".to_owned()),
                    ("state", state.to_owned()),
                    ("limit", "1".to_owned()),
                ],
                "repository",
            )
            .await?;
        let total = got
            .headers
            .get("x-total-count")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .ok_or_else(unreadable)?;
        Ok(u32::try_from(total).unwrap_or(u32::MAX))
    }

    /// The login the saved token belongs to, for the `me` assignee filter.
    pub(super) async fn signed_in_login(&self) -> Result<String> {
        let got = self.fetch("/api/v1/user", &[], "user").await?;
        let value = parse_value(&got.body)?;
        value
            .get("login")
            .and_then(Value::as_str)
            .filter(|login| !login.is_empty())
            .map(str::to_owned)
            .ok_or_else(unreadable)
    }

    /// The `assigned_by` parameter for a filter. Forgejo's issue list has no way to ask for no assignee.
    pub(super) async fn assignee_param(&self, filter: &AssigneeFilter) -> Result<Option<String>> {
        match filter {
            AssigneeFilter::Any => Ok(None),
            AssigneeFilter::Login(login) => Ok(Some(login.clone())),
            AssigneeFilter::Me => Ok(Some(self.signed_in_login().await?)),
            AssigneeFilter::NoOne => Err(CoreError::Invalid(
                "Forgejo cannot filter for unassigned issues.".into(),
            )),
        }
    }

    /// The sets of the issue Forgejo holds that are longer than one read returns, which is what makes every copy of it
    /// the app can hold the cut form (docs/issues.md, "Forgejo as built"). A detail read carries the body but not these
    /// answers, so a write that would replace the body, the labels or the assignees reads the stored issue first.
    pub(super) async fn stored_clipped(
        &self,
        owner: &str,
        repo: &str,
        key: &str,
    ) -> Result<StoredClipped> {
        let path = format!("/api/v1/repos/{owner}/{repo}/issues/{key}");
        let got = self.fetch(&path, &[], "issue").await?;
        let value = parse_value(&got.body)?;
        let count = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        };
        Ok(StoredClipped {
            body: text(&value, "body").len() > MAX_BODY_BYTES,
            labels: count("labels") > MAX_LABELS,
            assignees: count("assignees") > MAX_ASSIGNEES,
        })
    }

    /// The ids of these label names in the repository: Forgejo writes labels by id, so a name the repository does
    /// not carry refuses the write rather than being dropped.
    pub(super) async fn label_ids(
        &self,
        owner: &str,
        repo: &str,
        names: &[String],
    ) -> Result<Vec<u64>> {
        let mut found: Vec<(String, u64)> = Vec::new();
        for page in 1..=MAX_LABEL_PAGES {
            if names
                .iter()
                .all(|name| found.iter().any(|(seen, _)| seen == name))
            {
                break;
            }
            let got = self
                .fetch(
                    &format!("/api/v1/repos/{owner}/{repo}/labels"),
                    &[
                        ("page", page.to_string()),
                        ("limit", LABEL_PAGE.to_string()),
                    ],
                    "repository",
                )
                .await?;
            let value = parse_value(&got.body)?;
            let rows = value.as_array().ok_or_else(unreadable)?;
            for row in rows {
                if let (Some(name), Some(id)) = (
                    row.get("name").and_then(Value::as_str),
                    row.get("id").and_then(Value::as_u64),
                ) && names.iter().any(|wanted| wanted == name)
                    && !found.iter().any(|(seen, _)| seen == name)
                {
                    found.push((name.to_owned(), id));
                }
            }
            if rows.len() < LABEL_PAGE {
                break;
            }
        }
        names
            .iter()
            .map(|name| {
                found
                    .iter()
                    .find(|(seen, _)| seen == name)
                    .map(|(_, id)| *id)
                    .ok_or_else(|| {
                        CoreError::Invalid("Forgejo has no label by one of the names given.".into())
                    })
            })
            .collect()
    }

    pub(super) async fn issue_comments(&self, issue_path: &str) -> Result<Vec<Value>> {
        let got = self
            .fetch(&format!("{issue_path}/comments"), &[], "issue")
            .await?;
        match parse_value(&got.body)? {
            Value::Array(rows) => Ok(rows),
            _ => Err(unreadable()),
        }
    }

    /// Every reaction row the tracker reports for one reactions path, up to two pages of 50: both the counts and the
    /// reader's own-reaction lookup are read from those pages.
    /// The rows and whether they are the whole list: a full last page may have more behind it.
    pub(super) async fn reaction_rows(&self, path: &str) -> Result<(Vec<Value>, bool)> {
        let mut rows: Vec<Value> = Vec::new();
        for page in 1..=MAX_REACTION_PAGES {
            let got = self
                .fetch(
                    path,
                    &[("page", page.to_string()), ("limit", "50".to_owned())],
                    "issue",
                )
                .await?;
            let page_rows = match parse_value(&got.body)? {
                // Forgejo 17 serializes an empty reaction list as null, including after a delete.
                Value::Null => Vec::new(),
                Value::Array(rows) => rows,
                _ => return Err(unreadable()),
            };
            if page_rows.iter().any(|row| {
                ["/content", "/user/login"].iter().any(|field| {
                    row.pointer(field)
                        .and_then(Value::as_str)
                        .is_none_or(|s| s.trim().is_empty())
                })
            }) {
                return Err(unreadable());
            }
            let full = page_rows.len() >= PAGE_LIMIT;
            rows.extend(page_rows);
            if !full {
                return Ok((rows, true));
            }
            if page == MAX_REACTION_PAGES {
                return Ok((rows, false));
            }
        }
        Ok((rows, false))
    }

    /// Whether the reader's own reaction of one content word is on the subject, and whether the rows read are the
    /// whole list. Both directions look it up first, so a repeated add or a removal with nothing left answers the same
    /// way twice; a full last page may have more behind it, so a reaction the read did not find is only absent when
    /// the rows are the whole list.
    pub(super) async fn own_reaction(
        &self,
        path: &str,
        word: &str,
        login: &str,
    ) -> Result<(bool, bool)> {
        let (rows, complete) = self.reaction_rows(path).await?;
        let present = rows.iter().any(|row| {
            row.get("content").and_then(Value::as_str) == Some(word)
                && row
                    .pointer("/user/login")
                    .and_then(Value::as_str)
                    .is_some_and(|user| user.eq_ignore_ascii_case(login))
        });
        Ok((present, complete))
    }

    /// One page of the issue timeline: its entries and the total Forgejo says the timeline holds, when it says.
    pub(super) async fn timeline_page(
        &self,
        issue_path: &str,
        page: u32,
    ) -> Option<(Vec<Value>, Option<u64>)> {
        let fetched = self
            .fetch(
                &format!("{issue_path}/timeline"),
                &[
                    ("page", page.to_string()),
                    ("limit", PAGE_LIMIT.to_string()),
                ],
                "issue",
            )
            .await
            .ok()?;
        let Value::Array(rows) = parse_value(&fetched.body).ok()? else {
            return None;
        };
        let total = fetched
            .headers
            .get("x-total-count")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok());
        Some((rows, total))
    }

    /// The issue's close and reopen events from its timeline, oldest first and at most 50 (the newest when more),
    /// best effort: a timeline Forgejo will not answer or answers unreadably leaves the issue shown with no event known
    /// (docs/issues.md). Forgejo lists the whole timeline (comments and all) oldest first, and an admin can cap a page
    /// below the 50 asked for, so a short page is not the end. With `X-Total-Count` the page size is what the first page
    /// held, the pages are counted from it and read from the end, so the newest events are found however long the
    /// timeline is (a total no larger than the first page is not trusted); without it the pages are read forward until one is empty, and a timeline longer than
    /// [`ACTIVITY_PAGES`] pages is then unknown rather than shown without its end.
    pub(super) async fn timeline(&self, issue_path: &str) -> Vec<IssueActivity> {
        let Some((first, total)) = self.timeline_page(issue_path, 1).await else {
            return Vec::new();
        };
        let mut newest_first: Vec<Vec<IssueActivity>> = Vec::new();
        match total {
            // A total no larger than the page read says nothing: some releases set `X-Total-Count` to the length of the
            // page returned, so it counts only when it exceeds that page and the pages can be counted from it.
            Some(total) if !first.is_empty() && total > first.len() as u64 => {
                let size = first.len() as u64;
                let pages = u32::try_from(total.div_ceil(size))
                    .unwrap_or(u32::MAX)
                    .max(1);
                let mut kept = 0usize;
                let mut page = pages;
                let mut read = 0;
                while page > 1 && kept < MAX_ACTIVITY && read < ACTIVITY_PAGES {
                    let Some((rows, _)) = self.timeline_page(issue_path, page).await else {
                        return Vec::new();
                    };
                    let events = activity(&rows);
                    kept += events.len();
                    newest_first.push(events);
                    page -= 1;
                    read += 1;
                }
                // The first page is the oldest one: it counts only when the pages above it did not fill the cap.
                if page == 1 && kept < MAX_ACTIVITY {
                    newest_first.push(activity(&first));
                } else if page > 1 && kept < MAX_ACTIVITY {
                    // The page budget ran out before the start with fewer than the cap found: a tail is not the
                    // newest 50, so the activity is unknown rather than partial.
                    return Vec::new();
                }
            }
            _ => {
                let mut events = activity(&first);
                let mut full = !first.is_empty();
                let mut page = 2;
                while full && page <= ACTIVITY_PAGES {
                    let Some((rows, _)) = self.timeline_page(issue_path, page).await else {
                        return Vec::new();
                    };
                    full = !rows.is_empty();
                    events.extend(activity(&rows));
                    page += 1;
                }
                // Every page read held something: more may follow, so the end of the timeline is unknown.
                if full {
                    return Vec::new();
                }
                newest_first.push(events);
                newest_first.reverse();
            }
        }
        let mut events: Vec<IssueActivity> = newest_first.into_iter().rev().flatten().collect();
        let skip = events.len().saturating_sub(MAX_ACTIVITY);
        events.split_off(skip)
    }

    /// The issue's reactions as Forgejo reports them, each under its own content word. `None` when the read fails:
    /// the reaction is already written, so its answer is the issue without counts rather than an error.
    pub(super) async fn issue_reactions(
        &self,
        owner: &str,
        repo: &str,
        key: &str,
    ) -> Option<Vec<IssueReactionCount>> {
        let path = format!("/api/v1/repos/{owner}/{repo}/issues/{key}/reactions");
        let (rows, complete) = self.reaction_rows(&path).await.ok()?;
        // A full last page may have more behind it: the answer is no counts, never a partial list presented as the
        // totals.
        complete.then(|| reaction_counts(&rows))?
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
            "Forgejo did not accept the saved token. Connect again with a new one.".into(),
        ),
        403 => CoreError::TrackerForbidden("Forgejo refused access to this repository.".into()),
        404 => CoreError::NotFound(what.to_owned()),
        429 => CoreError::TrackerRateLimited(format!(
            "Forgejo asked us to slow down. Try again {}.",
            wait_words(retry_after(headers))
        )),
        _ => unavailable(),
    }
}

/// Seconds to wait, from `Retry-After`. Anything else is unknown.
pub(super) fn retry_after(headers: &HeaderMap) -> Option<u64> {
    headers
        .get("retry-after")?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
}

pub(super) fn wait_words(seconds: Option<u64>) -> String {
    match seconds.map(|s| s.min(24 * 60 * 60)) {
        None => "in a minute".to_owned(),
        Some(0 | 1) => "in a second".to_owned(),
        Some(s) if s < 120 => format!("in {s} seconds"),
        Some(s) => format!("in {} minutes", s.div_ceil(60)),
    }
}
