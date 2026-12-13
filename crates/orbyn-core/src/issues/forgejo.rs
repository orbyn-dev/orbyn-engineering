//! Forgejo issues through REST API v1 (docs/issues.md, "Forgejo as built"). The token comes from the keychain,
//! goes only in the `Authorization: token ...` header of a request to the connection's own https host, and is
//! never logged or put in an error. Everything the tracker returns is untrusted text: it is cut to the limits
//! below, never parsed for instructions, and an error is always the service's own sentence, never the tracker's
//! reply.
//!
//! Forgejo 17.0.3 returns JSON null for an empty reaction list. Pagination headers, `sort=recentupdate`,
//! the comments endpoint (Forgejo 17's API reference lists no page or limit for it, so the answer holds every
//! comment) and the `assigned_by` filter come from the API as understood; a version or an instance behind a proxy
//! may differ.

use super::frame::cut;
use super::host::{tracker_origin_override, validate_host};
use super::query::{AssigneeFilter, IssueQuery, IssueSort, StateFilter};
use super::template::{
    MAX_TEMPLATE_NAME_CHARS, decoded, escaped_path, markdown_template, template_file,
};
use super::{
    IssueEdit, IssueSource, MAX_SCOPE_BYTES, MAX_TEMPLATE_BODY_BYTES, MAX_TEMPLATES, NewIssue,
    ScopeList,
};
use crate::error::{CoreError, Result};
use async_trait::async_trait;
use orbyn_contracts::{
    IssueActivity, IssueActivityKind, IssueActor, IssueAssigneeCandidate, IssueCandidateLabel,
    IssueCandidates, IssueCloseReason, IssueComment, IssueCounts, IssueDetail, IssueLabel,
    IssueReaction, IssueReactionCount, IssueState, IssueStateCategory, IssueSummary, IssueTemplate,
    TrackerKind,
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, StatusCode, Url, redirect};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use std::time::Duration;
use zeroize::Zeroizing;

const TIMEOUT: Duration = Duration::from_secs(10);
/// The most one answer may hold. A longer one is refused, not cut.
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;
const MAX_PAGE: u32 = 1000;
/// Forgejo's own default and maximum page size.
const PAGE_LIMIT: usize = 50;
const MAX_TITLE: usize = 256;
const MAX_LABEL: usize = 200;
const MAX_LOGIN: usize = 100;
const MAX_URL: usize = 2048;
const MAX_LABELS: usize = 100;
const MAX_ASSIGNEES: usize = 50;
/// The issue body kept (the same as a body the person may write, docs/issues.md). Comments keep the draft's 16 KiB.
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_COMMENTS: usize = 50;
/// Labels are resolved by name against the repository's own, a page at a time.
const LABEL_PAGE: usize = 50;
const MAX_LABEL_PAGES: u32 = 5;
const MAX_REACTION_PAGES: u32 = 2;
/// The folders a repository keeps its issue templates in, in the order Forgejo itself looks: the new `.forgejo`
/// custom folder first, then `.gitea`, `.github` and `docs`, each under either spelling of the folder name it documents
/// (docs/issues.md, "As built (#1548)"). The first one that exists, which is the first whose listing answers, is the
/// one read: the list and the per-id read both resolve the folder here, so they answer the same folder.
const TEMPLATE_FOLDERS: [&str; 8] = [
    ".forgejo/ISSUE_TEMPLATE",
    ".forgejo/issue_template",
    ".gitea/ISSUE_TEMPLATE",
    ".gitea/issue_template",
    ".github/ISSUE_TEMPLATE",
    ".github/issue_template",
    "docs/ISSUE_TEMPLATE",
    "docs/issue_template",
];
/// The most labels and the most people one candidates read answers (docs/issues.md, "Issue writes and list
/// controls"); the route caps the answer again, so a reader cannot exceed it.
const MAX_CANDIDATES: usize = 200;
/// Forgejo's own maximum page size, and the pages one candidates read takes (four cover the 200).
const CANDIDATE_PAGE: usize = PAGE_LIMIT;
const CANDIDATE_PAGES: u32 = 4;
/// A label colour is a short hex word; anything longer is the tracker's text and is cut like the rest.
const MAX_COLOR: usize = 32;
/// The one sentence a write built from a partly read Forgejo issue is refused with, whatever set lies past the cut
/// (docs/issues.md, "Forgejo as built"): a body, a label set and an assignee set are refused the same way.
const CLIPPED_READ_REFUSAL: &str = "This Forgejo issue is longer than one read, so Orbyn only has part of it: writing it back would drop the rest. Change it in Forgejo.";

pub(crate) struct Forgejo {
    /// `https://host[/prefix]`, validated, no trailing slash.
    host: String,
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
fn token_header() -> HeaderName {
    HeaderName::from_static("authorization")
}

fn unavailable() -> CoreError {
    CoreError::TrackerUnavailable("Forgejo did not answer.".into())
}

fn unreadable() -> CoreError {
    CoreError::TrackerUnavailable("Forgejo answered something unreadable.".into())
}

fn too_big() -> CoreError {
    CoreError::TrackerUnavailable("Forgejo answered more than we read.".into())
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

/// No proxy, no referer and no redirect to another origin: the token header would follow it.
fn build_client(https_only: bool) -> Result<Client> {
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

fn shared_client() -> Result<Client> {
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
    async fn fetch(&self, path: &str, query: &[(&str, String)], what: &str) -> Result<Fetched> {
        self.send(Method::GET, path, query, None, what).await
    }

    /// One request of the API, read or write. The token, host, redirect, timeout and size rules are the read's; a
    /// JSON body travels in the body, never in the address, and never as an argument.
    async fn send(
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
    async fn patch_issue(&self, owner: &str, repo: &str, key: &str, payload: &Value) -> Result<()> {
        let path = format!("/api/v1/repos/{owner}/{repo}/issues/{key}");
        self.send(Method::PATCH, &path, &[], Some(payload), "issue")
            .await?;
        Ok(())
    }

    /// One `PUT` of the issue's whole label set. Forgejo writes labels by id, so the names are resolved first.
    async fn replace_labels(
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
    async fn counts(&self, path: &str) -> Option<IssueCounts> {
        let (open, closed) = tokio::join!(self.count(path, "open"), self.count(path, "closed"));
        Some(IssueCounts {
            open: open.ok()?,
            closed: closed.ok()?,
        })
    }

    async fn count(&self, path: &str, state: &str) -> Result<u32> {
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
    async fn signed_in_login(&self) -> Result<String> {
        let got = self.fetch("/api/v1/user", &[], "user").await?;
        let value = parse(&got.body)?;
        value
            .get("login")
            .and_then(Value::as_str)
            .filter(|login| !login.is_empty())
            .map(str::to_owned)
            .ok_or_else(unreadable)
    }

    /// The `assigned_by` parameter for a filter. Forgejo's issue list has no way to ask for no assignee.
    async fn assignee_param(&self, filter: &AssigneeFilter) -> Result<Option<String>> {
        match filter {
            AssigneeFilter::Any => Ok(None),
            AssigneeFilter::Login(login) => Ok(Some(login.clone())),
            AssigneeFilter::Me => Ok(Some(self.signed_in_login().await?)),
            AssigneeFilter::NoOne => Err(CoreError::Invalid(
                "Forgejo cannot filter for unassigned issues.".into(),
            )),
        }
    }

    /// One folder's contents listing, or `None` when the repository has no such folder (docs/issues.md, "As built
    /// (#1548)"). A `404` for a folder the repository does not have is no folder, and neither is anything else at
    /// that path: a file named `ISSUE_TEMPLATE` holds no templates. Any other refusal is the read's own.
    async fn folder_listing(
        &self,
        owner: &str,
        repo: &str,
        folder: &str,
    ) -> Result<Option<Vec<Value>>> {
        let path = format!(
            "/api/v1/repos/{owner}/{repo}/contents/{}",
            escaped_path(folder)
        );
        match self.fetch(&path, &[], "templates").await {
            Ok(listed) => Ok(match parse(&listed.body)? {
                Value::Array(entries) => Some(entries),
                _ => None,
            }),
            Err(CoreError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The one folder a repository's issue templates are read from, with its listing: the first of
    /// [`TEMPLATE_FOLDERS`] that exists, which is the first whose listing answers, in Forgejo's own order
    /// (docs/issues.md, "As built (#1548)").
    ///
    /// Both reads of these templates resolve the folder here, so they can only answer the same folder: the list
    /// offers the markdown files this folder holds, and the per-id read answers no id it does not hold.
    async fn template_folder(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<Option<(&'static str, Vec<Value>)>> {
        for folder in TEMPLATE_FOLDERS {
            if let Some(entries) = self.folder_listing(owner, repo, folder).await? {
                return Ok(Some((folder, entries)));
            }
        }
        Ok(None)
    }

    /// The sets of the issue Forgejo holds that are longer than one read returns, which is what makes every copy of it
    /// the app can hold the cut form (docs/issues.md, "Forgejo as built"). A detail read carries the body but not these
    /// answers, so a write that would replace the body, the labels or the assignees reads the stored issue first.
    async fn stored_clipped(&self, owner: &str, repo: &str, key: &str) -> Result<StoredClipped> {
        let path = format!("/api/v1/repos/{owner}/{repo}/issues/{key}");
        let got = self.fetch(&path, &[], "issue").await?;
        let value = parse(&got.body)?;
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
    async fn label_ids(&self, owner: &str, repo: &str, names: &[String]) -> Result<Vec<u64>> {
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
            let value = parse(&got.body)?;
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

    async fn issue_comments(&self, issue_path: &str) -> Result<Vec<Value>> {
        let got = self
            .fetch(&format!("{issue_path}/comments"), &[], "issue")
            .await?;
        match parse(&got.body)? {
            Value::Array(rows) => Ok(rows),
            _ => Err(unreadable()),
        }
    }

    /// Every reaction row the tracker reports for one reactions path, up to two pages of 50: both the counts and the
    /// reader's own-reaction lookup are read from those pages.
    /// The rows and whether they are the whole list: a full last page may have more behind it.
    async fn reaction_rows(&self, path: &str) -> Result<(Vec<Value>, bool)> {
        let mut rows: Vec<Value> = Vec::new();
        for page in 1..=MAX_REACTION_PAGES {
            let got = self
                .fetch(
                    path,
                    &[("page", page.to_string()), ("limit", "50".to_owned())],
                    "issue",
                )
                .await?;
            let page_rows = match parse(&got.body)? {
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
    async fn own_reaction(&self, path: &str, word: &str, login: &str) -> Result<(bool, bool)> {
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
    async fn timeline_page(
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
        let Value::Array(rows) = parse(&fetched.body).ok()? else {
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
    async fn timeline(&self, issue_path: &str) -> Vec<IssueActivity> {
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
    async fn issue_reactions(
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

struct Fetched {
    headers: HeaderMap,
    body: Vec<u8>,
}

/// A failed status in the service's own words. The tracker's body is never passed on.
fn failure(status: StatusCode, headers: &HeaderMap, what: &str) -> CoreError {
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
fn retry_after(headers: &HeaderMap) -> Option<u64> {
    headers
        .get("retry-after")?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
}

fn wait_words(seconds: Option<u64>) -> String {
    match seconds.map(|s| s.min(24 * 60 * 60)) {
        None => "in a minute".to_owned(),
        Some(0 | 1) => "in a second".to_owned(),
        Some(s) if s < 120 => format!("in {s} seconds"),
        Some(s) => format!("in {} minutes", s.div_ceil(60)),
    }
}

/// One owner or repository name: plain enough that a request cannot be steered with it.
fn segment_ok(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.starts_with(['-', '.'])
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The `owner` and `repo` path segments of a scope. Forgejo has no subgroups, so it is exactly two segments,
/// and each is validated to plain characters, so nothing needs percent-encoding.
fn repository(scope: &str) -> Result<(String, String)> {
    let segments: Vec<&str> = scope.split('/').collect();
    if scope.len() <= MAX_SCOPE_BYTES
        && segments.len() == 2
        && segments.iter().all(|s| segment_ok(s))
    {
        Ok((segments[0].to_owned(), segments[1].to_owned()))
    } else {
        Err(CoreError::Invalid("A Forgejo scope is owner/repo.".into()))
    }
}

fn key_ok(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 9 || !key.chars().all(|c| c.is_ascii_digit()) {
        return Err(CoreError::Invalid(
            "A Forgejo issue key is a number.".into(),
        ));
    }
    Ok(())
}

/// The `owner/repo` of a Forgejo project from a git remote, when the remote is on the connection's host
/// (docs/issues.md, "Scope"). `host` is the stored connection host. The user name, port and a `.git` ending are
/// dropped, and Forgejo has no subgroups: only exactly two path segments name a repository. A remote of any
/// other host, or a path that names no repository, is `None`.
pub(crate) fn forgejo_path_of_remote(url: &str, host: &str) -> Option<String> {
    let wanted = host.trim().strip_prefix("https://")?;
    let (wanted_authority, wanted_prefix) = wanted.split_once('/').unwrap_or((wanted, ""));
    let wanted_name = wanted_authority
        .rsplit_once(':')
        .map_or(wanted_authority, |(name, _)| name);
    if wanted_name.is_empty() {
        return None;
    }
    let url = url.trim();
    let (authority, path, prefixed) = if let Some(rest) = url
        .strip_prefix("https://")
        .map(|r| (r, true))
        .or_else(|| url.strip_prefix("ssh://").map(|r| (r, false)))
    {
        let (authority, path) = rest.0.split_once('/')?;
        (authority, path, rest.1)
    } else if url.contains("://") {
        return None;
    } else {
        let (authority, path) = url.split_once(':')?;
        (authority, path, false)
    };
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let name = authority.rsplit_once(':').map_or(authority, |(h, _)| h);
    if !name.eq_ignore_ascii_case(wanted_name) {
        return None;
    }
    let mut path = path.trim_matches('/');
    if prefixed && !wanted_prefix.is_empty() {
        path = path
            .strip_prefix(wanted_prefix.trim_matches('/'))?
            .strip_prefix('/')?;
    }
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    if repo.contains('/') || !segment_ok(owner) || !segment_ok(repo) {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

/// What binds a cursor to its scope and filters: a cursor made for other ones does not verify.
fn cursor_tag(scope: &str, query: &IssueQuery, page: u32) -> String {
    let state = match query.state {
        StateFilter::Open => "open",
        StateFilter::Closed => "closed",
        StateFilter::All => "all",
    };
    let labels = query.labels.join("\u{1f}");
    let assignee = format!("{:?}", query.assignee);
    let limit = query.limit.to_string();
    let page = page.to_string();
    // The order is part of the filter: a cursor issued for one order is not accepted for another.
    let sort = format!("{:?}", query.sort);
    let parts: [&str; 9] = [
        "forgejo-cursor",
        scope,
        state,
        &labels,
        &assignee,
        &query.text,
        &sort,
        &limit,
        &page,
    ];
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hash.finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn cursor_for(scope: &str, query: &IssueQuery, page: u32) -> String {
    format!("{page}.{}", cursor_tag(scope, query, page))
}

/// The page this listing asks for: the first, or the one its cursor names. A cursor that was not issued for
/// this scope and these filters is refused.
fn page_of(scope: &str, query: &IssueQuery) -> Result<u32> {
    let Some(cursor) = query.cursors.get(&format!("forgejo {scope}")) else {
        return Ok(1);
    };
    let refused = || {
        CoreError::Invalid("That page cursor was not issued for this repository and filter.".into())
    };
    let (page, tag) = cursor.split_once('.').ok_or_else(refused)?;
    let page: u32 = page.parse().map_err(|_| refused())?;
    if !(2..=MAX_PAGE).contains(&page) || tag != cursor_tag(scope, query, page) {
        return Err(refused());
    }
    Ok(page)
}

/// Where one `Link` entry's parameters end: the first comma outside a quoted string.
fn entry_end(params: &str) -> usize {
    let mut in_quotes = false;
    for (index, ch) in params.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => return index,
            _ => {}
        }
    }
    params.len()
}

/// The `<url>; rel="..."` entries of one `Link` header, read independently. A comma inside a URL stays in that
/// entry, and a malformed entry is skipped rather than swallowing a later one.
fn link_entries(text: &str) -> Vec<(&str, &str)> {
    let mut entries = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let close = after.find('>');
        // A second `<` before the `>` means this URL never closed: skip to that later entry.
        if let Some(another) = after.find('<')
            && close.is_none_or(|close| another < close)
        {
            rest = &after[another..];
            continue;
        }
        let Some(close) = close else {
            break;
        };
        let url = &after[..close];
        let tail = &after[close + 1..];
        let end = entry_end(tail);
        entries.push((url, &tail[..end]));
        if end == tail.len() {
            break;
        }
        rest = &tail[end + 1..];
    }
    entries
}

/// The page `Link` names as next, when Forgejo sent one. Only the integer `page` query of that entry is used.
fn next_page_from_link(headers: &HeaderMap) -> Option<u32> {
    for header in headers.get_all("link").iter() {
        let Ok(text) = header.to_str() else {
            continue;
        };
        for (target, params) in link_entries(text) {
            let is_next = params.split(';').any(|param| {
                let (name, value) = param.trim().split_once('=').unwrap_or((param.trim(), ""));
                name.trim().eq_ignore_ascii_case("rel")
                    && value
                        .trim()
                        .trim_matches('"')
                        .split_whitespace()
                        .any(|rel| rel.eq_ignore_ascii_case("next"))
            });
            if !is_next {
                continue;
            }
            let Ok(url) = Url::parse(target) else {
                continue;
            };
            if let Some(page) = url
                .query_pairs()
                .find(|(key, _)| key == "page")
                .and_then(|(_, page)| page.parse::<u32>().ok())
            {
                return Some(page);
            }
        }
    }
    None
}

fn clip(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// One markdown issue template from one contents answer: its file name as both its id and its fallback name, plus the
/// front matter's `name`, `about` and `labels` when the file carries them. `None` when the answer is not a base64 body
/// this reader can carry, so the list keeps the templates it can read rather than failing on the one it cannot.
fn read_template(name: &str, file: &Value) -> Option<IssueTemplate> {
    if file.get("encoding").and_then(Value::as_str) != Some("base64") {
        return None;
    }
    let bytes = decoded(file.get("content").and_then(Value::as_str)?)?;
    let text = String::from_utf8_lossy(&bytes);
    let (header, body) = markdown_template(&text);
    Some(IssueTemplate {
        // The template's id is its file name: it is what a create names, and the same file answers the same id on
        // every read.
        id: name.to_owned(),
        name: header
            .name
            .unwrap_or_else(|| name.chars().take(MAX_TEMPLATE_NAME_CHARS).collect()),
        description: header.about,
        body: cut(body, MAX_TEMPLATE_BODY_BYTES).to_owned(),
        labels: header.labels,
    })
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn actor(value: &Value) -> Option<IssueActor> {
    value
        .get("login")
        .and_then(Value::as_str)
        .filter(|login| !login.is_empty())
        .map(|login| IssueActor {
            login: clip(login, MAX_LOGIN),
        })
}

/// The state a Forgejo issue is in, in Forgejo's own words. Forgejo has one closed state and keeps no reason for it,
/// so a closed issue and the closed state its detail offers are the same name.
fn named_state(closed: bool) -> IssueState {
    IssueState {
        category: if closed {
            IssueStateCategory::Closed
        } else {
            IssueStateCategory::Open
        },
        name: if closed { "Closed" } else { "Open" }.to_owned(),
        close_reason: None,
    }
}

/// The states a Forgejo issue can move to (docs/issues.md, "Issue writes and list controls"): the two names a read
/// reports, so the state a closed issue shows is the one the detail offered.
fn forgejo_states() -> Vec<IssueState> {
    vec![named_state(false), named_state(true)]
}

/// Whether this state name closes the issue. A name Forgejo does not offer is refused rather than guessed at.
fn closing(state: &str) -> Result<bool> {
    match state {
        "Open" => Ok(false),
        "Closed" => Ok(true),
        _ => Err(CoreError::Invalid(
            "That state is not one Forgejo offers.".into(),
        )),
    }
}

/// One page of a candidates read, at Forgejo's own page size.
fn candidate_page(page: u32) -> [(&'static str, String); 2] {
    [
        ("page", page.to_string()),
        ("limit", CANDIDATE_PAGE.to_string()),
    ]
}

/// The assignee logins an edit sends: Forgejo addresses a person by login, so a candidate id is its login and a
/// value that is not a plain login is refused rather than sent.
fn assignee_logins(assignees: &[String]) -> Result<Vec<String>> {
    assignees
        .iter()
        .map(|login| {
            if login.len() > MAX_LOGIN || !segment_ok(login) {
                return Err(CoreError::Invalid(
                    "A Forgejo assignee is a candidate login.".into(),
                ));
            }
            Ok(login.clone())
        })
        .collect()
}

/// The sets of a stored issue that one read returns only in part, so a write that replaces one of them would drop what
/// lies past the cut.
#[derive(Default)]
struct StoredClipped {
    /// The body is longer than [`MAX_BODY_BYTES`].
    body: bool,
    /// The issue carries more than [`MAX_LABELS`] labels.
    labels: bool,
    /// The issue carries more than [`MAX_ASSIGNEES`] assignees.
    assignees: bool,
}

fn summary(host: &str, scope: &str, value: &Value) -> Option<IssueSummary> {
    // `type=issues` asks Forgejo to leave pull requests out, and a row that carries one anyway is not an issue.
    if value
        .get("pull_request")
        .is_some_and(|pull| !pull.is_null())
    {
        return None;
    }
    let number = value.get("number").and_then(Value::as_u64)?;
    let closed = text(value, "state").eq_ignore_ascii_case("closed");
    let own_url = format!("{host}/{scope}/issues/{number}");
    let web_url = text(value, "html_url");
    // An address the tracker gives is used only when it stays on the connection's host.
    let url = if web_url.len() <= MAX_URL && web_url.starts_with(&format!("{host}/")) {
        web_url
    } else {
        own_url
    };
    Some(IssueSummary {
        tracker: TrackerKind::Forgejo,
        scope: scope.to_owned(),
        key: number.to_string(),
        display_key: format!("#{number}"),
        title: clip(&text(value, "title"), MAX_TITLE),
        url,
        author: value.get("user").and_then(actor),
        state: named_state(closed),
        created_at: text(value, "created_at"),
        updated_at: text(value, "updated_at"),
        closed_at: Some(text(value, "closed_at")).filter(|t| !t.is_empty()),
        assignees: value
            .get("assignees")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(actor).take(MAX_ASSIGNEES).collect())
            .unwrap_or_default(),
        labels: value
            .get("labels")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|label| label.get("name").and_then(Value::as_str))
                    .take(MAX_LABELS)
                    .map(|name| IssueLabel {
                        name: clip(name, MAX_LABEL),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        comment_count: value
            .get("comments")
            .and_then(Value::as_u64)
            .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX)),
    })
}

/// How many events one issue read keeps (docs/issues.md); a hostile answer is cut here again.
const MAX_ACTIVITY: usize = 50;
/// The most timeline pages one read takes beyond the first. Forgejo lists the whole timeline (comments and all)
/// oldest first with no way to ask for the newest, so a timeline whose length it does not state is read forward up to
/// these pages, and one that states it is read from its end.
const ACTIVITY_PAGES: u32 = 4;

/// The state changes in one `timeline` answer: a close and a reopen, as Forgejo's own timeline dates them, in the
/// order the answer lists them. Every other entry (comments, labels, references, commits) and an entry nothing dates
/// is not shown. Forgejo keeps no reason for a close, so none is carried.
fn activity(entries: &[Value]) -> Vec<IssueActivity> {
    entries
        .iter()
        .filter_map(|entry| {
            let kind = match entry.get("type").and_then(Value::as_str) {
                Some("close") => IssueActivityKind::Closed,
                Some("reopen") => IssueActivityKind::Reopened,
                _ => return None,
            };
            let at = text(entry, "created_at");
            if at.is_empty() {
                return None;
            }
            Some(IssueActivity {
                kind,
                actor: entry.get("user").and_then(actor),
                at,
                close_reason: None,
            })
        })
        .collect()
}

/// The people's comments from this answer, oldest first as Forgejo returns them.
fn comments_from(rows: &[Value]) -> Vec<IssueComment> {
    rows.iter()
        .take(MAX_COMMENTS)
        .map(|comment| IssueComment {
            id: comment
                .get("id")
                .and_then(Value::as_u64)
                .map(|id| id.to_string())
                .unwrap_or_default(),
            author: comment.get("user").and_then(actor),
            body: cut(&text(comment, "body"), super::frame::MAX_BODY_BYTES).to_owned(),
            created_at: text(comment, "created_at"),
        })
        .collect()
}

fn parse(body: &[u8]) -> Result<Value> {
    serde_json::from_slice(body).map_err(|_| unreadable())
}

/// Forgejo's own content word for one reaction, sent as `content` and returned as the reaction's word.
fn content_word(reaction: IssueReaction) -> &'static str {
    match reaction {
        IssueReaction::ThumbsUp => "+1",
        IssueReaction::ThumbsDown => "-1",
        IssueReaction::Laugh => "laugh",
        IssueReaction::Hooray => "hooray",
        IssueReaction::Confused => "confused",
        IssueReaction::Heart => "heart",
        IssueReaction::Rocket => "rocket",
        IssueReaction::Eyes => "eyes",
    }
}

/// The reactions in these rows, grouped by Forgejo's own content word as counts. Only the people who reacted are
/// listed, so a word with nobody behind it is never reported.
fn reaction_counts(rows: &[Value]) -> Option<Vec<IssueReactionCount>> {
    let mut counts: Vec<IssueReactionCount> = Vec::new();
    for row in rows {
        let Some(word) = row
            .get("content")
            .and_then(Value::as_str)
            .filter(|word| !word.is_empty())
        else {
            continue;
        };
        if let Some(count) = counts.iter_mut().find(|count| count.content == word) {
            count.count = count.count.saturating_add(1);
        } else {
            counts.push(IssueReactionCount {
                content: word.to_owned(),
                count: 1,
            });
        }
    }
    Some(counts)
}

/// A Forgejo comment id: a 64-bit numeric id, up to 19 digits, because that number is what its reaction path
/// takes.
fn comment_id(comment: &str) -> Result<u64> {
    let invalid = || CoreError::Invalid("That comment id is not a Forgejo comment.".into());
    if comment.len() > 19 || !comment.bytes().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    comment.parse::<u64>().map_err(|_| invalid())
}

#[async_trait]
impl IssueSource for Forgejo {
    fn can_write(&self) -> bool {
        true
    }

    fn can_edit(&self) -> bool {
        true
    }

    async fn create(&self, scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
        let (owner, repo) = repository(scope)?;
        let labels = self.label_ids(&owner, &repo, new.labels).await?;
        let payload = json!({
            "title": new.title,
            "body": new.body,
            "labels": labels,
            "assignees": new.assignees,
        });
        let got = self
            .send(
                Method::POST,
                &format!("/api/v1/repos/{owner}/{repo}/issues"),
                &[],
                Some(&payload),
                "repository",
            )
            .await
            .map_err(|error| super::possibly_created("Forgejo", error))?;
        let value = parse(&got.body)?;
        let summary = summary(&self.host, scope, &value)
            .ok_or_else(|| CoreError::NotFound("issue".into()))?;
        // A new issue has no comments: its own reply is the whole answer, so a successful create is never reported
        // as a failure by a second read.
        Ok(IssueDetail {
            summary,
            body: cut(&text(&value, "body"), MAX_BODY_BYTES).to_owned(),
            comments: Vec::new(),
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            activity: Vec::new(),
            reactions: None,
            states: Some(forgejo_states()),
        })
    }

    async fn comment(&self, scope: &str, key: &str, body: &str) -> Result<IssueComment> {
        let (owner, repo) = repository(scope)?;
        key_ok(key)?;
        let got = self
            .send(
                Method::POST,
                &format!("/api/v1/repos/{owner}/{repo}/issues/{key}/comments"),
                &[],
                Some(&json!({ "body": body })),
                "issue",
            )
            .await?;
        let value = parse(&got.body)?;
        Ok(IssueComment {
            id: value
                .get("id")
                .and_then(Value::as_u64)
                .map(|id| id.to_string())
                .ok_or_else(unreadable)?,
            author: value.get("user").and_then(actor),
            body: cut(&text(&value, "body"), MAX_BODY_BYTES).to_owned(),
            created_at: text(&value, "created_at"),
        })
    }

    async fn react(
        &self,
        scope: &str,
        key: &str,
        comment: Option<&str>,
        reaction: IssueReaction,
        on: bool,
    ) -> Result<IssueDetail> {
        let (owner, repo) = repository(scope)?;
        key_ok(key)?;
        let subject = match comment {
            Some(comment) => {
                let id = comment_id(comment)?;
                // Comment reaction URLs omit the issue. Check membership before using that URL.
                let rows = self
                    .issue_comments(&format!("/api/v1/repos/{owner}/{repo}/issues/{key}"))
                    .await?;
                if !rows
                    .iter()
                    .any(|row| row.get("id").and_then(Value::as_u64) == Some(id))
                {
                    return Err(CoreError::NotFound("issue".into()));
                }
                format!("/api/v1/repos/{owner}/{repo}/issues/comments/{id}/reactions")
            }
            None => format!("/api/v1/repos/{owner}/{repo}/issues/{key}/reactions"),
        };
        let word = content_word(reaction);
        // The reader's own reaction is looked up first, so a second add writes nothing and a removal with nothing
        // left writes nothing: both directions answer the same way twice. That holds only as far as the lookup sees,
        // though: a reaction it did not find is absent only when the rows read are the whole list, because a page this
        // reader does not read may still hold it, and neither direction may guess. A repeated add would write a second
        // reaction, and a removal must not answer success while the reader's own reaction could still be there.
        let login = self.signed_in_login().await?;
        let (present, complete) = self.own_reaction(&subject, word, &login).await?;
        if !present && !complete {
            return Err(CoreError::TrackerUnavailable(
                "Forgejo's reaction list is longer than Orbyn reads.".into(),
            ));
        }
        let sent = match (on, present) {
            (true, false) => Some(
                self.send(
                    Method::POST,
                    &subject,
                    &[],
                    Some(&json!({ "content": word })),
                    "issue",
                )
                .await,
            ),
            (false, true) => Some(
                self.send(
                    Method::DELETE,
                    &subject,
                    &[],
                    Some(&json!({ "content": word })),
                    "issue",
                )
                .await,
            ),
            // Already there, or nothing left to take back: nothing is written and the answer is the issue.
            (_, _) => None,
        };
        if let Some(sent) = sent {
            match sent {
                Ok(_) => {}
                // A race between the lookup and the delete leaves nothing to take back.
                Err(CoreError::NotFound(_)) if !on => {}
                Err(error) => return Err(error),
            }
        }
        let mut detail = self.get(scope, key).await?;
        detail.reactions = self.issue_reactions(&owner, &repo, key).await;
        Ok(detail)
    }

    /// The repository's own issue templates (docs/issues.md, "As built (#1548)"): Forgejo has no template endpoint,
    /// so the read is the contents API's listing of its template folder and one body per markdown file. A `.yml` or
    /// `.yaml` issue form is skipped, because its shape needs a YAML reader Orbyn does not carry and a form is not a
    /// body; a repository whose only templates are forms therefore answers none. A repository with no such folder
    /// answers none too, never an error.
    async fn templates(&self, scope: &str) -> Result<Vec<IssueTemplate>> {
        let (owner, repo) = repository(scope)?;
        let Some((folder, entries)) = self.template_folder(&owner, &repo).await? else {
            return Ok(Vec::new());
        };
        // Only a `.md` file is a template this reader can carry: a folder, a submodule, `config.yml` and an issue
        // form (`.yml`/`.yaml`) are not read at all. The 50 places are for templates, so a form, the config or a
        // folder above a markdown file may not take one of them; one read per markdown file keeps the read count
        // bounded.
        //
        // A template's path is its file name in the one folder resolved above, which is the path the per-id read
        // builds from the same name: the list and a create cannot be reading different files.
        let readable = entries.iter().filter_map(|entry| {
            let name = entry.get("name").and_then(Value::as_str)?;
            let file = entry.get("type").and_then(Value::as_str) == Some("file");
            (file && template_file(name)).then_some(name)
        });
        let mut templates = Vec::new();
        for name in readable.take(MAX_TEMPLATES) {
            let file = self
                .fetch(
                    &format!(
                        "/api/v1/repos/{owner}/{repo}/contents/{}",
                        escaped_path(&format!("{folder}/{name}"))
                    ),
                    &[],
                    "template",
                )
                .await?;
            if let Some(template) = read_template(name, &parse(&file.body)?) {
                templates.push(template);
            }
        }
        Ok(templates)
    }

    /// One template of this repository by id, read as cheaply as the read allows and from the folder `templates`
    /// resolves (docs/issues.md, "As built (#1548)"). Only a `.md` file is a template, so any other id is no template
    /// before a request is sent, and an id that folder does not hold is `None`; a failed read is not `None` and
    /// answers as the list does.
    ///
    /// The folder is the first of [`TEMPLATE_FOLDERS`] that exists, so this walks the same order and stops at the
    /// first folder that exists. A folder's own file answers both whether the folder exists and whether it holds the
    /// id, which keeps a create to one read when the first folder holds it; only a file that does not answer makes
    /// that folder's listing the test. A folder whose listing answers is the folder the list reads, and an id it does
    /// not hold there is no template at all, never a file from a folder the list never offers.
    async fn template(&self, scope: &str, id: &str) -> Result<Option<IssueTemplate>> {
        let (owner, repo) = repository(scope)?;
        if !template_file(id) {
            return Ok(None);
        }
        for folder in TEMPLATE_FOLDERS {
            let path = format!(
                "/api/v1/repos/{owner}/{repo}/contents/{}",
                escaped_path(&format!("{folder}/{id}"))
            );
            match self.fetch(&path, &[], "template").await {
                Ok(file) => return Ok(read_template(id, &parse(&file.body)?)),
                Err(CoreError::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
            if self.folder_listing(&owner, &repo, folder).await?.is_some() {
                return Ok(None);
            }
        }
        Ok(None)
    }

    async fn list(&self, scope: &str, query: &IssueQuery) -> Result<ScopeList> {
        let (owner, repo) = repository(scope)?;
        let page = page_of(scope, query)?;
        if query.labels.iter().any(|label| label.contains(',')) {
            return Err(CoreError::Invalid(
                "A Forgejo label filter cannot contain a comma.".into(),
            ));
        }
        let per_page = query.limit.clamp(1, PAGE_LIMIT);
        let assignee = self.assignee_param(&query.assignee).await?;
        let mut params: Vec<(&str, String)> = vec![
            ("type", "issues".to_owned()),
            (
                "state",
                match query.state {
                    StateFilter::Open => "open",
                    StateFilter::Closed => "closed",
                    StateFilter::All => "all",
                }
                .to_owned(),
            ),
            (
                "sort",
                match query.sort {
                    IssueSort::Updated => "recentupdate",
                    IssueSort::Created => "latest",
                }
                .to_owned(),
            ),
            ("limit", per_page.to_string()),
            ("page", page.to_string()),
        ];
        if !query.labels.is_empty() {
            params.push(("labels", query.labels.join(",")));
        }
        if let Some(login) = assignee {
            params.push(("assigned_by", login));
        }
        if !query.text.is_empty() {
            params.push(("q", query.text.clone()));
        }
        let path = format!("/api/v1/repos/{owner}/{repo}/issues");
        let (listed, counts) =
            tokio::join!(self.fetch(&path, &params, "repository"), self.counts(&path));
        let listed = listed?;
        let value = parse(&listed.body)?;
        let rows = value.as_array().ok_or_else(unreadable)?;
        let issues: Vec<IssueSummary> = rows
            .iter()
            .filter_map(|v| summary(&self.host, scope, v))
            .collect();
        let next_page = next_page_from_link(&listed.headers)
            .or_else(|| (rows.len() == per_page).then_some(page + 1));
        Ok(ScopeList {
            issues,
            counts,
            next: next_page
                .filter(|n| (2..=MAX_PAGE).contains(n))
                .map(|n| cursor_for(scope, query, n)),
        })
    }

    async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
        let (owner, repo) = repository(scope)?;
        key_ok(key)?;
        let issue_path = format!("/api/v1/repos/{owner}/{repo}/issues/{key}");
        let issue = self.fetch(&issue_path, &[], "issue").await?;
        let value = parse(&issue.body)?;
        let summary = summary(&self.host, scope, &value)
            .ok_or_else(|| CoreError::NotFound("issue".into()))?;
        let rows = self.issue_comments(&issue_path).await?;
        let activity = self.timeline(&issue_path).await;
        Ok(IssueDetail {
            summary,
            body: cut(&text(&value, "body"), MAX_BODY_BYTES).to_owned(),
            comments: comments_from(&rows),
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            activity,
            reactions: None,
            states: Some(forgejo_states()),
        })
    }

    /// Writes the present fields and answers the issue as a detail read has it, so the reply carries the comments and
    /// the states a read does (docs/issues.md, "Issue writes and list controls"). Forgejo takes the title, the body and
    /// the assignees by login on the issue itself, and the labels as the whole set of ids on their own endpoint.
    async fn update(&self, scope: &str, key: &str, edit: &IssueEdit<'_>) -> Result<IssueDetail> {
        let (owner, repo) = repository(scope)?;
        key_ok(key)?;
        // A write replaces a whole set, and every one of those sets is cut by the read: the body at 64 KiB, the labels
        // at 100 and the assignees at 50. The checks that need no request run first, so a write refused on the text
        // alone is refused before anything is read.
        if let Some(body) = edit.body
            && body.len() + 4 > MAX_BODY_BYTES
        {
            // A body this close to the cap may be the cut form: writing it back would drop what Forgejo holds past the
            // cut, which cannot be recovered from here. Refused loudly; the body can be edited in Forgejo.
            return Err(CoreError::Invalid(
                "A Forgejo body of about 64 KiB cannot be written: the read may have cut it. Edit it in Forgejo."
                    .into(),
            ));
        }
        if let Some(labels) = edit.labels {
            // The read cuts a longer stored name to 200 characters and the picker seeds its selection from those
            // names, so writing a name at that length could replace the real label with the cut form.
            if labels
                .iter()
                .any(|label| label.chars().count() == MAX_LABEL)
            {
                return Err(CoreError::Invalid(
                    "A Forgejo label of 200 characters cannot be written: the read may have cut it. Rename it in Forgejo."
                        .into(),
                ));
            }
        }
        // The person's id is Forgejo's login, so an assignee is checked before anything is read.
        let assignees = edit.assignees.map(assignee_logins).transpose()?;
        // A value shorter than the cap is no proof the read did not cut it: the person only ever saw what the read
        // returned, so whatever they send was derived from it, and replacing the field would drop what lies past the
        // cut. What Forgejo holds is read before anything is written, and a stored body or set past the cut refuses
        // the write whatever the values say or however much of them was edited.
        if edit.body.is_some() || edit.labels.is_some() || edit.assignees.is_some() {
            let stored = self.stored_clipped(&owner, &repo, key).await?;
            if (stored.body && edit.body.is_some())
                || (stored.labels && edit.labels.is_some())
                || (stored.assignees && edit.assignees.is_some())
            {
                return Err(CoreError::Invalid(CLIPPED_READ_REFUSAL.into()));
            }
        }
        // Labels are resolved by name against the repository's own: Forgejo writes them by id, so a name the
        // repository does not carry refuses the write rather than being dropped.
        let mut label_ids: Option<Vec<u64>> = None;
        if let Some(names) = edit.labels {
            label_ids = Some(self.label_ids(&owner, &repo, names).await?);
        }
        let mut payload = serde_json::Map::new();
        if let Some(title) = edit.title {
            payload.insert("title".into(), json!(title));
        }
        if let Some(body) = edit.body {
            payload.insert("body".into(), json!(body));
        }
        if let Some(assignees) = assignees {
            payload.insert("assignees".into(), json!(assignees));
        }
        // The edit may carry only a label set; then there is nothing for the issue's own PATCH to write.
        if !payload.is_empty() {
            self.patch_issue(&owner, &repo, key, &Value::Object(payload))
                .await?;
        }
        if let Some(labels) = label_ids {
            self.replace_labels(&owner, &repo, key, &labels).await?;
        }
        self.get(scope, key).await
    }

    /// Closes or reopens the issue and answers it as it is now stored. Forgejo keeps no close reason, so the reason a
    /// person chose is not stored and the answer's `IssueState.close_reason` says what it stored with `null`.
    async fn set_state(
        &self,
        scope: &str,
        key: &str,
        state: &str,
        _close_reason: Option<IssueCloseReason>,
    ) -> Result<IssueDetail> {
        let (owner, repo) = repository(scope)?;
        key_ok(key)?;
        let state = if closing(state)? { "closed" } else { "open" };
        self.patch_issue(&owner, &repo, key, &json!({ "state": state }))
            .await?;
        self.get(scope, key).await
    }

    /// The repository's labels and its assignable people, at most 200 of each (docs/issues.md, "Issue writes and list
    /// controls"). Forgejo addresses a person by login, so an assignee candidate's `id` is that login, which is what a
    /// write sends.
    async fn candidates(&self, scope: &str) -> Result<IssueCandidates> {
        let (owner, repo) = repository(scope)?;
        let mut truncated = false;
        let mut labels: Vec<IssueCandidateLabel> = Vec::new();
        let labels_path = format!("/api/v1/repos/{owner}/{repo}/labels");
        for page in 1..=CANDIDATE_PAGES {
            let got = self
                .fetch(&labels_path, &candidate_page(page), "repository")
                .await?;
            let value = parse(&got.body)?;
            let rows = value.as_array().ok_or_else(unreadable)?;
            for row in rows {
                let Some(name) = row
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                else {
                    continue;
                };
                if labels.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break;
                }
                labels.push(IssueCandidateLabel {
                    name: clip(name, MAX_LABEL),
                    color: row
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|color| !color.is_empty())
                        .map(|color| clip(color, MAX_COLOR)),
                });
            }
            if rows.len() < CANDIDATE_PAGE {
                break;
            }
            if page == CANDIDATE_PAGES {
                truncated = true;
            }
        }
        let mut assignees: Vec<IssueAssigneeCandidate> = Vec::new();
        let assignees_path = format!("/api/v1/repos/{owner}/{repo}/assignees");
        for page in 1..=CANDIDATE_PAGES {
            let got = self
                .fetch(&assignees_path, &candidate_page(page), "repository")
                .await?;
            let value = parse(&got.body)?;
            let rows = value.as_array().ok_or_else(unreadable)?;
            for row in rows {
                let Some(login) = row
                    .get("login")
                    .and_then(Value::as_str)
                    .filter(|login| !login.is_empty())
                else {
                    continue;
                };
                // A login the write would refuse is not offered as a person: the same check runs on the way out.
                if login.len() > MAX_LOGIN || !segment_ok(login) {
                    continue;
                }
                if assignees.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break;
                }
                assignees.push(IssueAssigneeCandidate {
                    login: login.to_owned(),
                    name: row
                        .get("full_name")
                        .and_then(Value::as_str)
                        .filter(|name| !name.is_empty())
                        .map(|name| clip(name, MAX_LOGIN)),
                    id: login.to_owned(),
                });
            }
            if rows.len() < CANDIDATE_PAGE {
                break;
            }
            if page == CANDIDATE_PAGES {
                truncated = true;
            }
        }
        Ok(IssueCandidates {
            labels,
            assignees,
            truncated,
        })
    }
}

#[cfg(test)]
#[path = "forgejo_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "forgejo_edit_tests.rs"]
mod edit_tests;

#[cfg(test)]
#[path = "forgejo_activity_tests.rs"]
mod activity_tests;
