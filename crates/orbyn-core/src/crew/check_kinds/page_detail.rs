//! The capped detail a page check keeps on its Evidence row. The check's observations are page text and a page may print
//! anything, so the core scrubs and cuts them before they are stored: no URL keeps a query or a fragment, a secret is
//! redacted, a list and a text are cut at the contract's caps, and a detail that still does not fit drops its lists. Counts
//! and measurements are never changed.

use orbyn_contracts::{
    PAGE_DETAIL_MAX_BYTES, PAGE_ERROR_CHARS, PAGE_ERRORS_MAX, PAGE_LABEL_CHARS, PAGE_RULE_CHARS,
    PAGE_RULES_MAX, PageDetail,
};

use crate::crew::guard::redact;

/// `text` with the query and fragment of every URL-looking word removed.
fn without_queries(text: &str) -> String {
    text.split_inclusive(char::is_whitespace)
        .map(|piece| {
            let word = piece.trim_end_matches(char::is_whitespace);
            let space = &piece[word.len()..];
            if word.contains("://") {
                let end = word.find(['?', '#']).unwrap_or(word.len());
                format!("{}{space}", &word[..end])
            } else {
                piece.to_owned()
            }
        })
        .collect()
}

/// One stored text: query-free, redacted and cut to `max` characters. Reports whether it was cut.
fn clean(text: &str, max: usize) -> (String, bool) {
    let text = redact(&without_queries(text));
    if text.chars().count() > max {
        (text.chars().take(max).collect(), true)
    } else {
        (text, false)
    }
}

/// A list of texts: each cleaned and cut, the list cut at `most`. Reports whether anything was cut.
fn clean_list(items: &[String], most: usize, chars: usize) -> (Vec<String>, bool) {
    let mut cut = items.len() > most;
    let kept = items
        .iter()
        .take(most)
        .map(|item| {
            let (text, was_cut) = clean(item, chars);
            cut |= was_cut;
            text
        })
        .collect();
    (kept, cut)
}

/// The detail as it may be stored. Always passes `PageDetail::validate`.
pub(in crate::crew) fn capped(detail: PageDetail) -> PageDetail {
    let mut detail = match detail {
        PageDetail::Preview {
            status,
            console_errors,
            first_errors,
            truncated,
        } => {
            let (first_errors, cut) = clean_list(&first_errors, PAGE_ERRORS_MAX, PAGE_ERROR_CHARS);
            PageDetail::Preview {
                status,
                console_errors,
                first_errors,
                truncated: truncated || cut,
            }
        }
        PageDetail::Accessibility {
            violations,
            minor,
            moderate,
            serious,
            critical,
            rules,
            truncated,
        } => {
            let (rules, cut) = clean_list(&rules, PAGE_RULES_MAX, PAGE_RULE_CHARS);
            PageDetail::Accessibility {
                violations,
                minor,
                moderate,
                serious,
                critical,
                rules,
                truncated: truncated || cut,
            }
        }
        PageDetail::Performance {
            metric,
            measured,
            limit,
            unit,
            truncated,
        } => {
            let (metric, metric_cut) = clean(&metric, PAGE_LABEL_CHARS);
            let (unit, unit_cut) = clean(&unit, PAGE_LABEL_CHARS);
            PageDetail::Performance {
                metric,
                measured,
                limit,
                unit,
                truncated: truncated || metric_cut || unit_cut,
            }
        }
        visual @ PageDetail::Visual { .. } => visual,
    };
    let too_big =
        serde_json::to_string(&detail).map_or(true, |text| text.len() > PAGE_DETAIL_MAX_BYTES);
    if too_big {
        match &mut detail {
            PageDetail::Preview {
                first_errors,
                truncated,
                ..
            } => {
                first_errors.clear();
                *truncated = true;
            }
            PageDetail::Accessibility {
                rules, truncated, ..
            } => {
                rules.clear();
                *truncated = true;
            }
            PageDetail::Performance { .. } | PageDetail::Visual { .. } => {}
        }
    }
    detail
}
