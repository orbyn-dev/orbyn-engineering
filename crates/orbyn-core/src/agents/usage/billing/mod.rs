//! Account-billing read coverage for engines whose spend is billed to an account (Cursor).
//!
//! `billed_cents` is the account's reported events in the report's selected window. The read that
//! produced them has its own window (`billed_reads`), which can be narrower than the selection
//! (a partial walk back, a stale read, or an all-time selection against retention). This module
//! attaches that read window and whether it covers the selected window; partial statements are
//! explicitly marked and never presented as a complete total or a complete zero.

pub mod org;

use orbyn_contracts::{EngineBilledRead, EngineUsage};

use super::CURSOR;
use crate::error::Result;
use crate::store::Store;

/// How much later than the read the report may be scanned and still call the read current. A
/// read refreshed for this report lands within this window; an older read is stale (partial).
const READ_GRACE_MS: u64 = 60_000;

fn parse_ms(timestamp: &str) -> Option<u64> {
    time::OffsetDateTime::parse(timestamp, &time::format_description::well_known::Rfc3339)
        .ok()
        .and_then(|at| u64::try_from(at.unix_timestamp()).ok())
        .map(|seconds| seconds.saturating_mul(1_000))
}

fn day_start_ms(day: &str) -> Option<u64> {
    parse_ms(&format!("{day}T00:00:00Z"))
}

fn iso_ms(ms: u64) -> String {
    time::OffsetDateTime::from_unix_timestamp((ms / 1_000) as i64)
        .ok()
        .and_then(|at| {
            at.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_else(|| ms.to_string())
}

fn utc_day(ms: u64) -> String {
    time::OffsetDateTime::from_unix_timestamp((ms / 1_000) as i64)
        .ok()
        .map(|at| at.date().to_string())
        .unwrap_or_else(|| iso_ms(ms))
}

/// Attaches Cursor's account-billing read window to the report row and marks whether the read
/// covers the report's selected window. `billed_cents` keeps the sum of stored events in the
/// selected window (zero included); `billed_read.complete` is the only claim of completeness.
pub(super) fn apply_cursor_account_statement(
    row: &mut EngineUsage,
    store: &Store,
    since: Option<&str>,
    scanned_at: &str,
) -> Result<()> {
    let read = store.account_read(CURSOR)?;
    let billed: Vec<i64> = store
        .billed_totals(CURSOR, since)?
        .into_iter()
        .filter_map(|total| total.reported_cents)
        .collect();
    if read.is_some() || !billed.is_empty() {
        row.billed_cents = Some(billed.into_iter().fold(0i64, i64::saturating_add));
    }
    let Some(read) = read else {
        return Ok(());
    };
    let now_ms = parse_ms(scanned_at).unwrap_or(read.until_ms);
    let selected_start_ms = since.and_then(day_start_ms);
    let complete = match selected_start_ms {
        Some(start) => {
            read.since_ms <= start && read.until_ms.saturating_add(READ_GRACE_MS) >= now_ms
        }
        // An all-time selection reaches before the read's retention window, so the read alone
        // cannot claim completeness; its window is shown and the statement is marked partial.
        None => false,
    };
    row.billed_read = Some(EngineBilledRead {
        since: iso_ms(read.since_ms),
        until: iso_ms(read.until_ms),
        fetched_at: iso_ms(read.fetched_at_ms),
        complete,
    });
    if !complete {
        let covers = format!("{}–{}", utc_day(read.since_ms), utc_day(read.until_ms));
        let reason = match selected_start_ms {
            Some(start) if read.since_ms > start => format!(
                "the selected window starts {} but the read covers {covers}",
                since.unwrap_or("earlier")
            ),
            Some(_) => {
                format!("the read covers {covers} and ended before the selected window's end")
            }
            None => format!(
                "the all-time selection reaches earlier than the read, which covers {covers}"
            ),
        };
        row.coverage.push(format!(
            "Cursor account statement is partial: {reason}; reported events are only what the read covered, not a complete total."
        ));
    }
    Ok(())
}
#[cfg(test)]
mod read_tests;
