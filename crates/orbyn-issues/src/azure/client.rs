use super::parse::{
    CREATE_TYPES, LIST_FIELDS, MAX_REVISION_PAGES, REVISIONS_PAGE, checked_item, id_batches,
};
use super::remote::{encode_segment, host_shape};
use crate::host::{tracker_origin_override, validate_host};
use base64::Engine as _;
use orbyn_util::error::{CoreError, Result};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use reqwest::{Client, Method, StatusCode, Url, redirect};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;
use zeroize::Zeroizing;

pub(super) const TIMEOUT: Duration = Duration::from_secs(10);
/// The most one answer may hold. A longer one is refused, not cut.
pub(super) const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;
pub struct Azure {
    /// `https://dev.azure.com` or `https://{org}.visualstudio.com`, validated, no trailing slash and no
    /// `dev.azure.com/{org}` path (that organisation is kept in `host_org`).
    pub(super) host: String,
    /// The organisation the host itself names: the single path segment of `dev.azure.com/{org}`, or the
    /// subdomain of `{org}.visualstudio.com`.
    pub(super) host_org: Option<String>,
    /// True for `{org}.visualstudio.com`, whose request path is `{project}` instead of `{org}/{project}`.
    pub(super) legacy: bool,
    token: Zeroizing<String>,
    client: Client,
    timeout: Duration,
}

impl std::fmt::Debug for Azure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Azure")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

pub(super) fn unavailable() -> CoreError {
    CoreError::TrackerUnavailable("Azure DevOps did not answer.".into())
}

pub(super) fn unreadable() -> CoreError {
    CoreError::TrackerUnavailable("Azure DevOps answered something unreadable.".into())
}

pub(super) fn too_big() -> CoreError {
    CoreError::TrackerUnavailable("Azure DevOps answered more than we read.".into())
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
    pub(super) body: Vec<u8>,
}

pub(super) fn failure(status: StatusCode, headers: &HeaderMap, what: &str) -> CoreError {
    match status.as_u16() {
        401 => CoreError::TrackerNotConnected(
            "Azure DevOps did not accept the saved token. Connect again with a new one.".into(),
        ),
        403 => CoreError::TrackerForbidden("Azure DevOps refused access to this project.".into()),
        404 => CoreError::NotFound(what.to_owned()),
        429 => CoreError::TrackerRateLimited(format!(
            "Azure DevOps asked us to slow down. Try again {}.",
            wait_words(retry_after(headers))
        )),
        _ => unavailable(),
    }
}

/// Seconds to wait, from an integer `Retry-After`. An HTTP-date or anything else is unknown.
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

pub(super) fn parse(body: &[u8]) -> Result<Value> {
    serde_json::from_slice(body).map_err(|_| unreadable())
}

impl Azure {
    /// A reader of one connection. A host that is not `https://` is refused here, before any request. A debug build may instead send every request to the loopback origin in `ORBYN_E2E_TRACKER_ORIGIN_<KIND>`.
    pub fn new(host: &str, token: Zeroizing<String>) -> Result<Self> {
        if let Some(origin) = tracker_origin_override("azure") {
            return Ok(Self {
                host: origin,
                host_org: None,
                legacy: false,
                token,
                client: build_client(false)?,
                timeout: TIMEOUT,
            });
        }
        let host = validate_host(host)?;
        let (host, host_org, legacy) = host_shape(&host)?;
        Ok(Self {
            host,
            host_org,
            legacy,
            token,
            client: shared_client()?,
            timeout: TIMEOUT,
        })
    }

    /// A reader of a local fake server over plain http, which only tests may build.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(base: &str, token: &str, timeout: Duration) -> Self {
        Self::for_test_host(base, None, false, token, timeout)
    }

    /// A test reader with the host shape `Azure::new` would give a real host.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test_host(
        base: &str,
        host_org: Option<&str>,
        legacy: bool,
        token: &str,
        timeout: Duration,
    ) -> Self {
        Self {
            host: base.trim_end_matches('/').to_owned(),
            host_org: host_org.map(str::to_owned),
            legacy,
            token: Zeroizing::new(token.to_owned()),
            client: build_client(false).unwrap(),
            timeout,
        }
    }

    /// `/{org}/{project}` on every `dev.azure.com` host, whether or not the host itself names the organisation,
    /// or `/{project}` on a `{org}.visualstudio.com` host. The scope's organisation must be the one the host
    /// names, when it names one.
    pub(super) fn project_base(&self, org: &str, project: &str) -> Result<String> {
        if let Some(host_org) = &self.host_org
            && !host_org.eq_ignore_ascii_case(org)
        {
            return Err(CoreError::Invalid(
                "That scope is not part of this connection.".into(),
            ));
        }
        let project = encode_segment(project);
        if self.legacy {
            Ok(format!("/{project}"))
        } else {
            Ok(format!("/{}/{}", encode_segment(org), project))
        }
    }

    /// One read of the API. `what` names the thing a 404 means is missing.
    pub(super) async fn fetch(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<String>,
        what: &str,
    ) -> Result<Fetched> {
        self.send(method, path, query, body, "application/json", what)
            .await
    }

    /// One request of the API, read or write. The token, host, redirect, timeout and size rules are the read's; a
    /// JSON body travels in the body, never in the address, and the content type names its shape (a work item create
    /// is a JSON Patch document).
    pub(super) async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<String>,
        content_type: &str,
        what: &str,
    ) -> Result<Fetched> {
        let encoded =
            base64::engine::general_purpose::STANDARD.encode(format!(":{}", self.token.as_str()));
        let mut token = HeaderValue::from_str(&format!("Basic {encoded}")).map_err(|_| {
            CoreError::TrackerNotConnected(
                "The saved Azure DevOps token cannot be used. Connect again with a new one.".into(),
            )
        })?;
        token.set_sensitive(true);
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.host))
            .query(query)
            .header(AUTHORIZATION, token)
            .header(ACCEPT, "application/json")
            .timeout(self.timeout);
        if let Some(body) = body {
            request = request.header(CONTENT_TYPE, content_type).body(body);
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
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
            if body.len() + chunk.len() > MAX_RESPONSE {
                return Err(too_big());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Fetched { body })
    }

    /// The ids of one WIQL answer, asked to hold every id through the page's offset plus its size.
    pub(super) async fn ids(&self, base: &str, query: &str, top: u32) -> Result<Vec<u64>> {
        let body = serde_json::json!({ "query": query }).to_string();
        let got = self
            .fetch(
                Method::POST,
                &format!("{base}/_apis/wit/wiql"),
                &[("api-version", "7.1".to_owned()), ("$top", top.to_string())],
                Some(body),
                "project",
            )
            .await?;
        let value = parse(&got.body)?;
        let rows = value
            .get("workItems")
            .and_then(Value::as_array)
            .ok_or_else(unreadable)?;
        rows.iter()
            .map(|row| row.get("id").and_then(Value::as_u64).ok_or_else(unreadable))
            .collect()
    }

    /// The work item objects for these ids, in the order asked, at most 50 ids per request and only the fields
    /// a listing maps.
    pub(super) async fn fetch_items(&self, base: &str, ids: &[u64]) -> Result<Vec<Value>> {
        let mut found: HashMap<u64, Value> = HashMap::new();
        for batch in id_batches(ids) {
            let joined = batch
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let got = self
                .fetch(
                    Method::GET,
                    &format!("{base}/_apis/wit/workitems"),
                    &[
                        ("ids", joined),
                        ("fields", LIST_FIELDS.to_owned()),
                        ("api-version", "7.1".to_owned()),
                    ],
                    None,
                    "project",
                )
                .await?;
            let value = parse(&got.body)?;
            let rows = value
                .get("value")
                .and_then(Value::as_array)
                .ok_or_else(unreadable)?;
            for row in rows {
                let item = checked_item(row)?;
                let id = item
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or_else(unreadable)?;
                found.insert(id, item.clone());
            }
        }
        Ok(ids.iter().filter_map(|id| found.get(id).cloned()).collect())
    }

    /// The type a new work item is filed as: the project's own first of Issue, Task and Bug, else its first enabled
    /// type. Azure names a work item by its type, so the create cannot leave it out.
    pub(super) async fn work_item_type(&self, base: &str) -> Result<String> {
        let got = self
            .fetch(
                Method::GET,
                &format!("{base}/_apis/wit/workitemtypes"),
                &[("api-version", "7.1".to_owned())],
                None,
                "project",
            )
            .await?;
        let value = parse(&got.body)?;
        let rows = value
            .get("value")
            .and_then(Value::as_array)
            .ok_or_else(unreadable)?;
        let names: Vec<&str> = rows
            .iter()
            .filter(|row| row.get("isDisabled").and_then(Value::as_bool) != Some(true))
            .filter_map(|row| row.get("name").and_then(Value::as_str))
            .filter(|name| !name.is_empty())
            .collect();
        CREATE_TYPES
            .iter()
            .find(|wanted| names.iter().any(|name| name.eq_ignore_ascii_case(wanted)))
            .map(|name| (*name).to_owned())
            .or_else(|| names.first().map(|name| (*name).to_owned()))
            .ok_or_else(|| {
                CoreError::Invalid("Azure DevOps offers no work item type to file.".into())
            })
    }
}

impl Azure {
    /// Every revision of a work item, oldest first, read in pages of `$top`/`$skip` until a page is short. The
    /// order is the API's own and an empty page is the end, so a history longer than the bound, or any page that
    /// fails or is not a list, is unknown (`None`) rather than a cut one that would show stale events.
    pub(super) async fn revisions(&self, base: &str, key: &str) -> Option<Vec<Value>> {
        let mut all = Vec::new();
        for _ in 0..MAX_REVISION_PAGES {
            let fetched = self
                .fetch(
                    Method::GET,
                    &format!("{base}/_apis/wit/workItems/{key}/revisions"),
                    &[
                        ("$top", REVISIONS_PAGE.to_string()),
                        // `$skip` counts the revisions already received, so a server that caps a page below `$top` loses none.
                        ("$skip", all.len().to_string()),
                        ("api-version", "7.1".to_owned()),
                    ],
                    None,
                    "work item",
                )
                .await
                .ok()?;
            let value = parse(&fetched.body).ok()?;
            let rows = value.get("value")?.as_array()?;
            all.extend(rows.iter().cloned());
            // A server may cap a page below `$top`, so only an empty page is the end.
            if rows.is_empty() {
                return Some(all);
            }
        }
        None
    }
}
