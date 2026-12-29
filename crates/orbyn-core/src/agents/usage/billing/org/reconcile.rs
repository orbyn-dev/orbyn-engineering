//! UTC-aligned reconciliation between local measured ledger rows (`usage_requests`) and
//! provider organization billing statements.
//!
//! Hard invariants:
//! - Provider organization statements are NEVER added into local rate-card estimates.
//! - Organization-wide spend is NEVER allocated to an individual bot or agent.
//! - Currencies are preserved separately and never added across currency codes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use orbyn_contracts::{
    OrgBillingReconciliationReport, OrgCurrencyAmount, OrgLocalUsageSummary,
    OrgProviderStatementSummary, OrgReconciliationBucket, OrgReconciliationDay, ServerSettings,
};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime, Time, UtcOffset};

use super::clients::{self, OrgStatement};
use super::{
    OrgBillingError, StoredConnectionMeta, ensure_supported_provider, keychain_account,
    map_keychain_error, parse_bound_key, read_meta, setting_key,
};
use crate::agents::usage::requests::{price_row, row_tokens};
use crate::credentials::SecretBackend;
use crate::store::{Store, StoredUsageRequest};

/// Provider organization billing APIs typically lag real-time usage by up to 24 hours.
/// Local usage in a UTC day whose end is within this lag of `now` is marked `delayed`
/// rather than missing when it exceeds provider org reporting.
pub(crate) const REPORTING_DELAY_HOURS: i64 = 24;
const DEFAULT_WINDOW_DAYS: i64 = 7;

#[derive(Default)]
struct LocalDayBucket {
    tokens: u64,
    request_count: u32,
    estimated_costs: BTreeMap<String, f64>,
    reported_costs: BTreeMap<String, f64>,
    /// Effective local cost per currency used for reconciliation against org billed cost:
    /// reported cost for a row when present, else estimated cost. Kept separate from org billed.
    comparable_costs: BTreeMap<String, f64>,
}

fn add_currency(map: &mut BTreeMap<String, f64>, currency: &str, amount: f64) {
    if !amount.is_finite() || amount <= 0.0 {
        return;
    }
    let code = currency.trim().to_ascii_uppercase();
    if code.is_empty() {
        return;
    }
    *map.entry(code).or_insert(0.0) += amount;
}

fn map_to_currency_vec(map: &BTreeMap<String, f64>) -> Vec<OrgCurrencyAmount> {
    map.iter()
        .filter(|(_, amount)| amount.is_finite() && **amount > 0.0)
        .map(|(currency, amount)| OrgCurrencyAmount {
            currency: currency.clone(),
            amount: round_currency(*amount),
        })
        .collect()
}

fn round_currency(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

fn parse_utc_bound(raw: &str, end_of_day_if_date: bool) -> Result<OffsetDateTime, OrgBillingError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(OrgBillingError::InvalidWindow(
            "Timestamp bound must not be empty.".to_owned(),
        ));
    }
    if let Ok(dt) = OffsetDateTime::parse(trimmed, &Rfc3339) {
        return Ok(dt.to_offset(UtcOffset::UTC));
    }
    if trimmed.len() == 10
        && trimmed.as_bytes()[4] == b'-'
        && trimmed.as_bytes()[7] == b'-'
        && let Ok(dt) = OffsetDateTime::parse(&format!("{trimmed}T00:00:00Z"), &Rfc3339)
    {
        return Ok(if end_of_day_if_date {
            dt + Duration::days(1)
        } else {
            dt
        });
    }
    Err(OrgBillingError::InvalidWindow(format!(
        "Invalid UTC timestamp or date `{trimmed}`; expected RFC 3339 or YYYY-MM-DD."
    )))
}

fn snap_start_utc(dt: OffsetDateTime) -> OffsetDateTime {
    OffsetDateTime::new_utc(dt.to_offset(UtcOffset::UTC).date(), Time::MIDNIGHT)
}

fn snap_end_utc(dt: OffsetDateTime) -> OffsetDateTime {
    let utc = dt.to_offset(UtcOffset::UTC);
    let midnight = OffsetDateTime::new_utc(utc.date(), Time::MIDNIGHT);
    if utc.time() == Time::MIDNIGHT {
        midnight
    } else {
        midnight + Duration::days(1)
    }
}

/// Resolves optional `since` and `until` query parameters into UTC-day-aligned `[since, until)`
/// bounds. `since` snaps down to UTC midnight; explicit mid-day `until` snaps up to the next UTC
/// midnight so local rows and daily provider org buckets cover the exact same UTC days.
pub(crate) fn resolve_window(
    since: Option<&str>,
    until: Option<&str>,
    now: OffsetDateTime,
) -> Result<(OffsetDateTime, OffsetDateTime), OrgBillingError> {
    let now_utc = now.to_offset(UtcOffset::UTC);
    let until_dt = match until.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => snap_end_utc(parse_utc_bound(raw, true)?),
        None => snap_end_utc(now_utc),
    };
    let since_dt = match since.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => snap_start_utc(parse_utc_bound(raw, false)?),
        None => {
            let start_date = (until_dt - Duration::days(DEFAULT_WINDOW_DAYS)).date();
            OffsetDateTime::new_utc(start_date, Time::MIDNIGHT)
        }
    };
    if since_dt >= until_dt {
        return Err(OrgBillingError::InvalidWindow(
            "`since` must be strictly earlier than `until`.".to_owned(),
        ));
    }
    Ok((since_dt, until_dt))
}

fn matches_provider_family(value: &str, provider: &str) -> bool {
    match provider {
        "openai" => value.eq_ignore_ascii_case("openai") || value.eq_ignore_ascii_case("codex"),
        "anthropic" => {
            value.eq_ignore_ascii_case("anthropic") || value.eq_ignore_ascii_case("claude")
        }
        _ => false,
    }
}

/// Whether a local ledger row belongs to the given organization billing provider family.
/// Matches both `backend` (when set, including `codex`/`claude` aliases) and `harness`.
pub(crate) fn row_matches_provider(row: &StoredUsageRequest, provider: &str) -> bool {
    if let Some(backend) = row
        .backend
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return matches_provider_family(backend, provider);
    }
    matches_provider_family(&row.harness, provider)
}

fn day_end_utc(day: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(&format!("{day}T00:00:00Z"), &Rfc3339)
        .ok()
        .map(|dt| dt + Duration::days(1))
}

/// Reconciles local measured `usage_requests` against a fetched provider `OrgStatement`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn reconcile_statement(
    store: &Store,
    settings: &ServerSettings,
    provider: &str,
    org_id: Option<String>,
    since: OffsetDateTime,
    until: OffsetDateTime,
    now: OffsetDateTime,
    statement: &OrgStatement,
) -> Result<OrgBillingReconciliationReport, OrgBillingError> {
    let since_day = since.date().to_string();
    let rows = store.effective_usage_requests_iter(Some(&since_day));

    let mut local_by_day: BTreeMap<String, LocalDayBucket> = BTreeMap::new();
    let mut total_local_tokens: u64 = 0;
    let mut total_local_requests: u32 = 0;
    let mut total_local_estimated: BTreeMap<String, f64> = BTreeMap::new();
    let mut total_local_reported: BTreeMap<String, f64> = BTreeMap::new();

    for row in rows {
        let row = row.map_err(|err| OrgBillingError::Store(err.to_string()))?;
        if row.operation != "billable"
            || row.overlap == "included_in_parent"
            || row.overlap == "included_in_account"
        {
            continue;
        }
        if !row_matches_provider(&row, provider) {
            continue;
        }
        let Ok(row_at) = OffsetDateTime::parse(&row.at, &Rfc3339) else {
            continue;
        };
        let row_at_utc = row_at.to_offset(UtcOffset::UTC);
        if row_at_utc < since || row_at_utc >= until {
            continue;
        }
        let day = row_at_utc.date().to_string();
        let (tokens, unknown, _reasoning) = row_tokens(&row);
        let row_total_tokens = tokens
            .input
            .saturating_add(tokens.output)
            .saturating_add(tokens.cache_read)
            .saturating_add(tokens.cache_write)
            .saturating_add(unknown);
        let (price, _) = price_row(settings, &row);

        let entry = local_by_day.entry(day).or_default();
        entry.tokens = entry.tokens.saturating_add(row_total_tokens);
        entry.request_count = entry.request_count.saturating_add(1);
        total_local_tokens = total_local_tokens.saturating_add(row_total_tokens);
        total_local_requests = total_local_requests.saturating_add(1);

        if let Some(reported) = row.reported_cost {
            let currency = row.reported_currency.as_deref().unwrap_or("USD");
            add_currency(&mut entry.reported_costs, currency, reported);
            add_currency(&mut entry.comparable_costs, currency, reported);
            add_currency(&mut total_local_reported, currency, reported);
        } else if let Some(estimated) = price.estimated_cost {
            let currency = price.cost_currency.as_deref().unwrap_or("USD");
            add_currency(&mut entry.estimated_costs, currency, estimated);
            add_currency(&mut entry.comparable_costs, currency, estimated);
            add_currency(&mut total_local_estimated, currency, estimated);
        }
    }

    // Aggregate org statement totals across all fetched days.
    let mut org_summary = OrgProviderStatementSummary {
        usage_pages_fetched: statement.usage_pages_fetched,
        cost_pages_fetched: statement.cost_pages_fetched,
        ..OrgProviderStatementSummary::default()
    };
    let mut total_org_costs: BTreeMap<String, f64> = BTreeMap::new();
    for bucket in statement.by_day.values() {
        org_summary.input_tokens = org_summary.input_tokens.saturating_add(bucket.input_tokens);
        org_summary.output_tokens = org_summary
            .output_tokens
            .saturating_add(bucket.output_tokens);
        org_summary.cache_read_tokens = org_summary
            .cache_read_tokens
            .saturating_add(bucket.cache_read_tokens);
        org_summary.cache_write_tokens = org_summary
            .cache_write_tokens
            .saturating_add(bucket.cache_write_tokens);
        org_summary.tokens = org_summary.tokens.saturating_add(bucket.total_tokens());
        for (currency, amount) in &bucket.costs_by_currency {
            add_currency(&mut total_org_costs, currency, *amount);
        }
    }
    org_summary.costs_by_currency = map_to_currency_vec(&total_org_costs);

    // Per-UTC-day reconciliation.
    let all_days: BTreeSet<String> = local_by_day
        .keys()
        .chain(statement.by_day.keys())
        .cloned()
        .collect();

    let delay_cutoff = now.to_offset(UtcOffset::UTC) - Duration::hours(REPORTING_DELAY_HOURS);

    let mut total_matched_tokens: u64 = 0;
    let mut total_unmatched_tokens: u64 = 0;
    let mut total_delayed_tokens: u64 = 0;
    let mut total_matched_costs: BTreeMap<String, f64> = BTreeMap::new();
    let mut total_unmatched_costs: BTreeMap<String, f64> = BTreeMap::new();
    let mut total_delayed_costs: BTreeMap<String, f64> = BTreeMap::new();
    let mut days_out = Vec::with_capacity(all_days.len());
    let mut older_local_exceeds_org = false;

    for day in all_days {
        let local = local_by_day.get(&day);
        let org = statement.by_day.get(&day);

        let local_tokens = local.map_or(0, |b| b.tokens);
        let org_tokens = org.map_or(0, super::clients::OrgDayBucket::total_tokens);
        let within_delay = day_end_utc(&day).is_some_and(|end| end > delay_cutoff);

        let matched_tokens = local_tokens.min(org_tokens);
        let unmatched_tokens = org_tokens.saturating_sub(local_tokens);
        let delayed_tokens = if local_tokens > org_tokens {
            if within_delay {
                local_tokens - org_tokens
            } else {
                older_local_exceeds_org = true;
                0
            }
        } else {
            0
        };

        // Reconcile costs per currency without mixing currencies.
        let mut day_currencies: BTreeSet<String> = BTreeSet::new();
        if let Some(l) = local {
            day_currencies.extend(l.comparable_costs.keys().cloned());
        }
        if let Some(o) = org {
            day_currencies.extend(o.costs_by_currency.keys().cloned());
        }

        let mut day_matched_costs: BTreeMap<String, f64> = BTreeMap::new();
        let mut day_unmatched_costs: BTreeMap<String, f64> = BTreeMap::new();
        let mut day_delayed_costs: BTreeMap<String, f64> = BTreeMap::new();

        for currency in day_currencies {
            let local_amt = local
                .and_then(|l| l.comparable_costs.get(&currency).copied())
                .unwrap_or(0.0);
            let org_amt = org
                .and_then(|o| o.costs_by_currency.get(&currency).copied())
                .unwrap_or(0.0);

            let matched_amt = local_amt.min(org_amt);
            if matched_amt > 0.0 {
                add_currency(&mut day_matched_costs, &currency, matched_amt);
                add_currency(&mut total_matched_costs, &currency, matched_amt);
            }
            if org_amt > local_amt {
                let diff = org_amt - local_amt;
                add_currency(&mut day_unmatched_costs, &currency, diff);
                add_currency(&mut total_unmatched_costs, &currency, diff);
            } else if local_amt > org_amt {
                if within_delay {
                    let diff = local_amt - org_amt;
                    add_currency(&mut day_delayed_costs, &currency, diff);
                    add_currency(&mut total_delayed_costs, &currency, diff);
                } else {
                    older_local_exceeds_org = true;
                }
            }
        }

        total_matched_tokens = total_matched_tokens.saturating_add(matched_tokens);
        total_unmatched_tokens = total_unmatched_tokens.saturating_add(unmatched_tokens);
        total_delayed_tokens = total_delayed_tokens.saturating_add(delayed_tokens);

        days_out.push(OrgReconciliationDay {
            day,
            within_reporting_delay: within_delay,
            local_tokens,
            org_tokens,
            matched: OrgReconciliationBucket {
                tokens: matched_tokens,
                costs_by_currency: map_to_currency_vec(&day_matched_costs),
            },
            unmatched_external: OrgReconciliationBucket {
                tokens: unmatched_tokens,
                costs_by_currency: map_to_currency_vec(&day_unmatched_costs),
            },
            delayed: OrgReconciliationBucket {
                tokens: delayed_tokens,
                costs_by_currency: map_to_currency_vec(&day_delayed_costs),
            },
        });
    }

    let mut caveats = vec![
        "Organization billing statements are kept strictly separate from local rate-card estimates and are never summed into local totals.".to_owned(),
        "Organization-wide spend is never allocated to individual bots or agents.".to_owned(),
        "Local measured totals include all local requests for this provider family and may include personal or subscription usage alongside organization API keys.".to_owned(),
    ];
    if provider == "openai" {
        caveats.push(
            "OpenAI token counts reflect `/v1/organization/usage/completions`, whereas `/v1/organization/costs` covers organization-wide spend across all OpenAI endpoints."
                .to_owned(),
        );
    }
    if total_delayed_tokens > 0 {
        caveats.push(format!(
            "Local usage within the last {REPORTING_DELAY_HOURS}h reporting lag window is marked delayed, not missing."
        ));
    }
    if older_local_exceeds_org {
        caveats.push(
            "Some settled UTC days have higher local measured tokens or costs than the organization statement (for example personal keys, subscriptions, or another organization)."
                .to_owned(),
        );
    }
    if statement.truncated {
        caveats.push(
            "Provider organization billing statement hit the pagination page cap and was truncated; totals are partial."
                .to_owned(),
        );
    }

    let local_summary = OrgLocalUsageSummary {
        tokens: total_local_tokens,
        request_count: total_local_requests,
        estimated_costs_by_currency: map_to_currency_vec(&total_local_estimated),
        reported_costs_by_currency: map_to_currency_vec(&total_local_reported),
    };

    Ok(OrgBillingReconciliationReport {
        provider: provider.to_owned(),
        org_id,
        since: since
            .to_offset(UtcOffset::UTC)
            .format(&Rfc3339)
            .unwrap_or_default(),
        until: until
            .to_offset(UtcOffset::UTC)
            .format(&Rfc3339)
            .unwrap_or_default(),
        reconciled_at: now
            .to_offset(UtcOffset::UTC)
            .format(&Rfc3339)
            .unwrap_or_default(),
        local_summary,
        org_statement: org_summary,
        matched: OrgReconciliationBucket {
            tokens: total_matched_tokens,
            costs_by_currency: map_to_currency_vec(&total_matched_costs),
        },
        unmatched_external: OrgReconciliationBucket {
            tokens: total_unmatched_tokens,
            costs_by_currency: map_to_currency_vec(&total_unmatched_costs),
        },
        delayed: OrgReconciliationBucket {
            tokens: total_delayed_tokens,
            costs_by_currency: map_to_currency_vec(&total_delayed_costs),
        },
        days: days_out,
        caveats,
    })
}

/// Fetches the paginated provider organization statement for `[since, until)` and reconciles it
/// against local measured `usage_requests` without mutating or mixing into local estimates.
pub async fn reconcile_provider(
    backend: &Arc<dyn SecretBackend>,
    service: &str,
    store: &Store,
    settings: &ServerSettings,
    provider: &str,
    since: Option<&str>,
    until: Option<&str>,
) -> Result<OrgBillingReconciliationReport, OrgBillingError> {
    reconcile_provider_at(
        backend,
        service,
        store,
        settings,
        provider,
        since,
        until,
        OffsetDateTime::now_utc(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn reconcile_provider_at(
    backend: &Arc<dyn SecretBackend>,
    service: &str,
    store: &Store,
    settings: &ServerSettings,
    provider: &str,
    since: Option<&str>,
    until: Option<&str>,
    now: OffsetDateTime,
) -> Result<OrgBillingReconciliationReport, OrgBillingError> {
    let provider = ensure_supported_provider(provider)?;
    let (since_dt, until_dt) = resolve_window(since, until, now)?;
    let meta = read_meta(store, &provider)?
        .ok_or_else(|| OrgBillingError::NotConnected(provider.clone()))?;
    let expected_connection_id = meta.connection_id.clone();
    let expected_connected_at = meta.connected_at.clone();
    let expected_base_url = meta.base_url.clone();
    let expected_org_id = meta.org_id.clone();

    let account = keychain_account(&provider, &meta.connection_id);
    let backend_clone = Arc::clone(backend);
    let service_owned = service.to_owned();
    let account_clone = account.clone();
    let raw_bytes =
        tokio::task::spawn_blocking(move || backend_clone.get(&service_owned, &account_clone))
            .await
            .map_err(|_| OrgBillingError::KeychainFailed)?
            .map_err(map_keychain_error)?
            .filter(|b| !b.is_empty())
            .ok_or_else(|| OrgBillingError::NotConnected(provider.clone()))?;
    let key = parse_bound_key(&raw_bytes, &meta)?;

    let statement = match provider.as_str() {
        "openai" => {
            clients::fetch_openai_org_statement(
                meta.base_url.as_deref(),
                &key,
                meta.org_id.as_deref(),
                since_dt,
                until_dt,
            )
            .await?
        }
        "anthropic" => {
            clients::fetch_anthropic_org_statement(
                meta.base_url.as_deref(),
                &key,
                since_dt,
                until_dt,
            )
            .await?
        }
        _ => return Err(OrgBillingError::UnsupportedProvider(provider)),
    };

    let report = reconcile_statement(
        store,
        settings,
        &provider,
        meta.org_id.clone(),
        since_dt,
        until_dt,
        now,
        &statement,
    )?;

    // The same transaction gates both the sync timestamp and the report. A key
    // rotation can preserve every public field while replacing the connection ID.
    let synced_at = report.reconciled_at.clone();
    let current = store
        .update_setting(&setting_key(&provider), move |current| {
            let text = current
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())?;
            let mut latest: StoredConnectionMeta = serde_json::from_str(&text).ok()?;
            if latest.connection_id != expected_connection_id
                || latest.connected_at != expected_connected_at
                || latest.base_url != expected_base_url
                || latest.org_id != expected_org_id
            {
                return None;
            }
            latest.last_synced_at = Some(synced_at);
            serde_json::to_string(&latest).ok()
        })
        .map_err(|err| OrgBillingError::Store(err.to_string()))?;

    if !current {
        return Err(OrgBillingError::ConnectionChanged);
    }
    Ok(report)
}
