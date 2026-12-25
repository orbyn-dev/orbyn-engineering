//! Paginated HTTP clients for supported organization billing APIs (OpenAI and Anthropic).
//!
//! Uses a dedicated `reqwest::Client` with redirects disabled so admin API keys are never
//! forwarded across redirects. Error messages are sanitized so the admin key never appears
//! in any returned error or log.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, StatusCode, redirect};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::{AdminApiKey, OrgBillingError};

pub(crate) const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com";
pub(crate) const DEFAULT_ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com";
const ANTHROPIC_VERSION: &str = "2023-06-01";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PAGES: u32 = 100;

/// Aggregated provider organization usage & cost for one UTC day (`YYYY-MM-DD`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct OrgDayBucket {
    pub(crate) input_tokens: u64,
    pub(crate) output_tokens: u64,
    pub(crate) cache_read_tokens: u64,
    pub(crate) cache_write_tokens: u64,
    pub(crate) costs_by_currency: BTreeMap<String, f64>,
}

impl OrgDayBucket {
    pub(crate) fn total_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.output_tokens)
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_write_tokens)
    }

    fn add_cost(&mut self, currency: &str, amount: f64) {
        if !amount.is_finite() || amount == 0.0 {
            return;
        }
        let code = normalize_currency(currency);
        *self.costs_by_currency.entry(code).or_insert(0.0) += amount;
    }
}

/// Complete paginated statement fetched from a provider's organization billing API.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct OrgStatement {
    pub(crate) by_day: BTreeMap<String, OrgDayBucket>,
    pub(crate) usage_pages_fetched: u32,
    pub(crate) cost_pages_fetched: u32,
    /// True when pagination stopped early (page cap, repeated cursor, or `has_more` with no cursor).
    pub(crate) truncated: bool,
}

fn build_client() -> Result<Client, OrgBillingError> {
    Client::builder()
        .redirect(redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|_| OrgBillingError::ProviderUpstream {
            provider: "http".to_owned(),
            status: None,
            message: "Could not initialize HTTP client for organization billing.".to_owned(),
        })
}

pub(crate) fn sanitize_error_text(text: &str, key: &AdminApiKey) -> String {
    let secret = key.expose();
    if secret.is_empty() {
        return text.to_owned();
    }
    text.replace(secret, "[redacted]")
}

fn normalize_currency(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "USD".to_owned()
    } else {
        trimmed.to_ascii_uppercase()
    }
}

fn unix_to_utc_day(secs: i64) -> Option<String> {
    OffsetDateTime::from_unix_timestamp(secs)
        .ok()
        .map(|dt| dt.date().to_string())
}

fn rfc3339_to_utc_day(raw: &str) -> Option<String> {
    OffsetDateTime::parse(raw, &Rfc3339)
        .ok()
        .map(|dt| dt.to_offset(time::UtcOffset::UTC).date().to_string())
}

fn json_u64(val: Option<&Value>) -> u64 {
    match val {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

fn json_f64(val: Option<&Value>) -> Option<f64> {
    match val {
        Some(Value::Number(n)) => n.as_f64().filter(|v| v.is_finite()),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

fn map_http_error(provider: &str, status: StatusCode, key: &AdminApiKey) -> OrgBillingError {
    let code = status.as_u16();
    match status {
        StatusCode::UNAUTHORIZED => OrgBillingError::ProviderAuth {
            provider: provider.to_owned(),
            status: code,
            message: sanitize_error_text(
                &format!(
                    "{provider} organization billing authentication failed (401 Unauthorized). Check the admin API key."
                ),
                key,
            ),
        },
        StatusCode::FORBIDDEN => OrgBillingError::ProviderAuth {
            provider: provider.to_owned(),
            status: code,
            message: sanitize_error_text(
                &format!(
                    "{provider} organization billing access denied (403 Forbidden). Ensure the key has organization billing permissions."
                ),
                key,
            ),
        },
        StatusCode::TOO_MANY_REQUESTS => OrgBillingError::ProviderRateLimited {
            provider: provider.to_owned(),
            message: format!(
                "{provider} organization billing API rate limited (429 Too Many Requests). Try again later."
            ),
        },
        s if s.is_server_error() => OrgBillingError::ProviderUpstream {
            provider: provider.to_owned(),
            status: Some(code),
            message: format!(
                "{provider} organization billing API returned a server error (HTTP {code})."
            ),
        },
        _ => OrgBillingError::ProviderUpstream {
            provider: provider.to_owned(),
            status: Some(code),
            message: format!("{provider} organization billing API returned HTTP {code}."),
        },
    }
}

async fn get_json_page(
    client: &Client,
    provider: &str,
    url: &str,
    headers: &HeaderMap,
    query: &[(&str, String)],
    key: &AdminApiKey,
) -> Result<Value, OrgBillingError> {
    let response = client
        .get(url)
        .headers(headers.clone())
        .query(query)
        .send()
        .await
        .map_err(|err| OrgBillingError::ProviderUpstream {
            provider: provider.to_owned(),
            status: None,
            message: sanitize_error_text(
                &format!(
                    "{provider} organization billing request failed: {}",
                    err.without_url()
                ),
                key,
            ),
        })?;

    let status = response.status();
    if !status.is_success() {
        return Err(map_http_error(provider, status, key));
    }

    response
        .json::<Value>()
        .await
        .map_err(|_| OrgBillingError::ProviderUpstream {
            provider: provider.to_owned(),
            status: Some(status.as_u16()),
            message: format!("{provider} organization billing API returned invalid JSON."),
        })
}

fn require_data_array<'a>(body: &'a Value, provider: &str) -> Result<&'a [Value], OrgBillingError> {
    body.get("data")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| OrgBillingError::ProviderUpstream {
            provider: provider.to_owned(),
            status: None,
            message: format!(
                "{provider} organization billing API returned an unexpected payload (missing `data` array)."
            ),
        })
}

#[allow(clippy::too_many_arguments)]
async fn fetch_paginated_pages(
    client: &Client,
    provider: &str,
    url: &str,
    headers: &HeaderMap,
    base_query: &[(&str, String)],
    key: &AdminApiKey,
    by_day: &mut BTreeMap<String, OrgDayBucket>,
    parse_page: fn(&Value, &mut BTreeMap<String, OrgDayBucket>) -> Result<(), OrgBillingError>,
) -> Result<(u32, bool), OrgBillingError> {
    let mut page: Option<String> = None;
    let mut seen_pages = HashSet::new();
    let mut fetched: u32 = 0;
    let mut truncated = false;

    loop {
        let mut query = base_query.to_vec();
        if let Some(ref cursor) = page {
            query.push(("page", cursor.clone()));
        }
        let body = get_json_page(client, provider, url, headers, &query, key).await?;
        fetched += 1;
        parse_page(&body, by_day)?;

        let has_more = body.get("has_more").and_then(Value::as_bool);
        let cursor = body
            .get("next_page")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        if has_more == Some(false) {
            break;
        }
        match cursor {
            Some(next) => {
                if !seen_pages.insert(next.clone()) || fetched >= MAX_PAGES {
                    truncated = true;
                    break;
                }
                page = Some(next);
            }
            None => {
                if has_more == Some(true) {
                    truncated = true;
                }
                break;
            }
        }
    }

    Ok((fetched, truncated))
}

fn add_cost_items(results: &[Value], entry: &mut OrgDayBucket, divisor: f64) {
    for item in results {
        if let Some(amount_obj) = item.get("amount").and_then(Value::as_object) {
            if let Some(val) = json_f64(amount_obj.get("value")) {
                let currency = amount_obj
                    .get("currency")
                    .and_then(Value::as_str)
                    .unwrap_or("USD");
                entry.add_cost(currency, val / divisor);
            }
        } else if let Some(val) = json_f64(item.get("amount")) {
            let currency = item
                .get("currency")
                .and_then(Value::as_str)
                .unwrap_or("USD");
            entry.add_cost(currency, val / divisor);
        }
    }
}

/// Fetches OpenAI organization completions usage and costs over `[since, until)`.
pub(crate) async fn fetch_openai_org_statement(
    base_url: Option<&str>,
    key: &AdminApiKey,
    org_id: Option<&str>,
    since: OffsetDateTime,
    until: OffsetDateTime,
) -> Result<OrgStatement, OrgBillingError> {
    let client = build_client()?;
    let origin = base_url
        .unwrap_or(DEFAULT_OPENAI_BASE_URL)
        .trim_end_matches('/');
    let mut headers = HeaderMap::new();
    let bearer = HeaderValue::from_str(&format!("Bearer {}", key.expose()))
        .map_err(|_| OrgBillingError::InvalidKey)?;
    headers.insert(AUTHORIZATION, bearer);
    if let Some(org) = org_id.map(str::trim).filter(|s| !s.is_empty()) {
        let value = HeaderValue::from_str(org).map_err(|_| {
            OrgBillingError::InvalidInput("org_id is not a valid header".to_owned())
        })?;
        headers.insert(HeaderName::from_static("openai-organization"), value);
    }

    let base_query = vec![
        ("start_time", since.unix_timestamp().to_string()),
        ("end_time", until.unix_timestamp().to_string()),
        ("bucket_width", "1d".to_owned()),
    ];
    let mut statement = OrgStatement::default();

    let (usage_pages, usage_trunc) = fetch_paginated_pages(
        &client,
        "openai",
        &format!("{origin}/v1/organization/usage/completions"),
        &headers,
        &base_query,
        key,
        &mut statement.by_day,
        parse_openai_usage_page,
    )
    .await?;
    statement.usage_pages_fetched = usage_pages;
    statement.truncated |= usage_trunc;

    let (cost_pages, cost_trunc) = fetch_paginated_pages(
        &client,
        "openai",
        &format!("{origin}/v1/organization/costs"),
        &headers,
        &base_query,
        key,
        &mut statement.by_day,
        parse_openai_costs_page,
    )
    .await?;
    statement.cost_pages_fetched = cost_pages;
    statement.truncated |= cost_trunc;

    Ok(statement)
}

fn openai_bucket_day(bucket: &Value) -> Option<String> {
    bucket
        .get("start_time")
        .and_then(Value::as_i64)
        .and_then(unix_to_utc_day)
        .or_else(|| {
            bucket
                .get("start_time_iso")
                .and_then(Value::as_str)
                .and_then(rfc3339_to_utc_day)
        })
}

fn parse_openai_usage_page(
    body: &Value,
    by_day: &mut BTreeMap<String, OrgDayBucket>,
) -> Result<(), OrgBillingError> {
    for bucket in require_data_array(body, "openai")? {
        let Some(day) = openai_bucket_day(bucket) else {
            continue;
        };
        let entry = by_day.entry(day).or_default();
        let Some(results) = bucket.get("results").and_then(Value::as_array) else {
            continue;
        };
        for item in results {
            let input_total = json_u64(item.get("input_tokens"));
            let cached = json_u64(item.get("input_cached_tokens"));
            let cache_write = json_u64(item.get("input_cache_creation_tokens"))
                .max(json_u64(item.get("cache_creation_input_tokens")));
            let uncached_input = input_total
                .saturating_sub(cached)
                .saturating_sub(cache_write);
            let output = json_u64(item.get("output_tokens"));
            entry.input_tokens = entry.input_tokens.saturating_add(uncached_input);
            entry.cache_read_tokens = entry.cache_read_tokens.saturating_add(cached);
            entry.cache_write_tokens = entry.cache_write_tokens.saturating_add(cache_write);
            entry.output_tokens = entry.output_tokens.saturating_add(output);
        }
    }
    Ok(())
}

fn parse_costs_page(
    body: &Value,
    provider: &str,
    bucket_day: fn(&Value) -> Option<String>,
    divisor: f64,
    by_day: &mut BTreeMap<String, OrgDayBucket>,
) -> Result<(), OrgBillingError> {
    for bucket in require_data_array(body, provider)? {
        let Some(day) = bucket_day(bucket) else {
            continue;
        };
        let entry = by_day.entry(day).or_default();
        let Some(results) = bucket.get("results").and_then(Value::as_array) else {
            continue;
        };
        add_cost_items(results, entry, divisor);
    }
    Ok(())
}

fn parse_openai_costs_page(
    body: &Value,
    by_day: &mut BTreeMap<String, OrgDayBucket>,
) -> Result<(), OrgBillingError> {
    parse_costs_page(body, "openai", openai_bucket_day, 1.0, by_day)
}

/// Fetches Anthropic organization messages usage and cost reports over `[since, until)`.
pub(crate) async fn fetch_anthropic_org_statement(
    base_url: Option<&str>,
    key: &AdminApiKey,
    since: OffsetDateTime,
    until: OffsetDateTime,
) -> Result<OrgStatement, OrgBillingError> {
    let client = build_client()?;
    let origin = base_url
        .unwrap_or(DEFAULT_ANTHROPIC_BASE_URL)
        .trim_end_matches('/');
    let mut headers = HeaderMap::new();
    let api_key_hdr =
        HeaderValue::from_str(key.expose()).map_err(|_| OrgBillingError::InvalidKey)?;
    headers.insert(HeaderName::from_static("x-api-key"), api_key_hdr);
    headers.insert(
        HeaderName::from_static("anthropic-version"),
        HeaderValue::from_static(ANTHROPIC_VERSION),
    );

    let base_query = vec![
        (
            "starting_at",
            since
                .to_offset(time::UtcOffset::UTC)
                .format(&Rfc3339)
                .unwrap_or_default(),
        ),
        (
            "ending_at",
            until
                .to_offset(time::UtcOffset::UTC)
                .format(&Rfc3339)
                .unwrap_or_default(),
        ),
        ("bucket_width", "1d".to_owned()),
    ];
    let mut statement = OrgStatement::default();

    let (usage_pages, usage_trunc) = fetch_paginated_pages(
        &client,
        "anthropic",
        &format!("{origin}/v1/organizations/usage_report/messages"),
        &headers,
        &base_query,
        key,
        &mut statement.by_day,
        parse_anthropic_usage_page,
    )
    .await?;
    statement.usage_pages_fetched = usage_pages;
    statement.truncated |= usage_trunc;

    let (cost_pages, cost_trunc) = fetch_paginated_pages(
        &client,
        "anthropic",
        &format!("{origin}/v1/organizations/cost_report"),
        &headers,
        &base_query,
        key,
        &mut statement.by_day,
        parse_anthropic_costs_page,
    )
    .await?;
    statement.cost_pages_fetched = cost_pages;
    statement.truncated |= cost_trunc;

    Ok(statement)
}

fn parse_anthropic_usage_page(
    body: &Value,
    by_day: &mut BTreeMap<String, OrgDayBucket>,
) -> Result<(), OrgBillingError> {
    for bucket in require_data_array(body, "anthropic")? {
        let Some(day) = bucket
            .get("starting_at")
            .and_then(Value::as_str)
            .and_then(rfc3339_to_utc_day)
        else {
            continue;
        };
        let entry = by_day.entry(day).or_default();
        let Some(results) = bucket.get("results").and_then(Value::as_array) else {
            continue;
        };
        for item in results {
            let uncached_input =
                json_u64(item.get("uncached_input_tokens")).max(json_u64(item.get("input_tokens")));
            let cache_read = json_u64(item.get("cache_read_input_tokens"));
            let cache_write =
                if let Some(creation) = item.get("cache_creation").and_then(Value::as_object) {
                    json_u64(creation.get("ephemeral_1h_input_tokens"))
                        .saturating_add(json_u64(creation.get("ephemeral_5m_input_tokens")))
                } else {
                    json_u64(item.get("cache_creation_input_tokens"))
                };
            let output = json_u64(item.get("output_tokens"));
            entry.input_tokens = entry.input_tokens.saturating_add(uncached_input);
            entry.cache_read_tokens = entry.cache_read_tokens.saturating_add(cache_read);
            entry.cache_write_tokens = entry.cache_write_tokens.saturating_add(cache_write);
            entry.output_tokens = entry.output_tokens.saturating_add(output);
        }
    }
    Ok(())
}

fn anthropic_bucket_day(bucket: &Value) -> Option<String> {
    bucket
        .get("starting_at")
        .and_then(Value::as_str)
        .and_then(rfc3339_to_utc_day)
}

fn parse_anthropic_costs_page(
    body: &Value,
    by_day: &mut BTreeMap<String, OrgDayBucket>,
) -> Result<(), OrgBillingError> {
    // Anthropic `/v1/organizations/cost_report` reports `amount` in lowest currency units (cents).
    parse_costs_page(body, "anthropic", anthropic_bucket_day, 100.0, by_day)
}
