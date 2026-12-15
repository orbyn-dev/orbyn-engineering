//! The `performance_budget` check kind (decision D6, 29 Nov 2026): the key names one metric and its maximum, the key's `serve`
//! command serves the page, and the desktop browser measures it on loopback. There is no built-in budget.
//!
//! `total_bytes`, `js_bytes` and `dom_nodes` are exact counts from one load. `lcp_ms` is the one timing metric: the median of
//! three loads, passing within 20% of `max` as a recorded noise margin. The evidence says it was measured on loopback, so it
//! catches a regression and is not a field measurement.

use std::time::{Duration, Instant};

use orbyn_contracts::{BudgetParams, CheckOutcome};

use crate::crew::browser::{HostFailure, PageHost, PageMetrics, PageRequest, VIEWPORT, unobserved};
use crate::crew::checks::{Ran, Site, ran};
use crate::crew::preview::Served;

/// Loads of the page for a timing metric.
const LOADS: usize = 3;
/// The noise margin of a timing metric, in percent of `max`.
const NOISE_PERCENT: u64 = 20;
const LOOPBACK: &str =
    "Measured on loopback: it catches a regression and is not a field measurement.";

pub(in crate::crew) async fn budget(
    params: &BudgetParams,
    page: &PageHost,
    site: &Site<'_>,
    description: String,
    started: Instant,
) -> Ran {
    let mut served = match Served::start(&params.serve, site) {
        Ok(served) => served,
        Err(reason) => return unobserved(description, &reason, started),
    };
    let result = measure(params, page, site, &mut served, &description, started).await;
    served.finish(result, description, started).await
}

async fn measure(
    params: &BudgetParams,
    page: &PageHost,
    site: &Site<'_>,
    served: &mut Served,
    description: &str,
    started: Instant,
) -> Result<Ran, String> {
    let url = params.url.as_str();
    served.ready(url, site).await?;
    let metric = params.metric.as_str();
    let timing = metric == "lcp_ms";
    let mut seen: Vec<u64> = Vec::new();
    for _ in 0..if timing { LOADS } else { 1 } {
        let allowed = site.deadline.saturating_duration_since(Instant::now());
        if allowed.is_zero() {
            return Err("The task's time budget ran out before the page could be measured.".into());
        }
        let request = PageRequest {
            url: url.to_owned(),
            viewport: VIEWPORT,
            screenshot: false,
            allowed,
            settle: Duration::ZERO,
            metrics: true,
            probe: None,
        };
        let report = match tokio::time::timeout(allowed, page.host.page(request)).await {
            Ok(Ok(report)) => report,
            Ok(Err(HostFailure(why))) => {
                return Ok(unobserved(
                    description.to_owned(),
                    "The browser could not load the page.",
                    started,
                )
                .with_log(why));
            }
            Err(_) => return Err("The browser ran out of time and was stopped.".into()),
        };
        if !(200..300).contains(&report.status) {
            return Err(format!("The page answered {}.", report.status));
        }
        let value = report.metrics.and_then(|m| pick(&m, metric));
        let Some(value) = value else {
            return Err(format!("The browser could not take {metric}."));
        };
        seen.push(value);
    }
    seen.sort_unstable();
    let value = seen[seen.len() / 2];
    let limit = if timing {
        params.max + params.max * NOISE_PERCENT / 100
    } else {
        params.max
    };
    let mut log = if timing {
        format!(
            "{metric}: median {value} of {} loads ({}); max {} with a {NOISE_PERCENT}% noise margin, so up to {limit}.",
            seen.len(),
            seen.iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            params.max,
        )
    } else {
        format!("{metric}: {value}; max {}.", params.max)
    };
    log.push(' ');
    log.push_str(LOOPBACK);
    // The limit is the one the value was judged against: for a timing metric it includes the noise margin.
    let detail = orbyn_contracts::PageDetail::Performance {
        metric: metric.to_owned(),
        measured: value,
        limit,
        unit: unit(metric).to_owned(),
        truncated: false,
    };
    if value <= limit {
        let mut done = ran(CheckOutcome::Pass, description.to_owned(), log, started);
        done.page = Some(detail);
        return Ok(done);
    }
    let mut done = ran(CheckOutcome::Fail, description.to_owned(), log, started);
    done.page = Some(detail);
    done.names.push(format!("metric: {metric}"));
    done.reason = Some(format!("{metric} was {value}, over the limit of {limit}."));
    Ok(done)
}

/// The unit of one of the four fixed metrics.
fn unit(metric: &str) -> &'static str {
    match metric {
        "dom_nodes" => "nodes",
        "lcp_ms" => "ms",
        _ => "bytes",
    }
}

fn pick(metrics: &PageMetrics, metric: &str) -> Option<u64> {
    match metric {
        "total_bytes" => metrics.total_bytes,
        "js_bytes" => metrics.js_bytes,
        "dom_nodes" => metrics.dom_nodes,
        "lcp_ms" => metrics.lcp_ms,
        _ => None,
    }
}
