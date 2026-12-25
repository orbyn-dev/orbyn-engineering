//! Shared issue-tracker primitives, validation, framing, and query/source contracts.

use orbyn_contracts::IssueReactionCount;
use reqwest::header::HeaderMap;
use serde_json::Value;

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
