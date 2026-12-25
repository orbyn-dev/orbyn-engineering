//! Shared issue-tracker primitives, validation, framing, and query/source contracts.

use orbyn_contracts::IssueReactionCount;
use reqwest::header::HeaderMap;
use serde_json::Value;
use sha2::{Digest, Sha256};

use self::query::{IssueQuery, StateFilter};

pub mod frame;
pub mod host;
pub mod query;
pub mod source;
pub mod template;
pub mod validate;

pub(crate) struct Fetched {
    pub(crate) headers: HeaderMap,
    pub(crate) body: Vec<u8>,
}

pub(crate) fn wait_words(seconds: Option<u64>) -> String {
    match seconds.map(|s| s.min(24 * 60 * 60)) {
        None => "in a minute".to_owned(),
        Some(0 | 1) => "in a second".to_owned(),
        Some(s) if s < 120 => format!("in {s} seconds"),
        Some(s) => format!("in {} minutes", s.div_ceil(60)),
    }
}

pub(crate) fn group_reaction_counts(rows: &[Value], key: &str) -> Vec<IssueReactionCount> {
    let mut counts: Vec<IssueReactionCount> = Vec::new();
    for row in rows {
        let Some(word) = row
            .get(key)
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
    counts
}

/// Domain-separated SHA-256 tag binding a page cursor to its scope and query filters.
pub(crate) fn cursor_tag(
    domain: &str,
    scope: &str,
    query: &IssueQuery,
    extra: Option<&str>,
) -> String {
    let state = match query.state {
        StateFilter::Open => "open",
        StateFilter::Closed => "closed",
        StateFilter::All => "all",
    };
    let labels = query.labels.join("\u{1f}");
    let assignee = format!("{:?}", query.assignee);
    let limit = query.limit.to_string();
    // The order is part of the filter: a cursor issued for one order is not accepted for another.
    let sort = format!("{:?}", query.sort);
    let mut hash = Sha256::new();
    for part in [
        domain,
        scope,
        state,
        &labels,
        &assignee,
        &query.text,
        &sort,
        &limit,
    ] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    if let Some(extra) = extra {
        hash.update(extra.as_bytes());
        hash.update([0]);
    }
    hash.finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
