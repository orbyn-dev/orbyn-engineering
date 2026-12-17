//! Ranked, paginated discovery and the bounded rendered catalog.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::types::DiscoverySkill;
use super::{CONSERVATIVE_BYTES_PER_TOKEN, DISCOVERY_MAX_SUGGESTIONS, DISCOVERY_MAX_TOKENS};
fn rendered_len(value: &Value) -> usize {
    serde_json::to_string(value)
        .map(|text| text.len())
        .unwrap_or(usize::MAX)
}

fn conservative_tokens(bytes: usize) -> usize {
    bytes.div_ceil(CONSERVATIVE_BYTES_PER_TOKEN)
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn suggestion_value(skill: &DiscoverySkill, description_chars: Option<usize>) -> Value {
    let char_count = skill.description.chars().count();
    let truncated = description_chars.is_some_and(|max| max < char_count);
    let description = match description_chars {
        Some(max) if truncated => {
            let mut text = truncate_chars(&skill.description, max);
            text.push('\u{2026}');
            text
        }
        _ => skill.description.clone(),
    };
    let mut value = json!({
        "name": skill.name,
        "description": description,
        "source": skill.origin.as_str(),
        "path": skill.path,
        "digest": skill.body_digest,
        "description_digest": skill.description_digest,
    });
    if let Some(category) = &skill.category {
        value["category"] = json!(category);
    }
    if truncated {
        value["description_truncated"] = json!(true);
    }
    value
}

fn page_value(
    suggestions: Vec<Value>,
    total: usize,
    offset: usize,
    next_offset: Option<usize>,
    complete: bool,
) -> Value {
    json!({
        "suggestions": suggestions,
        "total": total,
        "offset": offset,
        "next_offset": next_offset,
        "inventory_complete": complete,
        "budget": {
            "max_suggestions": DISCOVERY_MAX_SUGGESTIONS,
            "max_tokens": DISCOVERY_MAX_TOKENS,
            "conservative_bytes_per_token": CONSERVATIVE_BYTES_PER_TOKEN,
        },
        "guide": "Ranked optional suggestions. Load one with skill_load(name); pass offset to see more.",
    })
}

/// Rank eligible entries for query. Every query term must appear in the name or
/// description (empty query matches all). Name matches rank above description matches;
/// ties keep the catalog order (library first, then device by name).
fn ranked<'a>(
    skills: &'a [DiscoverySkill],
    allowed: &[String],
    query: &str,
) -> Vec<&'a DiscoverySkill> {
    let allowed: HashSet<&str> = allowed.iter().map(String::as_str).collect();
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let joined = terms.join(" ");
    let mut matched: Vec<(i64, &'a DiscoverySkill)> = Vec::new();
    for skill in skills {
        if !allowed.contains(skill.name.as_str()) {
            continue;
        }
        let text = format!("{} {}", skill.name, skill.description).to_lowercase();
        if !terms.iter().all(|term| text.contains(term.as_str())) {
            continue;
        }
        matched.push((
            if terms.is_empty() {
                0
            } else {
                score(skill, &terms, &joined)
            },
            skill,
        ));
    }
    matched.sort_by_key(|left| std::cmp::Reverse(left.0));
    matched.into_iter().map(|(_, skill)| skill).collect()
}

fn score(skill: &DiscoverySkill, terms: &[String], joined: &str) -> i64 {
    let name = skill.name.to_lowercase();
    let description = skill.description.to_lowercase();
    let mut score = 0i64;
    if name == joined {
        score += 1000;
    } else if name.starts_with(joined) {
        score += 500;
    } else if name.contains(joined) {
        score += 300;
    }
    let name_hits = terms
        .iter()
        .filter(|term| name.contains(term.as_str()))
        .count();
    let description_hits = terms
        .iter()
        .filter(|term| description.contains(term.as_str()))
        .count();
    score += if name_hits == terms.len() {
        200
    } else {
        60 * name_hits as i64
    };
    score += if description_hits == terms.len() {
        100
    } else {
        20 * description_hits as i64
    };
    score
}

/// Every matching suggestion, ranked, without the discovery budget. Used by internal
/// callers and the settings/futures views that are not an agent-facing catalog.
pub fn search_all(skills: &[DiscoverySkill], allowed: &[String], query: &str) -> Vec<Value> {
    ranked(skills, allowed, query)
        .into_iter()
        .map(|skill| suggestion_value(skill, None))
        .collect()
}

/// One bounded, ranked, paginated discovery page. The rendered JSON (including
/// formatting and page metadata) is kept within DISCOVERY_MAX_TOKENS conservative
/// tokens and the page carries at most DISCOVERY_MAX_SUGGESTIONS suggestions, whichever
/// binds first.
pub fn discovery(
    skills: &[DiscoverySkill],
    allowed: &[String],
    query: &str,
    offset: usize,
    limit: usize,
    complete: bool,
) -> Value {
    let matched = ranked(skills, allowed, query);
    let total = matched.len();
    let offset = offset.min(total);
    let page_limit = limit.clamp(1, DISCOVERY_MAX_SUGGESTIONS);
    let end = (offset + page_limit).min(total);
    let chosen: Vec<&DiscoverySkill> = matched[offset..end].to_vec();
    let max_bytes = DISCOVERY_MAX_TOKENS * CONSERVATIVE_BYTES_PER_TOKEN;
    let mut kept: Vec<(usize, Option<usize>)> =
        (0..chosen.len()).map(|index| (index, None)).collect();
    let next_offset = |kept: &[(usize, Option<usize>)], total: usize| {
        let next = offset + kept.len();
        (next < total).then_some(next)
    };
    loop {
        let suggestions: Vec<Value> = kept
            .iter()
            .map(|(index, cap)| suggestion_value(chosen[*index], *cap))
            .collect();
        let value = page_value(
            suggestions,
            total,
            offset,
            next_offset(&kept, total),
            complete,
        );
        let len = rendered_len(&value);
        if len <= max_bytes || kept.is_empty() {
            return value;
        }
        if kept.len() > 1 {
            kept.pop();
            continue;
        }
        // One suggestion is still too large: trim its description on a character
        // boundary, marking the truncation, until the rendered page fits.
        let (index, current_cap) = kept[0];
        let skill = chosen[index];
        let char_count = skill.description.chars().count();
        let start_cap = current_cap.unwrap_or(char_count);
        if start_cap == 0 {
            // Even an empty description cannot fit (pathologically long name): return
            // an empty page whose next offset advances past it rather than looping.
            return page_value(
                Vec::new(),
                total,
                offset,
                (offset + 1 < total).then_some(offset + 1),
                complete,
            );
        }
        let mut low = 0usize;
        let mut high = start_cap;
        let mut best: Option<usize> = None;
        while low <= high {
            let mid = (low + high) / 2;
            kept[0].1 = Some(mid.min(char_count));
            let suggestions = vec![suggestion_value(skill, kept[0].1)];
            let value = page_value(
                suggestions,
                total,
                offset,
                next_offset(&kept, total),
                complete,
            );
            if rendered_len(&value) <= max_bytes {
                best = Some(mid.min(char_count));
                low = mid + 1;
            } else if mid == 0 {
                break;
            } else {
                high = mid - 1;
            }
        }
        match best {
            Some(best) => kept[0].1 = Some(best),
            None => kept.clear(),
        }
    }
}

/// Conservative token bound for already-rendered discovery JSON.
pub fn token_bound(rendered: &str) -> usize {
    conservative_tokens(rendered.len())
}
